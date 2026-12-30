//! MCP tool definitions for `doctree-mcp`.
//!
//! Provides [`read`] (12 query/graph/render read-only tools from `SPEC-REQ-ARCH-001` §8),
//! [`ingest`] (2 workspace-confined read-only source extraction tools),
//! [`guard`] (`ForbiddenFieldGuard`), and [`write`] (9 worktree-isolated
//! write proposal tools, registered only when read-write mode is active).

pub mod guard;
pub mod ingest;
pub mod read;
pub mod write;
