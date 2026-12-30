//! Backend-agnostic query and response DTOs for [`crate::StorageBackend`].
//!
//! All associative maps use [`BTreeMap`] to guarantee deterministic JSON key
//! ordering across storage backends and MCP tool responses.

use std::collections::BTreeMap;

use doctree_core::{ExtMap, ItemKind, ItemStatus, Lifecycle, Provenance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Metadata describing the currently indexed read-model snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexMeta {
    /// Schema version of the read-model DDL/projection.
    pub schema_version: String,
    /// Git commit SHA at which the workspace was indexed, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_head_sha: Option<String>,
    /// Digest representing indexed file contents (including dirty edits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_digest: Option<String>,
    /// Digest of the effective `doctree.toml` configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_digest: Option<String>,
}

/// Directed traceability link record attached to an [`ItemRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemLinkRecord {
    /// Source item ID owning this link.
    pub src_id: String,
    /// Relation name (e.g., `"verified_by"`, `"justified_by"`).
    pub relation: String,
    /// Target item ID.
    pub dst_id: String,
    /// Target item normative hash captured when the link was reviewed, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<String>,
    /// Human reviewer who approved the link, if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_by: Option<String>,
    /// ISO-8601 / RFC 3339 date or timestamp when the link was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// Optional explanatory note attached to the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Full indexed representation of an atomic specification item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemRecord {
    /// Permanent Crockford Base32 identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Semantic item classification.
    pub kind: ItemKind,
    /// Lifecycle status.
    pub status: ItemStatus,
    /// Concise item title.
    pub title: String,
    /// Atomic normative claim text.
    pub statement: String,
    /// Optional additional normative notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normative_notes: Option<String>,
    /// Optional non-normative rationale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Workspace-relative POSIX path to the item TOML file.
    pub path: String,
    /// Computed hierarchical display number (e.g., `"1.2.3"`), if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
    /// Owning outline node identifier, if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// Canonical normative hash (`sha256:<64-hex>`).
    pub normative_hash: String,
    /// Last human-ratified normative hash, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_hash: Option<String>,
    /// Identity of the human who ratified `reviewed_hash`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratified_by: Option<String>,
    /// ISO-8601 / RFC 3339 date or timestamp of ratification, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratified_at: Option<String>,
    /// Immutable creator identity.
    pub origin_author: String,
    /// Additional contributor identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributors: Vec<String>,
    /// Originating system (e.g., `"human"`, `"mcp"`), if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    /// Sorted non-normative tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Outgoing typed traceability links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ItemLinkRecord>,
    /// Optional lifecycle lineage and tombstone metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<Lifecycle>,
    /// Domain extension payloads under `[ext.<domain>]` (empty when `include_ext = false`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ext: ExtMap,
    /// Most recent Git commit SHA touching this item file, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_sha: Option<String>,
}

/// Ordered node row in a document's projected hierarchy (`outline_nodes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutlineNodeRecord {
    /// Stable outline node identifier (or synthetic placement node ID for item rows).
    pub node_id: String,
    /// Owning document slug.
    pub doc: String,
    /// Parent node identifier, or `None` for top-level nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Sibling display order within `parent_id`.
    pub sort_order: u32,
    /// Computed hierarchical display number (e.g., `"1.2"`), if numbered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
    /// Heading or item title.
    pub title: String,
    /// Node type (e.g., `"section"`, `"subsection"`, `"item"`).
    pub node_type: String,
    /// Referenced permanent item ID when this row represents an item placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
}

/// Paginated items contained under a specific outline subtree node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtreePage {
    /// Root outline node identifier requested.
    pub node_id: String,
    /// Items returned for the requested page in outline order.
    pub items: Vec<ItemRecord>,
    /// Total matching items in the subtree across all pages.
    pub total: usize,
    /// Page size limit applied.
    pub limit: usize,
    /// Starting offset applied.
    pub offset: usize,
    /// Offset for the next page, or `None` if exhausted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

/// Full-text search and metadata filter parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchQuery {
    /// Search query string (FTS5-compatible query escaped by the backend).
    pub query: String,
    /// Optional document slug filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// Optional item kind filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ItemKind>,
    /// Optional lifecycle status filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ItemStatus>,
    /// Optional tag filters (items must match all listed tags).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Maximum number of hits to return.
    pub limit: usize,
    /// Starting offset for pagination.
    pub offset: usize,
}

