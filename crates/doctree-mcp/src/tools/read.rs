//! All 12 read-only MCP tools defined by `SPEC-REQ-ARCH-001` §8.
//!
//! These tools read strictly from the transient [`doctree_store::StorageBackend`]
//! read model, `doctree-git` read-only object database helpers, and `doctree-render`.
//! None of them modify any tracked file on disk.

use std::collections::{BTreeMap, BTreeSet};

use doctree_core::{ItemKind, compute_normative_hash, load_workspace_with_config};
use doctree_git::diff_refs;
use doctree_render::{RenderOptions, render_markdown, render_section_preview};
use doctree_store::{SearchQuery, StorageBackend};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::server::{DoctreeMcpServer, McpServerError};

const DEFAULT_LIST_LIMIT: usize = 50;
const DEFAULT_TRACE_DEPTH: u32 = 3;

/// Parameters for `get_item`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetItemParams {
    /// Permanent Crockford Base32 item identifier (e.g., `"PV-7K2M9P4X"`).
    pub id: String,
    /// Whether to include `[ext.*]` extension payloads (defaults to `true`).
    #[serde(default)]
    pub include_ext: Option<bool>,
}

/// Parameters for `get_subtree`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetSubtreeParams {
    /// Stable outline node identifier (e.g., `"sec-invariants"`).
    pub node_id: String,
    /// Optional maximum descendant depth relative to `node_id`.
    #[serde(default)]
    pub depth: Option<u32>,
    /// Maximum number of items to return (defaults to `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Zero-based pagination offset (defaults to `0`).
    #[serde(default)]
    pub offset: Option<usize>,
}

/// Parameters for `get_outline`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetOutlineParams {
    /// Document slug configured in `doctree.toml` (e.g., `"vision"`).
    pub doc: String,
}

/// Parameters for `search_items`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SearchItemsParams {
    /// Full-text search query string.
    pub query: String,
    /// Optional semantic item kind filter.
    #[serde(default)]
    pub kind: Option<ItemKind>,
    /// Optional tag filters (items must contain all specified tags).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Optional document slug filter.
    #[serde(default)]
    pub doc: Option<String>,
    /// Maximum number of hits to return (defaults to `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Zero-based pagination offset (defaults to `0`).
    #[serde(default)]
    pub offset: Option<usize>,
}

/// Parameters for `trace_upstream` and `trace_downstream`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TraceParams {
    /// Starting permanent item identifier.
    pub id: String,
    /// Optional relation name filter (e.g., `"verifies"`, `"verified_by"`).
    #[serde(default)]
    pub relation: Option<String>,
    /// Maximum traversal hop depth (defaults to `3`).
    #[serde(default)]
    pub max_depth: Option<u32>,
}

/// Parameters for `impact_analysis`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ImpactAnalysisParams {
    /// Target permanent item identifier to analyze.
    pub id: String,
    /// Optional candidate replacement `statement` used to simulate normative hash
    /// drift in memory without writing to disk.
    #[serde(default)]
    pub proposed_statement: Option<String>,
    /// Maximum graph traversal depth (defaults to `3`).
    #[serde(default)]
    pub max_depth: Option<u32>,
}

/// Parameters for `list_suspect_links`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListSuspectLinksParams {
    /// Optional document slug filter (matches links whose source or target belongs to `doc`).
    #[serde(default)]
    pub doc: Option<String>,
    /// Maximum number of rows to return (defaults to `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Zero-based pagination offset (defaults to `0`).
    #[serde(default)]
    pub offset: Option<usize>,
}

/// Parameters for `coverage_report`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CoverageReportParams {
    /// Optional document slug filter (`None` covers the entire workspace).
    #[serde(default)]
    pub doc: Option<String>,
}

/// Parameters for `diff_refs`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DiffRefsParams {
    /// Base Git ref (branch, tag, SHA, or revspec such as `HEAD~1`).
    pub base_ref: String,
    /// Head Git ref to compare against `base_ref`.
    pub head_ref: String,
}

/// Parameters for `get_provenance`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetProvenanceParams {
    /// Permanent item identifier.
    pub id: String,
}

/// Parameters for `render_preview`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RenderPreviewParams {
    /// Document slug configured in `doctree.toml`.
    pub doc: String,
    /// Optional outline node ID to preview; omit to render the full document.
    #[serde(default)]
    pub node_id: Option<String>,
    /// Include `draft` items in the preview (defaults to `false`).
    #[serde(default)]
    pub include_drafts: Option<bool>,
}

