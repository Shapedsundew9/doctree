//! Model Context Protocol (MCP) server library for `doctree`.
//!
//! Exposes the read/write-asymmetric `doctree` tool surface from `SPEC-REQ-ARCH-001` §8:
//! 12 read-only tools backed strictly by [`doctree_store::StorageBackend`], `doctree-git`,
//! and `doctree-render`, plus 7 worktree-isolated write tools registered only when
//! read-write mode is active, with prompt-injection framing and deterministic
//! `max_response_bytes` enforcement.

pub mod envelope;
pub mod server;
pub mod tools;

pub use envelope::{DEFAULT_MAX_RESPONSE_BYTES, UNTRUSTED_DATA_NOTICE, wrap_envelope};
pub use server::{DoctreeMcpServer, McpServerError};

#[cfg(test)]
mod tests;
