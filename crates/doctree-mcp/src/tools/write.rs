//! All 9 worktree-isolated write MCP tools (`SPEC-REQ-ARCH-001` §8 + M5 ingestion suite).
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
    Authorship, CONFIG_FILE_NAME, CORE_ITEM_SCHEMA_FILE, DocumentProfile, Item, ItemKind,
    ItemStatus, Lifecycle, Link, LoadedDocument, LoadedWorkspace, NewDocumentRequest,
    OUTLINE_SCHEMA_FILE, Outline, OutlineNode, OutlineNodeKind, Provenance, RenderHint, ReviewInfo,
    ValidateOptions, ValidationReport, WorkspaceConfig, compute_normative_hash,
    extract_schema_directive, format_item_toml, format_outline_toml, is_tombstone,
    item_relative_path, load_outline_from_str, load_workspace, mint_unique_id,
    plan_document_scaffold, validate_transition, validate_workspace,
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
use crate::tools::guard::{
    AgentItemStatus, ForbiddenFieldGuard, validate_provenance_entries,
    verify_scaffold_preserves_security_policy,
};

const MAX_VALIDATION_LIST_ROWS: usize = 10_000;

/// Maximum number of new items permitted in a single `propose_batch` call.
pub const MAX_BATCH_ITEMS: usize = 100;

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
    /// Optional lifecycle status (`draft` or `proposed`; defaults to `proposed`).
    /// Never permits `active`, `deprecated`, `split`, `merged`, or `retired`.
    #[serde(default)]
    pub status: Option<AgentItemStatus>,
    /// Optional additional normative notes (included in canonical `normative_hash`).
    #[serde(default)]
    pub normative_notes: Option<String>,
    /// Optional non-normative rationale.
    #[serde(default)]
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// Optional tags (sorted and deduplicated automatically).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Optional external source provenance entries (`[[provenance]]`).
    #[serde(default)]
    pub provenance: Option<Vec<Provenance>>,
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

/// Parameters for `propose_document`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeDocumentParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Unique lowercase document slug matching `^[a-z0-9][a-z0-9_-]{0,63}$`.
    pub slug: String,
    /// Permanent neutral ID prefix matching `^[A-Z][A-Z0-9]{1,5}$`.
    pub prefix: String,
    /// Human-readable document title.
    pub title: String,
    /// Optional authoring and validation profile (`vision`, `requirements`, `architecture`, or `custom`).
    #[serde(default)]
    pub profile: Option<DocumentProfile>,
    /// Optional workspace-relative document directory (defaults to `docs/<slug>`).
    #[serde(default)]
    pub path: Option<String>,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Outline node creation or update entry inside [`ProposeBatchParams`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BatchOutlineNodeSpec {
    /// Stable outline node identifier within the target document.
    pub id: String,
    /// Structural kind (`section` or `subsection`).
    pub kind: OutlineNodeKind,
    /// Section heading text.
    pub title: String,
    /// Optional parent node ID (references an existing node or an earlier node in this batch).
    #[serde(default)]
    pub parent_node_id: Option<String>,
    /// Whether this node participates in hierarchical numbering.
    #[serde(default)]
    pub number: Option<bool>,
    /// Optional rendering instructions for items inside this node.
    #[serde(default)]
    pub render: Option<RenderHint>,
    /// Ordered item references to append (existing permanent IDs or `$temp_id` aliases from `items`).
    #[serde(default)]
    pub items: Option<Vec<String>>,
}

/// Atomic item specification inside [`ProposeBatchParams`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BatchItemSpec {
    /// Optional batch-local alias (must start with `$`, e.g., `"$inv-1"`, and be unique within the batch).
    #[serde(default)]
    pub temp_id: Option<String>,
    /// Semantic item kind.
    pub kind: ItemKind,
    /// Optional lifecycle status (`draft` or `proposed`; defaults to `proposed`).
    #[serde(default)]
    pub status: Option<AgentItemStatus>,
    /// Concise item title.
    pub title: String,
    /// Atomic normative claim text.
    pub statement: String,
    /// Optional additional normative notes (included in canonical `normative_hash`).
    #[serde(default)]
    pub normative_notes: Option<String>,
    /// Optional non-normative rationale.
    #[serde(default)]
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// Optional tags (sorted and deduplicated automatically).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Optional external source provenance entries (`[[provenance]]`).
    #[serde(default)]
    pub provenance: Option<Vec<Provenance>>,
    /// Optional `[ext.*]` extension payloads keyed by extension domain.
    #[serde(default)]
    pub ext: Option<BTreeMap<String, Value>>,
    /// Optional origin author identity (defaults to `"agent:<session_id>"`).
    #[serde(default)]
    pub author: Option<String>,
    /// Optional outline node ID to append the minted item ID to.
    #[serde(default)]
    pub section_node_id: Option<String>,
}

