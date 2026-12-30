//! Pluggable read-model storage trait for `doctree`.

use crate::dto::{
    CoverageReport, IndexMeta, ItemProvenance, ItemRecord, OutlineNodeRecord, SearchPage,
    SearchQuery, SubtreePage, SuspectLinkRecord, TraceNode, UnratifiedItemRecord,
};
use crate::error::StoreError;

/// Backend-agnostic read-model query interface.
///
/// Implementations must be safe to share across threads (`Send + Sync`) so
/// async servers such as `doctree-mcp` can hold `Arc<dyn StorageBackend>`.
pub trait StorageBackend: Send + Sync {
    /// Returns metadata describing the currently indexed snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the backend cannot read snapshot metadata.
    fn meta_info(&self) -> Result<IndexMeta, StoreError>;

    /// Fetches a single item by permanent ID, optionally including `[ext.*]` payloads.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored JSON is invalid.
    fn get_item(&self, id: &str, include_ext: bool) -> Result<Option<ItemRecord>, StoreError>;

    /// Returns all ordered outline nodes for the given document slug.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn get_outline(&self, doc: &str) -> Result<Vec<OutlineNodeRecord>, StoreError>;

    /// Returns a paginated slice of items contained under `node_id`.
    ///
    /// When `depth` is `Some(d)`, descendants more than `d` structural levels
    /// below `node_id` are excluded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn get_subtree(
        &self,
        node_id: &str,
        depth: Option<u32>,
        limit: usize,
        offset: usize,
    ) -> Result<SubtreePage, StoreError>;

    /// Executes a ranked full-text search with optional document/kind/status/tag filters.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query is invalid or backend execution fails.
    fn search_items(&self, query: &SearchQuery) -> Result<SearchPage, StoreError>;

    /// Walks incoming traceability edges (`dst_id -> src_id`) up to `max_depth` hops,
    /// safely terminating on cycles.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the traversal query fails.
    fn trace_upstream(
        &self,
        id: &str,
        relation: Option<&str>,
        max_depth: u32,
    ) -> Result<Vec<TraceNode>, StoreError>;

    /// Walks outgoing traceability edges (`src_id -> dst_id`) up to `max_depth` hops,
    /// safely terminating on cycles.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the traversal query fails.
    fn trace_downstream(
        &self,
        id: &str,
        relation: Option<&str>,
        max_depth: u32,
    ) -> Result<Vec<TraceNode>, StoreError>;

    /// Lists suspect links from `v_suspect_links`, optionally scoped to a document.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn list_suspect_links(
        &self,
        doc: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<SuspectLinkRecord>, StoreError>;

    /// Lists unratified active items from `v_unratified_items`, optionally scoped to a document.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn list_unratified_items(
        &self,
        doc: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<UnratifiedItemRecord>, StoreError>;

    /// Computes verification, orphan, suspect-link, and ratification coverage metrics.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn coverage_report(&self, doc: Option<&str>) -> Result<CoverageReport, StoreError>;

    /// Returns authorship, external source, and Git commit provenance for `id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    fn get_provenance(&self, id: &str) -> Result<Option<ItemProvenance>, StoreError>;
}
