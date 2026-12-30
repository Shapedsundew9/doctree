//! Structured error types for `doctree-core`.

use std::path::PathBuf;

use thiserror::Error;

use crate::model::ItemStatus;

/// Errors produced by `doctree-core` configuration, parsing, ID, and lifecycle operations.
#[derive(Debug, Error)]
pub enum DoctreeError {
    /// Failed to read or access a filesystem path.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// Path involved in the failing operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Failed to deserialize TOML strictly.
    #[error("TOML parse error in {path}: {source}")]
    TomlParse {
        /// Path to the TOML file (or a synthetic label for in-memory input).
        path: PathBuf,
        /// Underlying TOML deserialization error.
        #[source]
        source: toml::de::Error,
    },

    /// No `doctree.toml` was found walking upward from the starting directory.
    #[error("could not find doctree.toml in {start_dir} or any parent directory")]
    ConfigNotFound {
        /// Directory where upward discovery began.
        start_dir: PathBuf,
    },

    /// An explicit `--config`, `--root`, or environment override did not point to an existing config file.
    #[error("config file not found: {path}")]
    ConfigPathNotFound {
        /// Resolved config path that did not exist.
        path: PathBuf,
    },

    /// Invalid environment variable value (e.g., non-UTF-8 or empty).
    #[error("invalid environment variable {var}: {message}")]
    EnvVar {
        /// Name of the environment variable.
        var: String,
        /// Reason the value was rejected.
        message: String,
    },

    /// Document prefix failed `^[A-Z][A-Z0-9]{1,5}$`.
    #[error(
        "invalid document prefix '{prefix}': expected 2-6 uppercase ASCII characters starting with A-Z"
    )]
    InvalidPrefix {
        /// Rejected prefix string.
        prefix: String,
    },

    /// Item ID failed format or Crockford Base32 validation.
    #[error("invalid item ID '{id}': expected <PREFIX>-<CROCKFORD_BASE32[{expected_length}]>")]
    InvalidId {
        /// Rejected item ID.
        id: String,
        /// Expected suffix length.
        expected_length: usize,
    },

    /// Configured ID suffix length is outside the supported range.
    #[error("invalid ID length {length}: expected a value in 6..=12")]
    InvalidIdLength {
        /// Rejected suffix length.
        length: usize,
    },

    /// Configured ID strategy is not supported by the requested operation.
    #[error("unsupported ID strategy '{strategy}'")]
    InvalidIdStrategy {
        /// Name of the strategy.
        strategy: String,
    },

    /// Configured shard depth is not one of `0`, `2`, or `3`.
    #[error("invalid shard_depth {depth}: expected 0, 2, or 3")]
    InvalidShardDepth {
        /// Rejected shard depth.
        depth: usize,
    },

    /// Failed to mint a collision-free ID within the retry budget.
    #[error(
        "failed to mint unique ID for prefix '{prefix}' (length {length}) after {attempts} attempts"
    )]
    IdMintExhausted {
        /// Document prefix.
        prefix: String,
        /// Suffix length.
        length: usize,
        /// Number of generation attempts performed.
        attempts: usize,
    },

    /// Referenced document slug does not exist in `doctree.toml`.
    #[error("document '{slug}' is not configured in doctree.toml")]
    DocumentNotFound {
        /// Missing document slug.
        slug: String,
    },

    /// Configuration failed semantic validation after deserialization.
    #[error("invalid configuration: {message}")]
    InvalidConfig {
        /// Description of the configuration error.
        message: String,
    },

    /// Attempted an illegal item lifecycle status transition.
    #[error("invalid lifecycle transition from '{from}' to '{to}'")]
    InvalidTransition {
        /// Current item status.
        from: ItemStatus,
        /// Requested target status.
        to: ItemStatus,
    },

    /// Failed to parse a JSON Schema document from disk.
    #[error("JSON Schema parse error in {path}: {source}")]
    SchemaJson {
        /// Path to the schema file.
        path: PathBuf,
        /// Underlying JSON parse error.
        #[source]
        source: serde_json::Error,
    },

    /// Failed to compile a JSON Schema validator for an extension domain.
    #[error("failed to compile JSON Schema for extension '{domain}' ({path}): {message}")]
    SchemaCompile {
        /// Extension namespace name.
        domain: String,
        /// Path to the schema file (or synthetic label).
        path: PathBuf,
        /// Compilation error details.
        message: String,
    },

    /// Failed to serialize a generated core JSON Schema.
    #[error("failed to serialize JSON Schema '{schema}': {source}")]
    SchemaSerialize {
        /// Schema filename or logical name.
        schema: String,
        /// Underlying JSON serialization error.
        #[source]
        source: serde_json::Error,
    },
}