/// Directed traceability link specification inside [`ProposeBatchParams`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BatchLinkSpec {
    /// Source item ID or `$temp_id` alias declared in `items`.
    pub src: String,
    /// Relation name configured in `doctree.toml`.
    pub relation: String,
    /// Target item ID or `$temp_id` alias declared in `items`.
    pub dst: String,
    /// Optional explanatory note for the link.
    #[serde(default)]
    pub note: Option<String>,
}

/// Parameters for `propose_batch`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProposeBatchParams {
    /// Isolated agent worktree session identifier (`^[a-zA-Z0-9_-]{1,64}$`).
    pub session_id: String,
    /// Target document slug configured in `doctree.toml`.
    pub doc: String,
    /// Optional single-line commit summary (prefixed with `spec(mcp):` if omitted).
    #[serde(default)]
    pub commit_message: Option<String>,
    /// Optional outline section/subsection creations or updates.
    #[serde(default)]
    pub outline_nodes: Option<Vec<BatchOutlineNodeSpec>>,
    /// New items to mint and create atomically (up to [`MAX_BATCH_ITEMS`]).
    #[serde(default)]
    pub items: Vec<BatchItemSpec>,
    /// Optional traceability links referencing existing permanent IDs or `$temp_id` aliases.
    #[serde(default)]
    pub links: Option<Vec<BatchLinkSpec>>,
    /// Optional compare-and-swap (CAS) base commit SHA.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Validate and return unified diff without committing (defaults to `false`).
    #[serde(default)]
    pub dry_run: Option<bool>,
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

    /// Scaffolds a new document inside an isolated agent worktree without mutating security settings.
    #[tool(
        name = "propose_document",
        description = "Scaffold a new document (doctree.toml entry, doc.toml, outline.toml, items/) inside an isolated agent Git worktree using doctree-core scaffolding while keeping [mcp], [validation], and existing documents untouched.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_document(
        &self,
        Parameters(params): Parameters<ProposeDocumentParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_document(params))
            .await;
        self.finish_write_outcome(res)
    }

    /// Atomically creates outline nodes, up to 100 items, and cross-links resolving `$temp_id` aliases in one commit.
    #[tool(
        name = "propose_batch",
        description = "Atomically ingest outline nodes, up to 100 draft/proposed items (with provenance and normative_notes), and cross-links using $temp_id aliases in a single validated agent worktree commit. Rolls back cleanly on any failure.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub async fn propose_batch(
        &self,
        Parameters(params): Parameters<ProposeBatchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .run_blocking(move |srv| srv.exec_propose_batch(params))
            .await;
        self.finish_write_outcome(res)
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

        let provenance = params.provenance.unwrap_or_default();
        validate_provenance_entries(&provenance).map_err(McpServerError::InvalidInput)?;

        let existing_ids: BTreeSet<String> = ws
            .all_items()
            .into_iter()
            .map(|loaded| loaded.item.id.clone())
            .collect();
        let id = mint_unique_id(&doc.config.prefix, ws.config.id.length, &existing_ids)?;

        let status = params.status.unwrap_or_default().into_item_status();
        let item = build_proposed_item(
            &ws.config,
            id.clone(),
            &params.doc,
            params.kind,
            status,
            params.title,
            params.statement,
            params.normative_notes,
            params.rationale,
            params.notes,
            params.tags,
            provenance,
            params.ext,
            params.author,
            &session.session_id,
        );
        let normative_hash = item
            .review
            .as_ref()
            .and_then(|r| r.normative_hash.clone())
            .unwrap_or_default();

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
            "status": status.as_str(),
            "path": rel_item_posix,
            "normative_hash": normative_hash,
            "section_node_id": params.section_node_id,
            "provenance_count": item.provenance.len(),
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

    fn exec_propose_document(
        &self,
        params: ProposeDocumentParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;
        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let config_path = ws_root.join(CONFIG_FILE_NAME);
        let raw_config_toml =
            fs::read_to_string(&config_path).map_err(|source| McpServerError::Io {
                path: config_path.clone(),
                source,
            })?;
        let before_config = WorkspaceConfig::from_toml_str(&raw_config_toml, CONFIG_FILE_NAME)?;

        let request = NewDocumentRequest {
            slug: params.slug,
            prefix: params.prefix,
            title: Some(params.title),
            profile: params.profile,
            path: params.path,
        };
        let plan = plan_document_scaffold(&raw_config_toml, &request)?;
        let after_config =
            WorkspaceConfig::from_toml_str(&plan.updated_config_toml, CONFIG_FILE_NAME)?;
        verify_scaffold_preserves_security_policy(&before_config, &after_config)
            .map_err(McpServerError::InvalidInput)?;

        ensure_no_symlink_escape(&ws_root, &plan.rel_path)?;
        let doc_toml_abs = ws_root.join(&plan.doc_toml_path);
        let outline_toml_abs = ws_root.join(&plan.outline_toml_path);
        let items_dir_abs = ws_root.join(&plan.items_dir_path);

        if doc_toml_abs.exists() {
            return Err(McpServerError::InvalidInput(format!(
                "refusing to overwrite existing file '{}'",
                plan.doc_toml_path
            )));
        }
        if outline_toml_abs.exists() {
            return Err(McpServerError::InvalidInput(format!(
                "refusing to overwrite existing file '{}'",
                plan.outline_toml_path
            )));
        }

        // Canonicalize scaffolded outline.toml so `format_outline_toml` matches
        // verbatim during pre-commit canonical formatting checks (scaffold emits
        // an explicit `nodes = []`, while `format_outline_toml` omits empty `nodes`).
        let (outline, outline_directive) =
            load_outline_from_str(Path::new(&plan.outline_toml_path), &plan.outline_toml)?;
        let canonical_outline = format_outline_toml(
            &outline,
            outline_directive
                .as_deref()
                .or_else(|| extract_schema_directive(&plan.outline_toml)),
        );

        let write_res = (|| -> Result<(), McpServerError> {
            fs::create_dir_all(&items_dir_abs).map_err(|source| McpServerError::Io {
                path: items_dir_abs.clone(),
                source,
            })?;
            write_text_file(&config_path, &plan.updated_config_toml)?;
            write_text_file(&doc_toml_abs, &plan.doc_toml)?;
            write_text_file(&outline_toml_abs, &canonical_outline)?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = manager.reset_session(&session);
            return Err(err);
        }

        let modified_paths = vec![
            CONFIG_FILE_NAME.to_owned(),
            plan.doc_toml_path.clone(),
            plan.outline_toml_path.clone(),
        ];
        let extra = json!({
            "slug": plan.slug,
            "prefix": plan.prefix,
            "title": plan.title,
            "profile": plan.profile.map(DocumentProfile::as_str),
            "path": plan.rel_path,
            "doc_toml_path": plan.doc_toml_path,
            "outline_toml_path": plan.outline_toml_path,
            "items_dir_path": plan.items_dir_path,
            "added_relations": plan.added_relations,
            "modified_paths": modified_paths,
        });
        let commit_msg = format!("spec(mcp): propose new document {}", plan.slug);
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

    #[allow(clippy::too_many_lines)]
    fn exec_propose_batch(
        &self,
        params: ProposeBatchParams,
    ) -> Result<WriteToolOutcome, McpServerError> {
        self.ensure_writable()?;

        let outline_specs = params.outline_nodes.unwrap_or_default();
        let link_specs = params.links.unwrap_or_default();
        let item_specs = params.items;

        if item_specs.is_empty() && outline_specs.is_empty() && link_specs.is_empty() {
            return Err(McpServerError::InvalidInput(
                "propose_batch requires at least one item, outline node, or link".to_owned(),
            ));
        }
        if item_specs.len() > MAX_BATCH_ITEMS {
            return Err(McpServerError::InvalidInput(format!(
                "propose_batch supports at most {MAX_BATCH_ITEMS} items per call (got {})",
                item_specs.len()
            )));
        }

        let config = self.config_snapshot()?;
        let manager = self.worktree_manager(&config);
        let dry_run = params.dry_run.unwrap_or(false);
        let session = manager.ensure_session(&params.session_id, params.base_sha.as_deref())?;
        let ws_root = manager.worktree_workspace_path(&session)?;

        let ws = load_workspace(&ws_root)?;
        let doc = ws.document(&params.doc).ok_or_else(|| {
            McpServerError::NotFound(format!("document not found: {}", params.doc))
        })?;

        // Phase 1: Validate items, provenance, allowed kinds, and mint unique IDs in memory.
        let mut existing_ids: BTreeSet<String> = ws
            .all_items()
            .into_iter()
            .map(|loaded| loaded.item.id.clone())
            .collect();
        let mut id_map: BTreeMap<String, String> = BTreeMap::new();
        let mut new_items: Vec<(Option<String>, Option<String>, Item)> =
            Vec::with_capacity(item_specs.len());
        let mut new_item_indices: BTreeMap<String, usize> = BTreeMap::new();

        for (idx, spec) in item_specs.into_iter().enumerate() {
            if let Some(allowed) = &doc.config.allowed_kinds
                && !allowed.contains(&spec.kind)
            {
                return Err(McpServerError::InvalidInput(format!(
                    "items[{idx}]: item kind '{}' is not allowed in document '{}'",
                    spec.kind, params.doc
                )));
            }

            let provenance = spec.provenance.unwrap_or_default();
            validate_provenance_entries(&provenance)
                .map_err(|msg| McpServerError::InvalidInput(format!("items[{idx}]: {msg}")))?;

            let temp_id = match spec.temp_id {
                Some(raw) => {
                    validate_temp_id(&raw).map_err(|msg| {
                        McpServerError::InvalidInput(format!("items[{idx}]: {msg}"))
                    })?;
                    if id_map.contains_key(&raw) {
                        return Err(McpServerError::InvalidInput(format!(
                            "items[{idx}]: duplicate temp_id '{raw}'"
                        )));
                    }
                    Some(raw)
                }
                None => None,
            };

            let id = mint_unique_id(&doc.config.prefix, ws.config.id.length, &existing_ids)?;
            existing_ids.insert(id.clone());
            if let Some(alias) = &temp_id {
                id_map.insert(alias.clone(), id.clone());
            }

            let status = spec.status.unwrap_or_default().into_item_status();
            let item = build_proposed_item(
                &ws.config,
                id.clone(),
                &params.doc,
                spec.kind,
                status,
                spec.title,
                spec.statement,
                spec.normative_notes,
                spec.rationale,
                spec.notes,
                spec.tags,
                provenance,
                spec.ext,
                spec.author,
                &session.session_id,
            );

            let pos = new_items.len();
            new_item_indices.insert(id, pos);
            new_items.push((temp_id, spec.section_node_id, item));
        }

        // Phase 2: Build combined view of existing + new items and validate/apply outline updates.
        let mut updated_outline = doc.outline.clone();
        let mut outline_changed = false;
        let known_item_ids: BTreeSet<String> = ws
            .all_items()
            .into_iter()
            .map(|loaded| loaded.item.id.clone())
            .chain(new_item_indices.keys().cloned())
            .collect();

        for (idx, node_spec) in outline_specs.into_iter().enumerate() {
            let node_id = node_spec.id.trim().to_owned();
            if node_id.is_empty() {
                return Err(McpServerError::InvalidInput(format!(
                    "outline_nodes[{idx}].id must not be empty"
                )));
            }
            let title = node_spec.title.trim().to_owned();
            if title.is_empty() {
                return Err(McpServerError::InvalidInput(format!(
                    "outline_nodes[{idx}].title must not be empty"
                )));
            }

            let mut resolved_items = Vec::new();
            for raw_ref in node_spec.items.unwrap_or_default() {
                let resolved =
                    resolve_batch_ref(&raw_ref, &id_map, &known_item_ids).map_err(|msg| {
                        McpServerError::InvalidInput(format!("outline_nodes[{idx}]: {msg}"))
                    })?;
                if !resolved_items.contains(&resolved) {
                    resolved_items.push(resolved);
                }
            }

            if let Some(existing_node) = find_outline_node_mut(&mut updated_outline.nodes, &node_id)
            {
                existing_node.title = title;
                if let Some(number) = node_spec.number {
                    existing_node.number = Some(number);
                }
                if let Some(render) = node_spec.render {
                    existing_node.render = Some(render);
                }
                for item_id in resolved_items {
                    if !existing_node.items.contains(&item_id) {
                        existing_node.items.push(item_id);
                    }
                }
            } else {
                let new_node = OutlineNode {
                    id: node_id.clone(),
                    kind: node_spec.kind,
                    title,
                    number: node_spec.number,
                    render: node_spec.render,
                    items: resolved_items,
                    children: Vec::new(),
                };
                if let Some(parent_id) = node_spec.parent_node_id.as_deref() {
                    let parent = find_outline_node_mut(&mut updated_outline.nodes, parent_id)
                        .ok_or_else(|| {
                            McpServerError::NotFound(format!(
                                "outline_nodes[{idx}]: parent node '{parent_id}' not found in document '{}'",
                                params.doc
                            ))
                        })?;
                    parent.children.push(new_node);
                } else {
                    updated_outline.nodes.push(new_node);
                }
            }
            outline_changed = true;
        }

        for (_temp_id, section_node_id, item) in &new_items {
            if let Some(sec_id) = section_node_id.as_deref() {
                if !append_item_to_section(&mut updated_outline.nodes, sec_id, &item.id) {
                    return Err(McpServerError::NotFound(format!(
                        "outline section '{sec_id}' not found in document '{}'",
                        params.doc
                    )));
                }
                outline_changed = true;
            }
        }

        // Phase 3: Resolve and validate all links against combined graph (existing + new).
        let mut adjacency: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
        for loaded in ws.all_items() {
            for link in &loaded.item.links {
                adjacency
                    .entry(link.relation.clone())
                    .or_default()
                    .entry(loaded.item.id.clone())
                    .or_default()
                    .push(link.target.clone());
            }
        }

        let mut modified_existing: BTreeMap<String, Item> = BTreeMap::new();
        let mut created_links = Vec::with_capacity(link_specs.len());

        for (idx, link_spec) in link_specs.into_iter().enumerate() {
            let src_id = resolve_batch_ref(&link_spec.src, &id_map, &known_item_ids)
                .map_err(|msg| McpServerError::InvalidInput(format!("links[{idx}].src: {msg}")))?;
            let dst_id = resolve_batch_ref(&link_spec.dst, &id_map, &known_item_ids)
                .map_err(|msg| McpServerError::InvalidInput(format!("links[{idx}].dst: {msg}")))?;

            let (src_kind, src_links_snapshot) = if let Some(&pos) = new_item_indices.get(&src_id) {
                (&new_items[pos].2.kind, &new_items[pos].2.links)
            } else if let Some(modified) = modified_existing.get(&src_id) {
                (&modified.kind, &modified.links)
            } else if let Some(existing) = ws.item(&src_id) {
                (&existing.item.kind, &existing.item.links)
            } else {
                return Err(McpServerError::NotFound(format!(
                    "links[{idx}]: source item not found: {src_id}"
                )));
            };

            let (dst_kind, dst_status) = if let Some(&pos) = new_item_indices.get(&dst_id) {
                (new_items[pos].2.kind, new_items[pos].2.status)
            } else if let Some(existing) = ws.item(&dst_id) {
                (existing.item.kind, existing.item.status)
            } else {
                return Err(McpServerError::NotFound(format!(
                    "links[{idx}]: target item not found: {dst_id}"
                )));
            };

            validate_link_rule_with_adjacency(
                &ws,
                *src_kind,
                &src_id,
                dst_kind,
                dst_status,
                &dst_id,
                &link_spec.relation,
                adjacency.get(&link_spec.relation),
            )
            .map_err(|err| match err {
                McpServerError::InvalidInput(msg) => {
                    McpServerError::InvalidInput(format!("links[{idx}]: {msg}"))
                }
                other => other,
            })?;

            if src_links_snapshot
                .iter()
                .any(|l| l.relation == link_spec.relation && l.target == dst_id)
            {
                return Err(McpServerError::InvalidInput(format!(
                    "links[{idx}]: link '{src_id}' -> '{dst_id}' ({}) already exists",
                    link_spec.relation
                )));
            }

            // Spec §8: leave target_hash, reviewed_by, and reviewed_at strictly unset.
            let new_link = Link {
                relation: link_spec.relation.clone(),
                target: dst_id.clone(),
                target_hash: None,
                reviewed_by: None,
                reviewed_at: None,
                note: link_spec.note,
            };

            if let Some(&pos) = new_item_indices.get(&src_id) {
                new_items[pos].2.links.push(new_link);
            } else {
                let entry = modified_existing.entry(src_id.clone()).or_insert_with(|| {
                    ws.item(&src_id)
                        .expect("existing source verified")
                        .item
                        .clone()
                });
                entry.links.push(new_link);
            }

            adjacency
                .entry(link_spec.relation.clone())
                .or_default()
                .entry(src_id.clone())
                .or_default()
                .push(dst_id.clone());

            created_links.push(json!({
                "src": src_id,
                "relation": link_spec.relation,
                "dst": dst_id,
            }));
        }

        // Phase 4: Persist all files inside the worktree; rollback cleanly on any I/O failure.
        let mut modified_paths_set = BTreeSet::new();
        let mut created_items = Vec::with_capacity(new_items.len());
        let item_count = new_items.len();

        let write_res = (|| -> Result<(), McpServerError> {
            for (temp_id, section_node_id, item) in new_items {
                let rel_item_path =
                    item_relative_path(&doc.config.path, &item.id, ws.config.storage.shard_depth)?;
                let rel_item_dir = rel_item_path.parent().unwrap_or_else(|| Path::new(""));
                let item_schema_rel = relative_path_posix(
                    rel_item_dir,
                    Path::new(&format!(".doctree/schemas/{CORE_ITEM_SCHEMA_FILE}")),
                );
                let schema_directive = format!("#:schema {item_schema_rel}");
                let formatted = format_item_toml(&item, Some(&schema_directive));
                write_text_file(&ws_root.join(&rel_item_path), &formatted)?;

                let rel_posix = path_to_posix(&rel_item_path);
                modified_paths_set.insert(rel_posix.clone());
                created_items.push(json!({
                    "id": item.id,
                    "temp_id": temp_id,
                    "doc": item.doc,
                    "kind": item.kind.as_str(),
                    "status": item.status.as_str(),
                    "path": rel_posix,
                    "normative_hash": item.review.as_ref().and_then(|r| r.normative_hash.as_deref()),
                    "section_node_id": section_node_id,
                    "provenance_count": item.provenance.len(),
                }));
            }

            for (existing_id, updated_item) in modified_existing {
                let loaded = ws
                    .item(&existing_id)
                    .expect("existing modified item present");
                let formatted = format_item_toml(&updated_item, loaded.schema_directive.as_deref());
                write_text_file(&ws_root.join(&loaded.source_path), &formatted)?;
                modified_paths_set.insert(loaded.source_path_posix());
            }

            if outline_changed {
                let directive = outline_schema_directive(doc);
                let formatted = format_outline_toml(&updated_outline, Some(&directive));
                write_text_file(&ws_root.join(&doc.outline_path), &formatted)?;
                modified_paths_set.insert(path_to_posix(&doc.outline_path));
            }
            Ok(())
        })();

        if let Err(err) = write_res {
            let _ = manager.reset_session(&session);
            return Err(err);
        }

        let modified_paths: Vec<String> = modified_paths_set.into_iter().collect();
        let extra = json!({
            "doc": params.doc,
            "id_map": id_map,
            "created_items": created_items,
            "created_links": created_links,
            "modified_paths": modified_paths,
        });
        let commit_msg = sanitize_batch_commit_message(
            params.commit_message.as_deref(),
            &params.doc,
            item_count,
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
    validate_link_rule_with_adjacency(
        ws,
        src.kind,
        &src.id,
        dst.kind,
        dst.status,
        &dst.id,
        relation,
        Some(&adj),
    )
}

#[allow(clippy::too_many_arguments)]
fn validate_link_rule_with_adjacency(
    ws: &LoadedWorkspace,
    src_kind: ItemKind,
    src_id: &str,
    dst_kind: ItemKind,
    dst_status: ItemStatus,
    dst_id: &str,
    relation: &str,
    adjacency: Option<&BTreeMap<String, Vec<String>>>,
) -> Result<(), McpServerError> {
    if relation.trim().is_empty() {
        return Err(McpServerError::InvalidInput(
            "link relation must not be empty".to_owned(),
        ));
    }

    if ws.config.validation.forbid_links_to_tombstones && is_tombstone(dst_status) {
        return Err(McpServerError::InvalidInput(format!(
            "cannot link to tombstone item '{dst_id}' (status '{dst_status}')"
        )));
    }

    if let Some(rule) = ws.config.links.relations.get(relation) {
        if !rule.allowed_from.is_empty() && !rule.allowed_from.contains(&src_kind) {
            return Err(McpServerError::InvalidInput(format!(
                "relation '{relation}' is not allowed from item kind '{src_kind}'"
            )));
        }
        if !rule.allowed_to.is_empty() && !rule.allowed_to.contains(&dst_kind) {
            return Err(McpServerError::InvalidInput(format!(
                "relation '{relation}' is not allowed to target item '{dst_id}' of kind '{dst_kind}'"
            )));
        }
        if rule.acyclic && creates_cycle_in_map(adjacency, src_id, dst_id) {
            return Err(McpServerError::InvalidInput(format!(
                "adding link '{src_id}' -> '{dst_id}' ({relation}) would introduce a cycle in acyclic relation '{relation}'"
            )));
        }
    }

    Ok(())
}

fn creates_cycle_in_map(
    adjacency: Option<&BTreeMap<String, Vec<String>>>,
    src_id: &str,
    dst_id: &str,
) -> bool {
    if src_id == dst_id {
        return true;
    }
    let Some(adj) = adjacency else {
        return false;
    };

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

#[allow(clippy::too_many_arguments)]
fn build_proposed_item(
    config: &WorkspaceConfig,
    id: String,
    doc: &str,
    kind: ItemKind,
    status: ItemStatus,
    title: String,
    statement: String,
    normative_notes: Option<String>,
    rationale: Option<String>,
    notes: Option<String>,
    tags: Option<Vec<String>>,
    provenance: Vec<Provenance>,
    ext: Option<BTreeMap<String, Value>>,
    author: Option<String>,
    session_id: &str,
) -> Item {
    let mut sorted_tags = tags.unwrap_or_default();
    sorted_tags.sort();
    sorted_tags.dedup();

    let origin_author = author
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| format!("agent:{session_id}"));

    let mut item = Item {
        schema_version: config.project.schema_version.clone(),
        id,
        doc: doc.to_owned(),
        kind,
        status,
        title,
        statement,
        normative_notes,
        rationale,
        notes,
        tags: sorted_tags,
        review: None,
        authorship: Authorship {
            origin_author,
            contributors: Vec::new(),
            source_system: Some("mcp".to_owned()),
        },
        provenance,
        links: Vec::new(),
        lifecycle: None,
        meta: None,
        ext: ext.unwrap_or_default(),
    };

    let normative_hash = compute_normative_hash(&item, config);
    item.review = Some(ReviewInfo {
        normative_hash: Some(normative_hash),
        reviewed_hash: None,
        ratified_by: None,
        ratified_at: None,
    });
    item
}

fn validate_temp_id(temp_id: &str) -> Result<(), String> {
    let Some(suffix) = temp_id.strip_prefix('$') else {
        return Err(format!("invalid temp_id '{temp_id}': must start with '$'"));
    };
    if suffix.is_empty() || suffix.len() > 64 {
        return Err(format!(
            "invalid temp_id '{temp_id}': suffix after '$' must be 1-64 characters"
        ));
    }
    if !suffix
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!(
            "invalid temp_id '{temp_id}': suffix may only contain ASCII letters, digits, '_', and '-'"
        ));
    }
    Ok(())
}

fn resolve_batch_ref(
    raw_ref: &str,
    id_map: &BTreeMap<String, String>,
    known_item_ids: &BTreeSet<String>,
) -> Result<String, String> {
    if raw_ref.starts_with('$') {
        id_map
            .get(raw_ref)
            .cloned()
            .ok_or_else(|| format!("unknown temp_id '{raw_ref}'"))
    } else if known_item_ids.contains(raw_ref) {
        Ok(raw_ref.to_owned())
    } else {
        Err(format!("referenced item '{raw_ref}' not found"))
    }
}

fn find_outline_node_mut<'a>(
    nodes: &'a mut [OutlineNode],
    node_id: &str,
) -> Option<&'a mut OutlineNode> {
    for node in nodes {
        if node.id == node_id {
            return Some(node);
        }
        if let Some(found) = find_outline_node_mut(&mut node.children, node_id) {
            return Some(found);
        }
    }
    None
}

