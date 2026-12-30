//! Disposable SQLite + FTS5 implementation of [`doctree_store::StorageBackend`].
//!
//! Provides:
//! - Atomic full rebuilds into a temp file + `rename()` swap ([`rebuild_db`]).
//! - Incremental sync with automatic rebuild fallback on schema/config change ([`sync_db`]).
//! - Convenience open-or-sync entry point ([`open_or_sync`]).
//! - Ephemeral in-memory projections for point-in-time Git refs ([`build_in_memory_at_ref`])
//!   and already-loaded workspaces ([`build_in_memory_from_workspace`]).
//! - [`SqliteBackend`] implementing all 11 [`doctree_store::StorageBackend`] methods.

pub mod backend;
pub mod builder;

pub use backend::SqliteBackend;
pub use builder::{
    SCHEMA_SQL, SCHEMA_VERSION, SyncMode, SyncSummary, build_in_memory_at_ref,
    build_in_memory_from_workspace, open_or_sync, rebuild_db, sync_db,
};
