//! Backend-agnostic storage trait and query/response DTOs for `doctree` read models.
//!
//! This crate intentionally carries zero database driver dependencies so callers
//! such as `doctree-mcp` can target SQLite today (`doctree-store-sqlite`) and
//! alternative backends later without changing query or tool layers.

pub mod dto;
pub mod error;
pub mod traits;

pub use dto::{
    CoverageReport, IndexMeta, ItemLinkRecord, ItemProvenance, ItemRecord, OutlineNodeRecord,
    SearchHit, SearchPage, SearchQuery, SubtreePage, SuspectLinkRecord, TraceNode,
    UnratifiedItemRecord,
};
pub use error::StoreError;
pub use traits::StorageBackend;