fn sanitize_batch_commit_message(raw: Option<&str>, doc_slug: &str, item_count: usize) -> String {
    let fallback = format!("spec(mcp): propose batch of {item_count} item(s) in {doc_slug}");
    let Some(raw) = raw else {
        return fallback;
    };
    let single_line: String = raw
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .collect();
    let collapsed = single_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        fallback
    } else if collapsed.starts_with("spec(mcp):") {
        collapsed
    } else {
        format!("spec(mcp): {collapsed}")
    }
}

fn ensure_no_symlink_escape(ws_root: &Path, rel_path: &str) -> Result<(), McpServerError> {
    let canonical_root = ws_root
        .canonicalize()
        .map_err(|source| McpServerError::Io {
            path: ws_root.to_path_buf(),
            source,
        })?;
    let mut cursor = canonical_root.clone();
    for segment in rel_path.split('/').filter(|s| !s.is_empty()) {
        cursor.push(segment);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = cursor.canonicalize().map_err(|source| McpServerError::Io {
                    path: cursor.clone(),
                    source,
                })?;
                if !target.starts_with(&canonical_root) {
                    return Err(McpServerError::InvalidInput(format!(
                        "document path '{rel_path}' escapes workspace root via symlink"
                    )));
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(source) => {
                return Err(McpServerError::Io {
                    path: cursor,
                    source,
                });
            }
        }
    }
    Ok(())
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