/// Summary of the analyzed item in [`ImpactAnalysisResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImpactItemSummary {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Computed hierarchical display number, if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
    /// Current canonical normative hash in the workspace.
    pub normative_hash: String,
    /// Simulated canonical normative hash when `proposed_statement` is supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_normative_hash: Option<String>,
    /// Whether `proposed_statement` changes the canonical normative hash.
    pub normative_hash_changed: bool,
    /// Last human-ratified normative hash, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_hash: Option<String>,
    /// Whether the item is currently (or would become) unratified relative to `reviewed_hash`.
    pub is_unratified: bool,
}

/// Single affected traceability edge returned by [`ImpactAnalysisResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AffectedEdge {
    /// Source item ID owning the link.
    pub src_id: String,
    /// Relation name.
    pub relation: String,
    /// Target item ID.
    pub dst_id: String,
    /// Hop distance from the analyzed item (`1` = direct edge).
    pub depth: u32,
    /// Direction relative to the analyzed item (`"incoming"` or `"outgoing"`).
    pub direction: String,
    /// Whether the edge is suspect now or under `proposed_statement`.
    pub suspect: bool,
    /// Whether this edge becomes suspect specifically because of `proposed_statement`.
    pub newly_suspect: bool,
    /// Human-readable explanation when suspect, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Result payload returned by `impact_analysis`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImpactAnalysisResult {
    /// Summary of the analyzed item and any simulated normative hash delta.
    pub item: ImpactItemSummary,
    /// Downstream and incoming edges affected up to `max_depth`.
    pub affected_edges: Vec<AffectedEdge>,
    /// Edges that transition from non-suspect to suspect under `proposed_statement`.
    pub newly_suspect_links: Vec<AffectedEdge>,
    /// Sorted unique outline display sections affected (e.g., `["1.1", "3"]`).
    pub affected_sections: Vec<String>,
}

