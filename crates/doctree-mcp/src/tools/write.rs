//! All 7 worktree-isolated write MCP tools defined by `SPEC-REQ-ARCH-001` §8.
//!
//! Write tools are registered in [`DoctreeMcpServer::tool_router`] ONLY when
//! `!read_only && !config.mcp.read_only`. Every mutation executes inside an
//! isolated Git worktree managed by [`doctree_git::WorktreeManager`], enforces
//! [`ForbiddenFieldGuard`], validates schema + canonical formatting + ephemeral
//! in-memory SQLite indexing + deterministic rendering before committing, and
//! never touches `main` or the main workspace's `.cache/doctree.db`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};

use doctree_core::{
    Authorship, CORE_ITEM_SCHEMA_FILE, Item, ItemKind, ItemStatus, Lifecycle, Link, LoadedDocument,
    LoadedWorkspace, OUTLINE_SCHEMA_FILE, Outline, OutlineNode, ReviewInfo, ValidateOptions,
    ValidationReport, WorkspaceConfig, compute_normative_hash, format_item_toml,
    format_outline_toml, is_tombstone, item_relative_path, load_workspace, mint_unique_id,
    validate_transition, validate_workspace,
};
use doctree_git::{DEFAULT_SESSION_PREFIX, SessionConfig, WorktreeManager, WorktreeSession};
use doctree_render::{RenderOptions, render_html, render_markdown};
use doctree_store::{CoverageReport, StorageBackend, SuspectLinkRecord, UnratifiedItemRecord};
use doctree_store_sqlite::{build_in_memory_at_ref, build_in_memory_from_workspace};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::envelope::UNTRUSTED_DATA_NOTICE;
use crate::server::{DoctreeMcpServer, McpServerError};
use crate::tools::guard::ForbiddenFieldGuard;

const MAX_VALIDATION_LIST_ROWS: usize = 10_000;

/// Parameters for `propose_new_item`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeNewItemParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Target document slug configured in `doctree.toml`.
    pub doc: String,
    /// Semantic item kind.
    pub kind: ItemKind,
    /// Concise item title.
    pub title: String,
    /// Atomic normative claim text.
    pub statement: String,
    /// Optional non-normative rationale.
    #[serde(default)]
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// Optional tags (sorted and deduplicated automatically).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Optional outline node ID to append the new item ID to.
    #[serde(default)]
    pub section_node_id: Option<String>,
    /// Optional `[ext.*]` extension payloads keyed by extension domain.
    #[serde(default)]
    pub ext: Option<BTreeMap<String, Value>>,
    /// Optional origin author identity (defaults to `"agent:<session_id>"`).
    #[serde(default)]
    pub author: Option<String>,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Parameters for `propose_item_edit`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeItemEditParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Permanent Crockford Base32 item identifier.
    pub id: String,
    /// Required compare-and-swap (CAS) base commit SHA matching session or repo `HEAD`.
    pub base_sha: String,
    /// JSON object patch merged into the item (unspecified fields are preserved).
    /// Mutations to `review.reviewed_hash`, `review.ratified_by`, `review.ratified_at`,
    /// link approval fields, or `[mcp].forbidden_fields` are rejected.
    pub patch: Value,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Parameters for `propose_link`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeLinkParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Source item ID owning the new outgoing link.
    pub src: String,
    /// Relation name configured in `doctree.toml`.
    pub relation: String,
    /// Target item ID.
    pub dst: String,
    /// Optional explanatory note for the link.
    #[serde(default)]
    pub note: Option<String>,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Parameters for `remove_link`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RemoveLinkParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Source item ID owning the outgoing link to remove.
    pub src: String,
    /// Relation name of the edge to remove.
    pub relation: String,
    /// Target item ID of the edge to remove.
    pub dst: String,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Lifecycle action mode accepted by `propose_deprecate_or_split`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleActionMode {
    /// Mark item `deprecated` (non-tombstone) with optional `superseded_by` targets.
    Deprecate,
    /// Transition item to `split` tombstone (requires non-empty `targets`).
    Split,
    /// Transition item to `merged` tombstone (requires non-empty `targets`).
    Merge,
    /// Transition item to `retired` tombstone with documented reason.
    Retire,
}

impl LifecycleActionMode {
    const fn target_status(self) -> ItemStatus {
        match self {
            Self::Deprecate => ItemStatus::Deprecated,
            Self::Split => ItemStatus::Split,
            Self::Merge => ItemStatus::Merged,
            Self::Retire => ItemStatus::Retired,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Deprecate => "deprecate",
            Self::Split => "split",
            Self::Merge => "merge",
            Self::Retire => "retire",
        }
    }
}

