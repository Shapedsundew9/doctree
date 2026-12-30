//! Error types returned by [`crate::StorageBackend`] implementations.

use thiserror::Error;

/// Errors produced when querying or inspecting a `doctree` read-model backend.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Requested item ID was not found in the index.
    #[error("item not found: {id}")]
    NotFound {
        /// Permanent item identifier that was requested.
        id: String,
    },
    /// Requested document slug was not found in the index.
    #[error("document not found: {doc}")]
    DocumentNotFound {
        /// Document slug that was requested.
        doc: String,
    },
    /// Query parameters were invalid or unsupported by the backend.
    #[error("invalid query: {message}")]
    InvalidQuery {
        /// Human-readable description of the invalid query condition.
        message: String,
    },
    /// Filesystem or transport I/O error encountered by the backend.
    #[error("storage I/O error: {message}")]
    Io {
        /// Human-readable error message.
        message: String,
    },
    /// Backend-specific query, schema, or consistency failure.
    #[error("storage backend error: {message}")]
    Backend {
        /// Human-readable error message.
        message: String,
    },
    /// Failed to serialize or deserialize JSON payloads stored in the index.
    #[error("serialization error: {source}")]
    Serialization {
        /// Underlying JSON error.
        #[from]
        source: serde_json::Error,
    },
    /// Error propagated from `doctree-core`.
    #[error("core error: {source}")]
    Core {
        /// Underlying core error.
        #[from]
        source: doctree_core::DoctreeError,
    },
}