#[tool_router(router = read_tool_router, vis = "pub")]
impl DoctreeMcpServer {
    /// Retrieves a full item record, computed display number, links, and Git commit SHA.
    #[tool(
        name = "get_item",
        description = "Retrieve a single specification item by permanent ID with computed display number, links, optional [ext.*] payloads, and last Git commit SHA.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn get_item(
        &self,
        Parameters(params): Parameters<GetItemParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let include_ext = params.include_ext.unwrap_or(true);
        let id = params.id;
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let item = srv
                    .store()
                    .get_item(&id, include_ext)?
                    .ok_or_else(|| McpServerError::NotFound(format!("item not found: {id}")))?;
                Ok(serde_json::to_value(item)?)
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Retrieves a paginated list of items contained under an outline node.
    #[tool(
        name = "get_subtree",
        description = "Retrieve ordered specification items nested under an outline node ID with optional depth limit and pagination.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn get_subtree(
        &self,
        Parameters(params): Parameters<GetSubtreeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let offset = params.offset.unwrap_or(0);
        let node_id = params.node_id;
        let depth = params.depth;
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let page = srv.store().get_subtree(&node_id, depth, limit, offset)?;
                Ok(serde_json::to_value(page)?)
            })
            .await;
        self.finish_tool_result(res, Some(offset))
    }

    /// Retrieves the full hierarchical outline tree and computed display numbers for a document.
    #[tool(
        name = "get_outline",
        description = "Retrieve the complete ordered outline tree and computed hierarchical display numbers for a document slug.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn get_outline(
        &self,
        Parameters(params): Parameters<GetOutlineParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let doc = params.doc;
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let nodes = srv.store().get_outline(&doc)?;
                Ok(json!({
                    "doc": doc,
                    "nodes": nodes,
                }))
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Executes a ranked FTS5 full-text search with optional kind, tag, and document filters.
    #[tool(
        name = "search_items",
        description = "Run a ranked full-text search (FTS5) over specification items with optional kind, tag, and document filters.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn search_items(
        &self,
        Parameters(params): Parameters<SearchItemsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let offset = params.offset.unwrap_or(0);
        let query = SearchQuery {
            query: params.query,
            doc: params.doc,
            kind: params.kind,
            status: None,
            tags: params.tags.unwrap_or_default(),
            limit,
            offset,
        };
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let page = srv.store().search_items(&query)?;
                Ok(serde_json::to_value(page)?)
            })
            .await;
        self.finish_tool_result(res, Some(offset))
    }

    /// Traces incoming traceability edges (`dst_id -> src_id`) safely terminating on cycles.
    #[tool(
        name = "trace_upstream",
        description = "Perform a cycle-safe upstream traceability traversal following incoming links up to max_depth.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn trace_upstream(
        &self,
        Parameters(params): Parameters<TraceParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = params.id;
        let relation = params.relation;
        let max_depth = params.max_depth.unwrap_or(DEFAULT_TRACE_DEPTH);
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let nodes = srv
                    .store()
                    .trace_upstream(&id, relation.as_deref(), max_depth)?;
                Ok(json!({
                    "id": id,
                    "relation": relation,
                    "max_depth": max_depth,
                    "nodes": nodes,
                }))
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Traces outgoing traceability edges (`src_id -> dst_id`) safely terminating on cycles.
    #[tool(
        name = "trace_downstream",
        description = "Perform a cycle-safe downstream traceability traversal following outgoing links up to max_depth.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn trace_downstream(
        &self,
        Parameters(params): Parameters<TraceParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = params.id;
        let relation = params.relation;
        let max_depth = params.max_depth.unwrap_or(DEFAULT_TRACE_DEPTH);
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let nodes = srv
                    .store()
                    .trace_downstream(&id, relation.as_deref(), max_depth)?;
                Ok(json!({
                    "id": id,
                    "relation": relation,
                    "max_depth": max_depth,
                    "nodes": nodes,
                }))
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Analyzes semantic impact of an item (or a proposed replacement statement without writing to disk).
    #[tool(
        name = "impact_analysis",
        description = "Predict normative hash delta, affected traceability edges, newly suspect links, and affected outline sections without modifying any file on disk.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn impact_analysis(
        &self,
        Parameters(params): Parameters<ImpactAnalysisParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = params.id;
        let proposed_statement = params.proposed_statement;
        let max_depth = params.max_depth.unwrap_or(DEFAULT_TRACE_DEPTH);
        let res = self
            .run_blocking(move |srv| {
                let result =
                    srv.compute_impact_analysis(&id, proposed_statement.as_deref(), max_depth)?;
                Ok(serde_json::to_value(result)?)
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Lists suspect traceability links where recorded `target_hash` differs from current hash.
    #[tool(
        name = "list_suspect_links",
        description = "List suspect traceability links from v_suspect_links where recorded target_hash differs from the target's current normative hash.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn list_suspect_links(
        &self,
        Parameters(params): Parameters<ListSuspectLinksParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let doc = params.doc;
        let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let offset = params.offset.unwrap_or(0);
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let suspect_links =
                    srv.store()
                        .list_suspect_links(doc.as_deref(), limit, offset)?;
                let next_offset = if suspect_links.len() == limit && limit > 0 {
                    Some(offset + suspect_links.len())
                } else {
                    None
                };
                Ok(json!({
                    "doc": doc,
                    "offset": offset,
                    "limit": limit,
                    "next_offset": next_offset,
                    "suspect_links": suspect_links,
                }))
            })
            .await;
        self.finish_tool_result(res, Some(offset))
    }

    /// Reports verification, orphan, suspect-link, and ratification coverage metrics.
    #[tool(
        name = "coverage_report",
        description = "Return aggregated verification, orphan, suspect-link, and unratified item coverage metrics for a document or the whole workspace.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn coverage_report(
        &self,
        Parameters(params): Parameters<CoverageReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let doc = params.doc;
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let report = srv.store().coverage_report(doc.as_deref())?;
                Ok(serde_json::to_value(report)?)
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Computes a semantic diff between two Git refs without mutating the working tree.
    #[tool(
        name = "diff_refs",
        description = "Compute added, removed, normatively modified, cosmetically modified, status-changed, tombstoned items, and link changes between two Git refs.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn diff_refs(
        &self,
        Parameters(params): Parameters<DiffRefsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let base_ref = params.base_ref;
        let head_ref = params.head_ref;
        let res = self
            .run_blocking(move |srv| {
                let report = diff_refs(srv.root(), &base_ref, &head_ref)?;
                Ok(serde_json::to_value(report)?)
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Returns authorship, external sources, and Git commit provenance for an item.
    #[tool(
        name = "get_provenance",
        description = "Retrieve origin author, contributors, external provenance records, and Git commit provenance metadata for an item ID.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn get_provenance(
        &self,
        Parameters(params): Parameters<GetProvenanceParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = params.id;
        let res = self
            .run_blocking(move |srv| {
                srv.ensure_fresh()?;
                let prov = srv
                    .store()
                    .get_provenance(&id)?
                    .ok_or_else(|| McpServerError::NotFound(format!("item not found: {id}")))?;
                Ok(serde_json::to_value(prov)?)
            })
            .await;
        self.finish_tool_result(res, None)
    }

    /// Renders a deterministic Markdown preview for a document or single outline node.
    #[tool(
        name = "render_preview",
        description = "Render a deterministic Markdown preview for an entire document or a specific outline node ID without writing any file to disk.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn render_preview(
        &self,
        Parameters(params): Parameters<RenderPreviewParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let doc = params.doc;
        let node_id = params.node_id;
        let include_drafts = params.include_drafts.unwrap_or(false);
        let res = self
            .run_blocking(move |srv| {
                let workspace = load_workspace_with_config(srv.root(), srv.config_path())?;
                let options = RenderOptions { include_drafts };
                let markdown = match node_id.as_deref() {
                    Some(nid) => render_section_preview(&workspace, &doc, nid, &options)?,
                    None => render_markdown(&workspace, &doc, &options)?,
                };
                Ok(json!({
                    "doc": doc,
                    "node_id": node_id,
                    "include_drafts": include_drafts,
                    "markdown": markdown,
                }))
            })
            .await;
        self.finish_tool_result(res, None)
    }
}

