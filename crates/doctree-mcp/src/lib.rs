//! Model Context Protocol (MCP) server library for `doctree`.
//!
//! Exposes the read-only `doctree` query surface (12 tools from `SPEC-REQ-ARCH-001` §8)
//! backed strictly by [`doctree_store::StorageBackend`], `doctree-git`, and `doctree-render`,
//! with prompt-injection framing and deterministic `max_response_bytes` enforcement.

pub mod envelope;
pub mod server;
pub mod tools;

pub use envelope::{DEFAULT_MAX_RESPONSE_BYTES, UNTRUSTED_DATA_NOTICE, wrap_envelope};
pub use server::{DoctreeMcpServer, McpServerError};

#[cfg(test)]
mod tests;
