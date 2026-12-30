//! Model Context Protocol (MCP) server library for `doctree`.
//!
//! Exposes the read/write-asymmetric `doctree` MCP surface:
//! 14 read-only tools (12 backed by [`doctree_store::StorageBackend`], `doctree-git`,
//! and `doctree-render`, plus 2 workspace-confined source extraction tools backed by
//! `doctree-ingest`), 9 worktree-isolated write tools registered only when
//! read-write mode is active, 2 prompts, and 5 `doctree://` guidance/overview
//! resources, with prompt-injection framing and deterministic `max_response_bytes`
//! enforcement.

pub mod envelope;
pub mod prompts;
pub mod resources;
pub mod server;
pub mod tools;

pub use envelope::{DEFAULT_MAX_RESPONSE_BYTES, UNTRUSTED_DATA_NOTICE, wrap_envelope};
pub use server::{DoctreeMcpServer, McpServerError};

#[cfg(test)]
mod tests;