impl DoctreeMcpServer {
    fn finish_tool_result(
        &self,
        res: Result<Value, McpServerError>,
        initial_offset: Option<usize>,
    ) -> Result<CallToolResult, ErrorData> {
        match res {
            Ok(value) => self.wrap_tool_json(&value, initial_offset),
            Err(err) => Ok(err.into_call_tool_error()),
        }
    }

    /// Computes impact analysis synchronously (shared by the `impact_analysis` tool and tests).
    ///
    /// When `proposed_statement` is supplied, computes the candidate normative hash via
    /// [`doctree_core::compute_normative_hash`] strictly in memory without modifying any file.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError`] if the item does not exist or reading the store/workspace fails.
    pub fn compute_impact_analysis(
        &self,
        id: &str,
        proposed_statement: Option<&str>,
        max_depth: u32,
    ) -> Result<ImpactAnalysisResult, McpServerError> {
        self.ensure_fresh()?;

        let item = self
            .store()
            .get_item(id, true)?
            .ok_or_else(|| McpServerError::NotFound(format!("item not found: {id}")))?;

        let workspace = load_workspace_with_config(self.root(), self.config_path())?;
        let config = &workspace.config;

        let (proposed_normative_hash, normative_hash_changed) =
            if let Some(new_stmt) = proposed_statement {
                let loaded = workspace
                    .loaded_items_by_id()
                    .get(id)
                    .copied()
                    .ok_or_else(|| McpServerError::NotFound(format!("item not found: {id}")))?;
                let mut candidate_item = loaded.item.clone();
                new_stmt.clone_into(&mut candidate_item.statement);
                let new_hash = compute_normative_hash(&candidate_item, config);
                let changed = new_hash != item.normative_hash;
                (Some(new_hash), changed)
            } else {
                (None, false)
            };

        let effective_hash = proposed_normative_hash
            .as_deref()
            .unwrap_or(&item.normative_hash);
        let is_unratified = item
            .reviewed_hash
            .as_deref()
            .is_none_or(|reviewed| reviewed != effective_hash);

        let upstream = self.store().trace_upstream(id, None, max_depth)?;
        let downstream = self.store().trace_downstream(id, None, max_depth)?;

        let mut edge_map: BTreeMap<(String, String, String), AffectedEdge> = BTreeMap::new();
        let mut sections: BTreeSet<String> = BTreeSet::new();
        if let Some(sec) = item.display_num.as_ref().or(item.node_id.as_ref()) {
            sections.insert(sec.clone());
        }

        collect_incoming_edges(
            upstream,
            id,
            &item.normative_hash,
            effective_hash,
            normative_hash_changed,
            config,
            &mut edge_map,
            &mut sections,
        );
        collect_outgoing_edges(downstream, &mut edge_map, &mut sections);

        let mut affected_edges: Vec<AffectedEdge> = edge_map.into_values().collect();
        affected_edges.sort_by(|a, b| {
            a.depth
                .cmp(&b.depth)
                .then_with(|| a.src_id.cmp(&b.src_id))
                .then_with(|| a.relation.cmp(&b.relation))
                .then_with(|| a.dst_id.cmp(&b.dst_id))
        });

        let newly_suspect_links: Vec<AffectedEdge> = affected_edges
            .iter()
            .filter(|e| e.newly_suspect)
            .cloned()
            .collect();

        Ok(ImpactAnalysisResult {
            item: ImpactItemSummary {
                id: item.id,
                doc: item.doc,
                display_num: item.display_num,
                normative_hash: item.normative_hash,
                proposed_normative_hash,
                normative_hash_changed,
                reviewed_hash: item.reviewed_hash,
                is_unratified,
            },
            affected_edges,
            newly_suspect_links,
            affected_sections: sections.into_iter().collect(),
        })
    }
}