/// Parameters for `propose_deprecate_or_split`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeDeprecateOrSplitParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Permanent item identifier to deprecate, split, merge, or retire.
    pub id: String,
    /// Target lifecycle operation (`deprecate`, `split`, `merge`, or `retire`).
    pub mode: LifecycleActionMode,
    /// Replacement item IDs (required for `split` and `merge`; optional otherwise).
    #[serde(default)]
    pub targets: Option<Vec<String>>,
    /// Required human-readable justification recorded in `lifecycle.retired_reason`.
    pub reason: String,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Parameters for `propose_outline_reorder`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeOutlineReorderParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Document slug owning the `outline.toml` to update.
    pub doc: String,
    /// Required compare-and-swap (CAS) base commit SHA matching session or repo `HEAD`.
    pub base_sha: String,
    /// JSON object patch merged into `outline.toml` (e.g., `{"nodes": [...]}`).
    /// Only `outline.toml` may be modified; item files remain untouched.
    pub patch: Value,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Parameters for `validate_worktree`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ValidateWorktreeParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
}

/// Internal bundle returned after validating a worktree workspace with
/// `doctree_core::validate_workspace`, in-memory SQLite indexing, and rendering.
struct WorktreeCheckOutcome {
    valid: bool,
    validation_report: Value,
    coverage: CoverageReport,
    suspect_links: Vec<SuspectLinkRecord>,
    unratified_items: Vec<UnratifiedItemRecord>,
}

/// Outcome of a write tool call that may either succeed (envelope JSON) or fail
/// pre-commit validation (structured error payload containing diagnostics).
enum WriteToolOutcome {
    Ok(Value),
    ValidationFailed(Value),
}

