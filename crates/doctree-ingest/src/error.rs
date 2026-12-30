//! Error types for `doctree-ingest`.

use thiserror::Error;

/// Errors returned while reading or extracting a source document.
#[derive(Debug, Error)]
pub enum IngestError {
    /// Failed to read the source file from disk.
    #[error("failed to read source file '{path}': {source}")]
    Io {
        /// Display path of the source file.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Source document bytes are not valid UTF-8.
    #[error("source document '{path}' is not valid UTF-8: {source}")]
    InvalidUtf8 {
        /// Display path of the source file.
        path: String,
        /// Underlying UTF-8 decoding error.
        #[source]
        source: std::string::FromUtf8Error,
    },
}