/// Single ranked match returned by [`crate::StorageBackend::search_items`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SearchHit {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Semantic item classification.
    pub kind: ItemKind,
    /// Lifecycle status.
    pub status: ItemStatus,
    /// Item title.
    pub title: String,
    /// Optional highlighted or truncated text snippet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Computed hierarchical display number, if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
    /// Canonical normative hash (`sha256:<64-hex>`).
    pub normative_hash: String,
    /// Sorted non-normative tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Backend relevance score (lower is better for SQLite FTS5 `bm25()`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<f64>,
}

/// Paginated search results returned by [`crate::StorageBackend::search_items`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SearchPage {
    /// Ranked matching items for the requested page.
    pub hits: Vec<SearchHit>,
    /// Total matching items across all pages.
    pub total: usize,
    /// Page size limit applied.
    pub limit: usize,
    /// Starting offset applied.
    pub offset: usize,
    /// Offset for the next page, or `None` if exhausted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

/// Node reached during an upstream or downstream traceability traversal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TraceNode {
    /// Reached permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Semantic item classification.
    pub kind: ItemKind,
    /// Lifecycle status.
    pub status: ItemStatus,
    /// Item title.
    pub title: String,
    /// Computed hierarchical display number, if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
    /// Hop distance from the traversal origin (`1` = direct neighbor).
    pub depth: u32,
    /// Relation name of the edge traversed to reach this node.
    pub relation: String,
    /// Previous item ID along the traversal path.
    pub via_id: String,
    /// Whether the traversed edge is currently suspect (`target_hash != current`).
    pub is_suspect: bool,
    /// Current normative hash of `id`.
    pub normative_hash: String,
    /// Recorded `target_hash` on the traversed edge, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<String>,
}

/// Row projected from `v_suspect_links` indicating target normative drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SuspectLinkRecord {
    /// Source item ID owning the link.
    pub src_id: String,
    /// Relation name.
    pub relation: String,
    /// Target item ID.
    pub dst_id: String,
    /// Recorded `target_hash` stored on the link.
    pub target_hash: String,
    /// Target item's current normative hash.
    pub current_target_hash: String,
    /// Source item's document slug, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_doc: Option<String>,
    /// Target item's document slug, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst_doc: Option<String>,
    /// Source item's title, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_title: Option<String>,
    /// Target item's title, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst_title: Option<String>,
}

/// Row projected from `v_unratified_items` indicating unratified active content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnratifiedItemRecord {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Semantic item classification.
    pub kind: ItemKind,
    /// Lifecycle status.
    pub status: ItemStatus,
    /// Item title.
    pub title: String,
    /// Current canonical normative hash.
    pub normative_hash: String,
    /// Last human-ratified hash, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_hash: Option<String>,
    /// Computed hierarchical display number, if placed in an outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_num: Option<String>,
}

/// Aggregated verification, outline, and ratification coverage metrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoverageReport {
    /// Optional document slug scope (`None` for the entire workspace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// Total indexed items in scope.
    pub total_items: usize,
    /// Item counts grouped by canonical kind string.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_kind: BTreeMap<String, usize>,
    /// Item counts grouped by canonical status string.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_status: BTreeMap<String, usize>,
    /// Active item IDs missing required `verified_by` links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_verification: Vec<String>,
    /// Non-tombstone item IDs not placed in any outline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphan_items: Vec<String>,
    /// Count of suspect links in scope.
    pub suspect_link_count: usize,
    /// Count of unratified active items in scope.
    pub unratified_count: usize,
}

/// Authorship, external source, and Git commit provenance for a single item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemProvenance {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Workspace-relative POSIX file path.
    pub path: String,
    /// Immutable creator identity.
    pub origin_author: String,
    /// Additional contributor identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributors: Vec<String>,
    /// Originating system (e.g., `"human"`, `"mcp"`), if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    /// External source provenance entries from `[[provenance]]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_sources: Vec<Provenance>,
    /// First Git commit SHA introducing this item path, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_commit_sha: Option<String>,
    /// Most recent Git commit SHA modifying this item path, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_sha: Option<String>,
    /// Timestamp of `last_commit_sha` (ISO-8601 / RFC 3339), if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_at: Option<String>,
    /// Committer identity of `last_commit_sha`, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_committer: Option<String>,
}