#[tool_router(router = write_tool_router, vis = "pub")]
impl DoctreeMcpServer {
    /// Mints a unique Crockford Base32 ID and creates a proposed item inside an isolated worktree.
    #[tool(
        name = "propose_new_item",
        description = "Propose a new specification item with a minted Crockford Base32 ID and source_system=\"mcp\" inside an isolated agent Git worktree. Ratification fields are left unset.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_new_item(
        &self,
        Parameters(params): Parameters<ProposeNewItemParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_new_item(params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Proposes a partial patch edit to an existing item with CAS and forbidden-field enforcement.
    #[tool(
        name = "propose_item_edit",
        description = "Propose a partial JSON patch to an existing specification item inside an isolated agent Git worktree with compare-and-swap (base_sha) and strict forbidden-field enforcement.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_item_edit(
        &self,
        Parameters(params): Parameters<ProposeItemEditParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_item_edit(&params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Proposes a new unreviewed traceability link edge inside an isolated worktree.
    #[tool(
        name = "propose_link",
        description = "Propose a typed traceability link inside an isolated agent Git worktree, validating relation rules while leaving reviewed_by, reviewed_at, and target_hash unset for human approval.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_link(
        &self,
        Parameters(params): Parameters<ProposeLinkParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_link(params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Removes a traceability link edge inside an isolated worktree and returns coverage delta.
    #[tool(
        name = "remove_link",
        description = "Remove an existing traceability link inside an isolated agent Git worktree and report the resulting coverage impact delta.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn remove_link(
        &self,
        Parameters(params): Parameters<RemoveLinkParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_remove_link(&params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Transitions an item to `deprecated`, `split`, `merged`, or `retired` without deleting its file.
    #[tool(
        name = "propose_deprecate_or_split",
        description = "Transition an item to deprecated, split, merged, or retired inside an isolated agent Git worktree, populating lifecycle.* metadata without deleting the item file or reusing its ID.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_deprecate_or_split(
        &self,
        Parameters(params): Parameters<ProposeDeprecateOrSplitParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_deprecate_or_split(params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Reorders or edits a document's `outline.toml` while keeping all item files untouched.
    #[tool(
        name = "propose_outline_reorder",
        description = "Patch a document's outline.toml inside an isolated agent Git worktree with compare-and-swap (base_sha), leaving all item TOML files untouched.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_outline_reorder(
        &self,
        Parameters(params): Parameters<ProposeOutlineReorderParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_outline_reorder(&params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Validates an agent worktree using schema checks, in-memory SQLite indexing, and rendering.
    #[tool(
        name = "validate_worktree",
        description = "Run full workspace validation, ephemeral in-memory SQLite indexing (never touching main .cache/doctree.db), and deterministic render checks inside an agent worktree.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn validate_worktree(
        &self,
        Parameters(params): Parameters<ValidateWorktreeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_validate_worktree(&params))
            .await;
        match res {
            Ok(value) => self.wrap_tool_json(&value, None),
            Err(err) => Ok(err.into_call_tool_error()),
        }
    }
}

impl DoctreeMcpServer {
    fn finish_write_outcome(
        &self,
        res: Result<WriteToolOutcome, McpServerError>,
    ) -> Result<CallToolResult, ErrorData> {
        match res {
            Ok(WriteToolOutcome::Ok(value)) => self.wrap_tool_json(&value, None),
            Ok(WriteToolOutcome::ValidationFailed(payload)) => {
                Ok(CallToolResult::structured_error(payload))
            }
            Err(err) => Ok(err.into_call_tool_error()),
        }
    }

    fn worktree_manager(&self, config: &WorkspaceConfig) -> WorktreeManager {
        WorktreeManager::new(
            self.root(),
            SessionConfig {
                worktrees_dir: config.mcp.worktree_root.clone(),
                branch_prefix: config.mcp.branch_prefix.clone(),
                session_prefix: DEFAULT_SESSION_PREFIX.to_owned(),
            },
        )
    }

    fn exec_propose_new_item(
        &self,
        params: ProposeNewItemParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let doc = ws.document(&params.doc).ok_or_else(|| {
            McpServerError::NotFound(format!("document not found: {}", params.doc))
        })?;

        if let Some(allowed) = &doc.config.allowed_kinds
            && !allowed.contains(&params.kind)
        {
            return Err(McpServerError::InvalidInput(format!(
                "item kind '{}' is not allowed in document '{}'",
                params.kind, params.doc
            )));
        }

        let existing_ids: BTreeSet<String> = ws
            .all_items()
            .into_iter()
            .map(|loaded| loaded.item.id.clone())
            .collect();
        let id = mint_unique_id(&doc.config.prefix, ws.config.id.length, &existing_ids)?;

        let mut tags = params.tags.unwrap_or_default();
        tags.sort();
        tags.dedup();

        let origin_author = params
            .author
            .filter(|a| !a.trim().is_empty())
            .unwrap_or_else(|| format!("agent:{}", session.session_id));

        let mut item = Item {
            schema_version: ws.config.project.schema_version.clone(),
            id: id.clone(),
            doc: params.doc.clone(),
            kind: params.kind,
            status: ItemStatus::Proposed,
            title: params.title,
            statement: params.statement,
            normative_notes: None,
            rationale: params.rationale,
            notes: params.notes,
            tags,
            review: None,
            authorship: Authorship {
                origin_author,
                contributors: Vec::new(),
                source_system: Some("mcp".to_owned()),
            },
            provenance: Vec::new(),
            links: Vec::new(),
            lifecycle: None,
            meta: None,
            ext: params.ext.unwrap_or_default(),
        };

        let normative_hash = compute_normative_hash(&item, &ws.config);
        item.review = Some(ReviewInfo {
            normative_hash: Some(normative_hash.clone()),
            reviewed_hash: None,
            ratified_by: None,
            ratified_at: None,
        });

        let updated_outline = match params.section_node_id.as_deref() {
            Some(section_id) => Some(prepare_outline_append(doc, section_id, &id, &params.doc)?),
            None => None,
        };

        let rel_item_path =
            item_relative_path(&doc.config.path, &id, ws.config.storage.shard_depth)?;
        let rel_item_dir = rel_item_path.parent().unwrap_or_else(|| Path::new(""));
        let item_schema_rel = relative_path_posix(
            rel_item_dir,
            Path::new(&format!(".doctree/schemas/{CORE_ITEM_SCHEMA_FILE}")),
        );
        let schema_directive = format!("#:schema {item_schema_rel}");
        let formatted_item = format_item_toml(&item, Some(&schema_directive));

        let rel_item_posix = path_to_posix(&rel_item_path);
        let mut modified_paths = vec![rel_item_posix.clone()];
        write_text_file(&ws_root.join(&rel_item_path), &formatted_item)?;

        if let Some(outline_toml) = updated_outline {
            write_text_file(&ws_root.join(&doc.outline_path), &outline_toml)?;
            modified_paths.push(path_to_posix(&doc.outline_path));
        }

        let extra = json!({
            "id": id,
            "doc": params.doc,
            "path": rel_item_posix,
            "normative_hash": normative_hash,
            "section_node_id": params.section_node_id,
        });
        let commit_msg = format!("spec(mcp): propose new item {id} in {}", params.doc);
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_propose_item_edit(
        &self,
        params: &ProposeItemEditParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;

        if !params.patch.is_object() {
            return Err(McpServerError::InvalidInput(
                "patch must be a JSON object".to_owned(),
            ));
        }

        let guard = ForbiddenFieldGuard::from_config(&config.mcp);
        guard.check_patch(&params.patch)?;

        if let Some(obj) = params.patch.as_object() {
            if let Some(new_id) = obj.get("id").and_then(Value::as_str)
                && new_id != params.id
            {
                return Err(McpServerError::InvalidInput(format!(
                    "item id is permanent and cannot be changed from '{}' to '{new_id}'",
                    params.id
                )));
            }
            if obj.contains_key("id") && obj.get("id").is_some_and(Value::is_null) {
                return Err(McpServerError::InvalidInput(
                    "item id is permanent and cannot be cleared".to_owned(),
                ));
            }
        }

        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, Some(&params.base_sha))?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let loaded = ws
            .item(&params.id)
            .ok_or_else(|| McpServerError::NotFound(format!("item not found: {}", params.id)))?;
        let original_item = &loaded.item;
        let original_hash = loaded.normative_hash.clone();
        let original_review = original_item.review.clone();
        let original_doc = original_item.doc.clone();
        let schema_directive = loaded.schema_directive.clone();
        let rel_item_path = loaded.source_path.clone();
        let rel_item_posix = loaded.source_path_posix();

        let mut merged_json = serde_json::to_value(original_item)?;
        merge_json_patch(&mut merged_json, &params.patch);

        // Enforce immutable doc slug on item edit.
        if let Some(new_doc) = merged_json.get("doc").and_then(Value::as_str)
            && new_doc != original_doc
        {
            return Err(McpServerError::InvalidInput(format!(
                "item doc cannot be changed from '{original_doc}' to '{new_doc}' via propose_item_edit"
            )));
        }

        let mut updated_item: Item = serde_json::from_value(merged_json).map_err(|err| {
            McpServerError::InvalidInput(format!(
                "patched item failed schema deserialization: {err}"
            ))
        })?;

        // Recompute normative_hash while strictly preserving any existing human ratification fields.
        let new_hash = compute_normative_hash(&updated_item, &ws.config);
        updated_item.review = Some(ReviewInfo {
            normative_hash: Some(new_hash.clone()),
            reviewed_hash: original_review
                .as_ref()
                .and_then(|r| r.reviewed_hash.clone()),
            ratified_by: original_review.as_ref().and_then(|r| r.ratified_by.clone()),
            ratified_at: original_review.as_ref().and_then(|r| r.ratified_at.clone()),
        });

        let formatted = format_item_toml(&updated_item, schema_directive.as_deref());
        write_text_file(&ws_root.join(&rel_item_path), &formatted)?;

        let modified_paths = vec![rel_item_posix.clone()];
        let extra = json!({
            "id": params.id,
            "path": rel_item_posix,
            "normative_hash": new_hash,
            "normative_hash_changed": new_hash != original_hash,
        });
        let commit_msg = format!("spec(mcp): propose edit to {}", params.id);
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_propose_link(
        &self,
        params: ProposeLinkParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let src = ws.item(&params.src).ok_or_else(|| {
            McpServerError::NotFound(format!("source item not found: {}", params.src))
        })?;
        let dst = ws.item(&params.dst).ok_or_else(|| {
            McpServerError::NotFound(format!("target item not found: {}", params.dst))
        })?;

        validate_proposed_link(&ws, &src.item, &dst.item, &params.relation)?;

        let mut updated_item = src.item.clone();
        if updated_item
            .links
            .iter()
            .any(|l| l.relation == params.relation && l.target == params.dst)
        {
            return Err(McpServerError::InvalidInput(format!(
                "link '{}' -> '{}' ({}) already exists",
                params.src, params.dst, params.relation
            )));
        }

        // Spec §8: leave reviewed_by, reviewed_at, and target_hash unset for human approval.
        updated_item.links.push(Link {
            relation: params.relation.clone(),
            target: params.dst.clone(),
            target_hash: None,
            reviewed_by: None,
            reviewed_at: None,
            note: params.note,
        });

        let rel_path = src.source_path.clone();
        let rel_posix = src.source_path_posix();
        let formatted = format_item_toml(&updated_item, src.schema_directive.as_deref());
        write_text_file(&ws_root.join(&rel_path), &formatted)?;

        let modified_paths = vec![rel_posix.clone()];
        let extra = json!({
            "src": params.src,
            "relation": params.relation,
            "dst": params.dst,
            "path": rel_posix,
        });
        let commit_msg = format!(
            "spec(mcp): propose link {} --{}--> {}",
            params.src, params.relation, params.dst
        );
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_remove_link(
        &self,
        params: &RemoveLinkParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws_before = load_workspace(&ws_root)?;
        let before_cov = {
            let empty_prov = BTreeMap::new();
            let backend = build_in_memory_from_workspace(
                &ws_before,
                Some(session.head_sha.clone()),
                &empty_prov,
            )?;
            backend.coverage_report(None)?
        };

        let src = ws_before.item(&params.src).ok_or_else(|| {
            McpServerError::NotFound(format!("source item not found: {}", params.src))
        })?;

        let mut updated_item = src.item.clone();
        let before_len = updated_item.links.len();
        updated_item
            .links
            .retain(|l| !(l.relation == params.relation && l.target == params.dst));
        if updated_item.links.len() == before_len {
            return Err(McpServerError::NotFound(format!(
                "link '{}' -> '{}' ({}) not found",
                params.src, params.dst, params.relation
            )));
        }

        let rel_path = src.source_path.clone();
        let rel_posix = src.source_path_posix();
        let formatted = format_item_toml(&updated_item, src.schema_directive.as_deref());
        write_text_file(&ws_root.join(&rel_path), &formatted)?;

        // Compute coverage impact delta against pre-removal state inside the worktree.
        let after_cov_delta = load_workspace(&ws_root)
            .ok()
            .and_then(|ws_after| {
                let empty_prov = BTreeMap::new();
                build_in_memory_from_workspace(
                    &ws_after,
                    Some(session.head_sha.clone()),
                    &empty_prov,
                )
                .ok()
            })
            .and_then(|backend| backend.coverage_report(None).ok())
            .map(|after_cov| compute_coverage_delta(&before_cov, &after_cov));

        let modified_paths = vec![rel_posix.clone()];
        let extra = json!({
            "src": params.src,
            "relation": params.relation,
            "dst": params.dst,
            "path": rel_posix,
            "coverage_impact_delta": after_cov_delta,
        });
        let commit_msg = format!(
            "spec(mcp): remove link {} --{}--> {}",
            params.src, params.relation, params.dst
        );
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_propose_deprecate_or_split(
        &self,
        params: ProposeDeprecateOrSplitParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let reason = params.reason.trim().to_owned();
        if reason.is_empty() {
            return Err(McpServerError::InvalidInput(
                "reason must not be empty".to_owned(),
            ));
        }

        let mut targets = params.targets.unwrap_or_default();
        targets.sort();
        targets.dedup();

        if matches!(
            params.mode,
            LifecycleActionMode::Split | LifecycleActionMode::Merge
        ) && targets.is_empty()
        {
            return Err(McpServerError::InvalidInput(format!(
                "mode '{}' requires at least one replacement target ID",
                params.mode.as_str()
            )));
        }

        if targets.iter().any(|t| t == &params.id) {
            return Err(McpServerError::InvalidInput(format!(
                "item '{}' cannot reference itself as a replacement target",
                params.id
            )));
        }

        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let loaded = ws
            .item(&params.id)
            .ok_or_else(|| McpServerError::NotFound(format!("item not found: {}", params.id)))?;

        for target_id in &targets {
            if ws.item(target_id).is_none() {
                return Err(McpServerError::NotFound(format!(
                    "replacement target item not found: {target_id}"
                )));
            }
        }

        let target_status = params.mode.target_status();
        validate_transition(loaded.item.status, target_status)?;

        let mut updated_item = loaded.item.clone();
        updated_item.status = target_status;

        let mut lifecycle = updated_item
            .lifecycle
            .take()
            .unwrap_or_else(Lifecycle::default);
        lifecycle.retired_reason = Some(reason);
        match params.mode {
            LifecycleActionMode::Split => {
                extend_sorted_unique(&mut lifecycle.split_into, &targets);
            }
            LifecycleActionMode::Deprecate
            | LifecycleActionMode::Merge
            | LifecycleActionMode::Retire => {
                extend_sorted_unique(&mut lifecycle.superseded_by, &targets);
            }
        }
        updated_item.lifecycle = Some(lifecycle);

        // Keep normative_hash synced without modifying human ratification fields.
        let new_hash = compute_normative_hash(&updated_item, &ws.config);
        let orig_review = loaded.item.review.as_ref();
        updated_item.review = Some(ReviewInfo {
            normative_hash: Some(new_hash),
            reviewed_hash: orig_review.and_then(|r| r.reviewed_hash.clone()),
            ratified_by: orig_review.and_then(|r| r.ratified_by.clone()),
            ratified_at: orig_review.and_then(|r| r.ratified_at.clone()),
        });

        let rel_path = loaded.source_path.clone();
        let rel_posix = loaded.source_path_posix();
        let formatted = format_item_toml(&updated_item, loaded.schema_directive.as_deref());
        write_text_file(&ws_root.join(&rel_path), &formatted)?;

        let modified_paths = vec![rel_posix.clone()];
        let extra = json!({
            "id": params.id,
            "mode": params.mode.as_str(),
            "new_status": target_status.as_str(),
            "targets": targets,
            "path": rel_posix,
        });
        let commit_msg = format!("spec(mcp): {} item {}", params.mode.as_str(), params.id);
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_propose_outline_reorder(
        &self,
        params: &ProposeOutlineReorderParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        if !params.patch.is_object() {
            return Err(McpServerError::InvalidInput(
                "patch must be a JSON object".to_owned(),
            ));
        }

        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, Some(&params.base_sha))?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let doc = ws.document(&params.doc).ok_or_else(|| {
            McpServerError::NotFound(format!("document not found: {}", params.doc))
        })?;

        let mut merged_json = serde_json::to_value(&doc.outline)?;
        merge_json_patch(&mut merged_json, &params.patch);

        if let Some(new_doc) = merged_json.get("doc").and_then(Value::as_str)
            && new_doc != params.doc
        {
            return Err(McpServerError::InvalidInput(format!(
                "outline doc cannot be changed from '{}' to '{new_doc}'",
                params.doc
            )));
        }

        let updated_outline: Outline = serde_json::from_value(merged_json).map_err(|err| {
            McpServerError::InvalidInput(format!(
                "patched outline failed schema deserialization: {err}"
            ))
        })?;

        let directive = outline_schema_directive(doc);
        let formatted = format_outline_toml(&updated_outline, Some(&directive));
        let outline_rel = doc.outline_path.clone();
        let outline_posix = path_to_posix(&outline_rel);
        write_text_file(&ws_root.join(&outline_rel), &formatted)?;

        let modified_paths = vec![outline_posix.clone()];
        let extra = json!({
            "doc": params.doc,
            "path": outline_posix,
            "touched_item_files": false,
        });
        let commit_msg = format!("spec(mcp): reorder outline for {}", params.doc);
        self.finalize_write(
            &manager,
            &session,
            &ws_root,
            &modified_paths,
            &commit_msg,
            dry_run,
            extra,
        )
    }

    fn exec_validate_worktree(
        &self,
        params: &ValidateWorktreeParams,
    ) -> Result<Value, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let session = manager.ensure_session(&params.session_id, None)?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let outcome = run_worktree_checks(
            &ws_root,
            self.root(),
            &session,
            ValidateOptions {
                strict: true,
                check_coverage: true,
            },
        )?;

        Ok(json!({
            "session_id": session.session_id,
            "branch": session.branch,
            "worktree_path": session.worktree_path.display().to_string(),
            "base_sha": session.base_sha,
            "head_sha": session.head_sha,
            "valid": outcome.valid,
            "validation_report": outcome.validation_report,
            "coverage": outcome.coverage,
            "suspect_links": outcome.suspect_links,
            "unratified_items": outcome.unratified_items,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_write(
        &self,
        manager: &WorktreeManager,
        session: &WorktreeSession,
        ws_root: &Path,
        modified_paths: &[String],
        commit_msg: &str,
        dry_run: bool,
        mut extra: Value,
    ) -> Result<WriteToolOutcome, McpServerError> {
        let check = match run_worktree_checks(
            ws_root,
            self.root(),
            session,
            ValidateOptions {
                strict: true,
                check_coverage: false,
            },
        ) {
            Ok(outcome) => outcome,
            Err(err) => {
                let _ = manager.reset_session(session);
                return Ok(WriteToolOutcome::ValidationFailed(json!({
                    "untrusted_data_notice": UNTRUSTED_DATA_NOTICE,
                    "error": format!("worktree validation failed: {err}"),
                    "session_id": session.session_id,
                    "branch": session.branch,
                    "worktree_path": session.worktree_path.display().to_string(),
                    "base_sha": session.base_sha,
                })));
            }
        };

        if !check.valid {
            let _ = manager.reset_session(session);
            return Ok(WriteToolOutcome::ValidationFailed(json!({
                "untrusted_data_notice": UNTRUSTED_DATA_NOTICE,
                "error": "worktree validation failed; changes were reverted",
                "session_id": session.session_id,
                "branch": session.branch,
                "worktree_path": session.worktree_path.display().to_string(),
                "base_sha": session.base_sha,
                "validation_report": check.validation_report,
            })));
        }

        let (new_sha, diff) = if dry_run {
            let diff = manager.dry_run_diff(session)?;
            (Value::Null, diff)
        } else {
            let commit = manager.commit_session_changes(session, commit_msg, modified_paths)?;
            (Value::String(commit.new_sha), commit.unified_diff)
        };

        let mut response = Map::new();
        response.insert(
            "session_id".to_owned(),
            Value::String(session.session_id.clone()),
        );
        response.insert("branch".to_owned(), Value::String(session.branch.clone()));
        response.insert(
            "worktree_path".to_owned(),
            Value::String(session.worktree_path.display().to_string()),
        );
        response.insert(
            "base_sha".to_owned(),
            Value::String(session.base_sha.clone()),
        );
        response.insert("new_sha".to_owned(), new_sha);
        response.insert("dry_run".to_owned(), Value::Bool(dry_run));
        response.insert("diff".to_owned(), Value::String(diff));
        response.insert("validation_report".to_owned(), check.validation_report);

        if let Some(extra_obj) = extra.as_object_mut() {
            for (k, v) in extra_obj.iter() {
                response.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }

        Ok(WriteToolOutcome::Ok(Value::Object(response)))
    }
}

/// Runs full workspace validation, canonical formatting verification, ephemeral
/// in-memory SQLite indexing (never touching main `.cache/doctree.db`), and
/// deterministic Markdown + HTML render checks inside `ws_root`.
fn run_worktree_checks(
    ws_root: &Path,
    repo_root: &Path,
    session: &WorktreeSession,
    validate_options: ValidateOptions,
) -> Result<WorktreeCheckOutcome, McpServerError> {
    let ws = load_workspace(ws_root)?;
    let report: ValidationReport = validate_workspace(&ws, &validate_options);

    // Ephemeral in-memory SQLite projection inside the worktree context (zero disk writes).
    let empty_prov = BTreeMap::new();
    let backend = build_in_memory_from_workspace(&ws, Some(session.head_sha.clone()), &empty_prov)?;
    let coverage = backend.coverage_report(None)?;
    let suspect_links = backend.list_suspect_links(None, MAX_VALIDATION_LIST_ROWS, 0)?;
    let unratified_items = backend.list_unratified_items(None, MAX_VALIDATION_LIST_ROWS, 0)?;

    // Deterministic render check for all documents in memory.
    let render_options = RenderOptions {
        include_drafts: false,
    };
    let mut render_errors = Vec::new();
    for slug in ws.documents.keys() {
        if let Err(err) = render_markdown(&ws, slug, &render_options) {
            render_errors.push(format!("{slug} (markdown): {err}"));
        }
        if let Err(err) = render_html(&ws, slug, &render_options) {
            render_errors.push(format!("{slug} (html): {err}"));
        }
    }

    // Optional baseline delta computed strictly in memory at session.base_sha.
    let (coverage_delta, suspect_delta) = build_in_memory_at_ref(repo_root, &session.base_sha)
        .ok()
        .and_then(|base_backend| {
            let base_cov = base_backend.coverage_report(None).ok()?;
            let base_suspect = base_backend
                .list_suspect_links(None, MAX_VALIDATION_LIST_ROWS, 0)
                .ok()?;
            Some((
                compute_coverage_delta(&base_cov, &coverage),
                compute_suspect_delta(&base_suspect, &suspect_links),
            ))
        })
        .unwrap_or((Value::Null, Value::Null));

    // Check canonical formatting on disk for items/outlines (advisory error flag if violated).
    let format_issues = check_canonical_formatting(&ws);

    let valid = !report.has_errors() && render_errors.is_empty() && format_issues.is_empty();
    let validation_report = json!({
        "valid": valid,
        "error_count": report.error_count(),
        "warning_count": report.warning_count(),
        "diagnostics": report.diagnostics,
        "suspect_links": report.suspect_links,
        "unratified_items": report.unratified_items,
        "render_ok": render_errors.is_empty(),
        "render_errors": render_errors,
        "format_ok": format_issues.is_empty(),
        "format_issues": format_issues,
        "coverage": coverage,
        "coverage_delta": coverage_delta,
        "suspect_delta": suspect_delta,
    });

    Ok(WorktreeCheckOutcome {
        valid,
        validation_report,
        coverage,
        suspect_links,
        unratified_items,
    })
}

fn check_canonical_formatting(ws: &LoadedWorkspace) -> Vec<String> {
    let mut issues = Vec::new();
    for doc in ws.documents.values() {
        let expected_outline =
            format_outline_toml(&doc.outline, doc.outline_schema_directive.as_deref());
        if doc.outline_raw != expected_outline {
            issues.push(format!(
                "non-canonical formatting: {}",
                path_to_posix(&doc.outline_path)
            ));
        }
        for loaded in &doc.items {
            let expected_item = format_item_toml(&loaded.item, loaded.schema_directive.as_deref());
            if loaded.raw != expected_item {
                issues.push(format!(
                    "non-canonical formatting: {}",
                    loaded.source_path_posix()
                ));
            }
        }
    }
    issues.sort();
    issues
}

fn validate_proposed_link(
    ws: &LoadedWorkspace,
    src: &Item,
    dst: &Item,
    relation: &str,
) -> Result<(), McpServerError> {
    if relation.trim().is_empty() {
        return Err(McpServerError::InvalidInput(
            "link relation must not be empty".to_owned(),
        ));
    }

    if ws.config.validation.forbid_links_to_tombstones && is_tombstone(dst.status) {
        return Err(McpServerError::InvalidInput(format!(
            "cannot link to tombstone item '{}' (status '{}')",
            dst.id, dst.status
        )));
    }

    if let Some(rule) = ws.config.links.relations.get(relation) {
        if !rule.allowed_from.is_empty() && !rule.allowed_from.contains(&src.kind) {
            return Err(McpServerError::InvalidInput(format!(
                "relation '{relation}' is not allowed from item kind '{}'",
                src.kind
            )));
        }
        if !rule.allowed_to.is_empty() && !rule.allowed_to.contains(&dst.kind) {
            return Err(McpServerError::InvalidInput(format!(
                "relation '{relation}' is not allowed to target item '{}' of kind '{}'",
                dst.id, dst.kind
            )));
        }
        if rule.acyclic && creates_cycle(ws, relation, &src.id, &dst.id) {
            return Err(McpServerError::InvalidInput(format!(
                "adding link '{}' -> '{}' ({relation}) would introduce a cycle in acyclic relation '{relation}'",
                src.id, dst.id
            )));
        }
    }

    Ok(())
}

fn creates_cycle(ws: &LoadedWorkspace, relation: &str, src_id: &str, dst_id: &str) -> bool {
    if src_id == dst_id {
        return true;
    }

    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for loaded in ws.all_items() {
        for link in &loaded.item.links {
            if link.relation == relation {
                adj.entry(loaded.item.id.clone())
                    .or_default()
                    .push(link.target.clone());
            }
        }
    }

    let mut visited = BTreeSet::new();
    let mut stack = vec![dst_id.to_owned()];
    while let Some(node) = stack.pop() {
        if node == src_id {
            return true;
        }
        if !visited.insert(node.clone()) {
            continue;
        }
        if let Some(neighbors) = adj.get(&node) {
            for next in neighbors {
                if !visited.contains(next) {
                    stack.push(next.clone());
                }
            }
        }
    }
    false
}

fn compute_coverage_delta(before: &CoverageReport, after: &CoverageReport) -> Value {
    let before_missing: BTreeSet<&str> = before
        .missing_verification
        .iter()
        .map(String::as_str)
        .collect();
    let after_missing: BTreeSet<&str> = after
        .missing_verification
        .iter()
        .map(String::as_str)
        .collect();

    let missing_added: Vec<&str> = after_missing.difference(&before_missing).copied().collect();
    let missing_removed: Vec<&str> = before_missing.difference(&after_missing).copied().collect();

    let total_items_delta = isize::try_from(after.total_items).unwrap_or(0)
        - isize::try_from(before.total_items).unwrap_or(0);
    let suspect_link_delta = isize::try_from(after.suspect_link_count).unwrap_or(0)
        - isize::try_from(before.suspect_link_count).unwrap_or(0);
    let unratified_delta = isize::try_from(after.unratified_count).unwrap_or(0)
        - isize::try_from(before.unratified_count).unwrap_or(0);

    json!({
        "total_items_delta": total_items_delta,
        "suspect_link_delta": suspect_link_delta,
        "unratified_delta": unratified_delta,
        "missing_verification_added": missing_added,
        "missing_verification_removed": missing_removed,
        "before_suspect_link_count": before.suspect_link_count,
        "after_suspect_link_count": after.suspect_link_count,
        "before_unratified_count": before.unratified_count,
        "after_unratified_count": after.unratified_count,
    })
}

fn compute_suspect_delta(before: &[SuspectLinkRecord], after: &[SuspectLinkRecord]) -> Value {
    let to_key = |s: &SuspectLinkRecord| format!("{}|{}|{}", s.src_id, s.relation, s.dst_id);
    let before_map: BTreeMap<String, &SuspectLinkRecord> =
        before.iter().map(|s| (to_key(s), s)).collect();
    let after_map: BTreeMap<String, &SuspectLinkRecord> =
        after.iter().map(|s| (to_key(s), s)).collect();

    let added: Vec<&&SuspectLinkRecord> = after_map
        .iter()
        .filter(|(k, _)| !before_map.contains_key(*k))
        .map(|(_, v)| v)
        .collect();
    let resolved: Vec<&&SuspectLinkRecord> = before_map
        .iter()
        .filter(|(k, _)| !after_map.contains_key(*k))
        .map(|(_, v)| v)
        .collect();

    json!({
        "added": added,
        "resolved": resolved,
    })
}

/// Applies an RFC 7396 JSON Merge Patch onto `target` in place, preserving all
/// unspecified object fields cleanly.
fn merge_json_patch(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target_map), Value::Object(patch_map)) => {
            for (key, patch_val) in patch_map {
                if patch_val.is_null() {
                    target_map.remove(key);
                } else if let Some(existing) = target_map.get_mut(key) {
                    if existing.is_object() && patch_val.is_object() {
                        merge_json_patch(existing, patch_val);
                    } else {
                        *existing = patch_val.clone();
                    }
                } else {
                    target_map.insert(key.clone(), patch_val.clone());
                }
            }
        }
        (target_slot, patch_val) => {
            *target_slot = patch_val.clone();
        }
    }
}

fn prepare_outline_append(
    doc: &LoadedDocument,
    section_id: &str,
    item_id: &str,
    doc_slug: &str,
) -> Result<String, McpServerError> {
    let mut outline = doc.outline.clone();
    if !append_item_to_section(&mut outline.nodes, section_id, item_id) {
        return Err(McpServerError::NotFound(format!(
            "outline section '{section_id}' not found in document '{doc_slug}'"
        )));
    }
    let directive = outline_schema_directive(doc);
    Ok(format_outline_toml(&outline, Some(&directive)))
}

fn append_item_to_section(nodes: &mut [OutlineNode], section_id: &str, item_id: &str) -> bool {
    for node in nodes {
        if node.id == section_id {
            if !node.items.iter().any(|existing| existing == item_id) {
                node.items.push(item_id.to_owned());
            }
            return true;
        }
        if append_item_to_section(&mut node.children, section_id, item_id) {
            return true;
        }
    }
    false
}

fn outline_schema_directive(doc: &LoadedDocument) -> String {
    doc.outline_schema_directive.clone().unwrap_or_else(|| {
        let outline_dir = doc.outline_path.parent().unwrap_or_else(|| Path::new(""));
        let schema_rel = relative_path_posix(
            outline_dir,
            Path::new(&format!(".doctree/schemas/{OUTLINE_SCHEMA_FILE}")),
        );
        format!("#:schema {schema_rel}")
    })
}

fn extend_sorted_unique(dst: &mut Vec<String>, extra: &[String]) {
    dst.extend(extra.iter().cloned());
    dst.sort();
    dst.dedup();
}

fn write_text_file(path: &Path, content: &str) -> Result<(), McpServerError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| McpServerError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, content).map_err(|source| McpServerError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn path_to_posix(path: &Path) -> String {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_owned()),
            Component::RootDir => parts.push(String::new()),
            Component::Prefix(p) => parts.push(p.as_os_str().to_string_lossy().into_owned()),
        }
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

fn relative_path_posix(from_dir: &Path, to_path: &Path) -> String {
    let from_parts = normalized_components(from_dir);
    let to_parts = normalized_components(to_path);

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut rel = Vec::new();
    for _ in common..from_parts.len() {
        rel.push("..".to_owned());
    }
    for part in &to_parts[common..] {
        rel.push(part.clone());
    }

    if rel.is_empty() {
        ".".to_owned()
    } else {
        rel.join("/")
    }
}

fn normalized_components(path: &Path) -> Vec<String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts
}
