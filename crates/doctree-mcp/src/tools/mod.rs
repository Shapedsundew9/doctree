//! MCP tool definitions for `doctree-mcp`.
//!
//! Provides [`read`] (all 12 read-only tools from `SPEC-REQ-ARCH-001` §8),
//! [`guard`] (`ForbiddenFieldGuard`), and [`write`] (all 7 worktree-isolated
//! write proposal tools, registered only when read-write mode is active).

pub mod guard;
pub mod read;
pub mod write;