type EdgeKey = (String, String, String);

fn insert_edge(edge_map: &mut BTreeMap<EdgeKey, AffectedEdge>, entry: AffectedEdge) {
    let key = (
        entry.src_id.clone(),
        entry.relation.clone(),
        entry.dst_id.clone(),
    );
    edge_map
        .entry(key)
        .and_modify(|existing| {
            if entry.depth < existing.depth || (entry.suspect && !existing.suspect) {
                *existing = entry.clone();
            }
        })
        .or_insert(entry);
}

#[allow(clippy::too_many_arguments)]
fn collect_incoming_edges(
    upstream: Vec<doctree_store::TraceNode>,
    target_id: &str,
    current_hash: &str,
    effective_hash: &str,
    normative_hash_changed: bool,
    config: &doctree_core::WorkspaceConfig,
    edge_map: &mut BTreeMap<EdgeKey, AffectedEdge>,
    sections: &mut BTreeSet<String>,
) {
    // Incoming edges: `node.id` is `src_id`, `node.via_id` is `dst_id`.
    for node in upstream {
        let src_id = node.id;
        let dst_id = node.via_id;
        let propagates = config
            .links
            .relations
            .get(&node.relation)
            .is_none_or(|rule| rule.propagate_suspect);

        let (suspect, newly_suspect, reason) = if node.depth == 1
            && dst_id == target_id
            && let Some(ref recorded_hash) = node.target_hash
        {
            let currently_suspect = recorded_hash != current_hash;
            let proposed_suspect = propagates && recorded_hash != effective_hash;
            if proposed_suspect {
                let newly = normative_hash_changed && !currently_suspect;
                let msg = format!(
                    "target_hash {recorded_hash} != {} {effective_hash}",
                    if normative_hash_changed {
                        "proposed"
                    } else {
                        "current"
                    }
                );
                (true, newly, Some(msg))
            } else {
                (currently_suspect, false, None)
            }
        } else if node.is_suspect {
            (
                true,
                false,
                node.target_hash.as_deref().map(|recorded_hash| {
                    format!(
                        "target_hash {recorded_hash} != current {}",
                        node.normative_hash
                    )
                }),
            )
        } else {
            (false, false, None)
        };

        if let Some(sec) = node.display_num {
            sections.insert(sec);
        }

        insert_edge(
            edge_map,
            AffectedEdge {
                src_id,
                relation: node.relation,
                dst_id,
                depth: node.depth,
                direction: "incoming".to_owned(),
                suspect,
                newly_suspect,
                reason,
            },
        );
    }
}

fn collect_outgoing_edges(
    downstream: Vec<doctree_store::TraceNode>,
    edge_map: &mut BTreeMap<EdgeKey, AffectedEdge>,
    sections: &mut BTreeSet<String>,
) {
    // Outgoing edges: `node.via_id` is `src_id`, `node.id` is `dst_id`.
    for node in downstream {
        let src_id = node.via_id;
        let dst_id = node.id;
        let reason = if node.is_suspect {
            node.target_hash.as_deref().map(|recorded_hash| {
                format!(
                    "target_hash {recorded_hash} != current {}",
                    node.normative_hash
                )
            })
        } else {
            None
        };

        if let Some(sec) = node.display_num {
            sections.insert(sec);
        }

        insert_edge(
            edge_map,
            AffectedEdge {
                src_id,
                relation: node.relation,
                dst_id,
                depth: node.depth,
                direction: "outgoing".to_owned(),
                suspect: node.is_suspect,
                newly_suspect: false,
                reason,
            },
        );
    }
}
