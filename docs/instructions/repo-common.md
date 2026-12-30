# Project Guidelines

Read `.shared/ai/core/service-instructions.md`.
Read `.shared/ai/core/common-instructions.md`.

## Repository Layout

- This is a multi-crate Rust Cargo workspace named `doctree`, configured by the repository-root `Cargo.toml`.
- Workspace crates live under `crates/`:
  - `crates/doctree-core` — core AST, strict TOML parsing, Crockford Base32 IDs, normative hashing, canonical formatting, schema validation, workspace validation, and migrations.
  - `crates/doctree-render` — deterministic Markdown and standalone HTML rendering from validated workspaces.
  - `crates/doctree-git` — read-only `gix` provenance/ref reader, semantic ref diffs, `git` CLI worktree session manager, CAS, and ratification integrity checker.
  - `crates/doctree-store` — backend-agnostic `StorageBackend` trait and DTOs (zero SQLite dependency).
  - `crates/doctree-store-sqlite` — transient SQLite + FTS5 read model with cycle-safe recursive CTEs and atomic rebuild swaps.
  - `crates/doctree-mcp` — stdio MCP server (`doctree-mcp`) exposing 12 read tools and 7 worktree-isolated write tools.
  - `crates/doctree-ingest` — deterministic pure-Rust mechanical HTML, Markdown, and diagram preprocessor for document ingestion.
  - `crates/doctree-cli` — the `doctree` CLI binary entry point and integration tests under `crates/doctree-cli/tests/`.
- Put one-off developer utilities or scripts in `scripts/`.
- Keep build artifacts such as `target/` and transient local state (`.cache/`, `.worktrees/`) out of commits.
- `.github/copilot-instructions.md`, `CLAUDE.md`, and `GEMINI.md` are standalone files (not symlinks) that redirect to `docs/instructions/repo-common.md` so each harness can add its own instructions.

## Rust Development

- Use the official Cargo toolchain (stable Rust) managed via `rustup`.
- Build and verify the project from the repository root with `cargo check --workspace` and `cargo build --workspace`.
- Declare shared dependency versions in `[workspace.dependencies]` in the root `Cargo.toml` and reference them via `*.workspace = true` in member crates; do not add ad hoc dependency files.
- Keep the supported Rust edition (`2024`), version (`rust-version = "1.101"`), and package metadata in `Cargo.toml` accurate.
- Follow existing code style and public APIs (`cargo fmt`, `cargo clippy`). Avoid unrelated refactors.
- Never hard-code, print, or commit credentials, API keys, tokens, or other secrets.

## Validation

- Run Rust tests with `cargo test --workspace`.
- Run linter checks with `cargo clippy --workspace --all-targets --all-features -- -D warnings`.
- Check formatting with `cargo fmt --all -- --check`.
- When changing packaging metadata or preparing for release, package the affected crate with `cargo package -p <crate>`.
- Inspect the generated package archive in `target/package/` when packaging changes affect included files or binaries.
- Run focused checks for the files and behavior changed before running broader validation.
- Keep intentional Markdown exceptions narrow and document them with targeted configuration or inline suppression.

## Dependencies

- Prefer well-established, maintained crates when a dependency is genuinely needed.
- Add every new shared dependency to `[workspace.dependencies]` in the root `Cargo.toml` and verify with `cargo check --workspace`.
- Avoid introducing a dependency for functionality that is small and clear to implement with the standard library.
