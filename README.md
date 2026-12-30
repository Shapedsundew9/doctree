# doctree

Git-backed requirements and structured document compiler implementing `SPEC-REQ-ARCH-001` (Phases 1–3 prototype).

## Overview

`doctree` treats atomic specification items as individual, canonically formatted TOML files stored in Git, compiled deterministically into Markdown and standalone HTML, indexed into a disposable SQLite + FTS5 read model, and exposed to AI agents via a read/write-asymmetric Model Context Protocol (MCP) server (`doctree-mcp`).

> **New to `doctree`?** Open the standalone offline interactive walkthrough at [`docs/user-guide.html`](docs/user-guide.html) in any browser — it covers adopting `doctree` in your own repo, live normative hash simulation, AI agent worktree guardrails, and CI setup.

Key design guarantees:

- **Git-backed source of record:** One TOML file per atomic item with permanent Crockford Base32 IDs, strict JSON Schemas, pure outline hierarchy (`outline.toml`), and canonical SHA-256 normative hashing (`doctree-normative-v1`).
- **Deterministic compiler:** Embedded MiniJinja templates produce reproducible Markdown and self-contained offline HTML (`generated/*.md`, `generated/*.html`).
- **Disposable read model:** `.cache/doctree.db` (SQLite + FTS5 + recursive CTEs + Git provenance) can be deleted and rebuilt at any time via atomic `rename()` swap.
- **Asymmetric human/agent governance:** Agents propose edits in isolated Git worktrees (`doctree-agent/<session>`) with compare-and-swap (`base_sha`) and forbidden ratification fields; only humans run `doctree ratify` and `doctree approve-link`.

### Workspace Architecture

| Crate / Path | Binary | Purpose |
| --- | --- | --- |
| `crates/doctree-core` | — | AST, strict TOML parsing, Crockford Base32 IDs, `doctree-normative-v1` hasher, canonical formatter, JSON Schema validation, workspace validator, and migration framework |
| `crates/doctree-render` | — | Deterministic Markdown and standalone offline HTML compiler with section previews |
| `crates/doctree-git` | — | Read-only `gix` provenance/ref reads/semantic diffs plus CLI-backed Git worktree sessions, CAS, and ratification integrity checking |
| `crates/doctree-store` | — | Pluggable `StorageBackend` trait and query DTOs (zero SQLite dependency) |
| `crates/doctree-store-sqlite` | — | Disposable SQLite + FTS5 + recursive CTE read model with atomic rebuild swap and in-memory projection |
| `crates/doctree-ingest` | — | Deterministic pure-Rust HTML, Markdown, SVG, and Mermaid preprocessor for document ingestion |
| `crates/doctree-mcp` | `doctree-mcp` | Stdio JSON-RPC MCP server (14 read tools + 9 worktree-isolated write tools + 2 prompts + 5 guidance/overview resources) |
| `crates/doctree-cli` | `doctree` | CLI for authoring, validation, rendering, indexing, querying, human ratification, and CI checks |
| `examples/vision/` | — | Canonical self-contained fixture workspace (`PV-*` items, schemas, `outline.toml`, and rendered outputs) |

## Build & Install

Requires a stable Rust toolchain (see `rust-toolchain.toml`).

```bash
# Build all workspace crates and both binaries (target/debug/doctree, target/debug/doctree-mcp)
cargo build --workspace

# Optional: install binaries into Cargo's bin directory
cargo install --path crates/doctree-cli
cargo install --path crates/doctree-mcp
```

## Quickstart (`examples/vision/`)

Run the core authoring, validation, rendering, and query loop against the bundled fixture workspace:

```bash
# Canonical formatting check
cargo run -p doctree-cli -- --root examples/vision fmt --check

# Full schema, graph, normative hash, and verification coverage validation
cargo run -p doctree-cli -- --root examples/vision validate --strict --check-coverage

# Verify rendered Markdown and standalone HTML match disk without drift
cargo run -p doctree-cli -- --root examples/vision render --check

# Rebuild the disposable SQLite + FTS5 read model (.cache/doctree.db)
cargo run -p doctree-cli -- --root examples/vision index --rebuild

# Full-text search, coverage metrics, and suspect links
cargo run -p doctree-cli -- --root examples/vision search homeostasis
cargo run -p doctree-cli -- --root examples/vision coverage
cargo run -p doctree-cli -- --root examples/vision suspect

# Semantic diff between two Git refs
cargo run -p doctree-cli -- --root examples/vision diff HEAD~1..HEAD
```

Generated artifacts live at `examples/vision/generated/vision.md` and `examples/vision/generated/vision.html` (standalone offline HTML that can be opened directly in a browser).

## MCP Server Configuration (`doctree-mcp`)

`doctree-mcp` communicates over **stdio JSON-RPC** and writes structured logs strictly to `stderr`. Pass an absolute `--root` path (or set `DOCTREE_ROOT`) to prevent ambient working-directory misrouting.

Example MCP client configuration:

```json
{
  "mcpServers": {
    "doctree": {
      "command": "/abs/path/to/doctree/target/debug/doctree-mcp",
      "args": ["--root", "/abs/path/to/doctree/examples/vision"]
    },
    "doctree-readonly": {
      "command": "/abs/path/to/doctree/target/debug/doctree-mcp",
      "args": ["--root", "/abs/path/to/doctree/examples/vision", "--read-only"]
    }
  }
}
```

### Read-Only vs Read-Write Mode

- **Read-only mode** (`--read-only` CLI flag or `mcp.read_only = true` in `doctree.toml`): registers only the **14 read tools** (12 query/graph/render + 2 workspace-confined source extraction tools). Write tools are not registered and cannot be invoked.
- **Read-write mode** (default when `mcp.read_only = false` and `--read-only` is omitted): registers **23 tools** (14 read + 9 worktree-isolated write).
- **Prompts & Resources (both modes):** advertises **2 prompts** (`ingest_document`, `decompose_vision`) and **5 `doctree://` resources** (`doctree://workspace/overview`, `doctree://guidance/ingestion`, `doctree://guidance/profile/{vision,requirements,architecture}`), plus an always-on operating contract in `ServerInfo.instructions`.

| Surface | Count | Entries |
| --- | --- | --- |
| Read tools | 14 | `get_item`, `get_subtree`, `get_outline`, `search_items`, `trace_upstream`, `trace_downstream`, `impact_analysis`, `list_suspect_links`, `coverage_report`, `diff_refs`, `get_provenance`, `render_preview`, `prepare_source_document`, `read_source_section` |
| Write tools | 9 | `propose_new_item`, `propose_item_edit`, `propose_link`, `remove_link`, `propose_deprecate_or_split`, `propose_outline_reorder`, `validate_worktree`, `propose_document`, `propose_batch` |
| Prompts | 2 | `ingest_document`, `decompose_vision` |
| Resources | 5 | `doctree://workspace/overview`, `doctree://guidance/ingestion`, `doctree://guidance/profile/vision`, `doctree://guidance/profile/requirements`, `doctree://guidance/profile/architecture` |

All tool responses wrap payloads with `untrusted_data_notice` and enforce `mcp.max_response_bytes` (default `65536`). Write tools execute solely inside `.worktrees/agent-<session_id>/` on branch `doctree-agent/<session_id>`, enforce `base_sha` compare-and-swap, reject mutations to `review.reviewed_hash`, `review.ratified_by`, `review.ratified_at`, and link sign-off fields (`reviewed_by`, `reviewed_at`, `target_hash`), and validate schema, formatting, in-memory SQLite indexing, and rendering before committing.

## Document Ingestion

`doctree` provides a mechanical preprocessing engine (`doctree-ingest`), profile-aware scaffolding (`vision`, `requirements`, `architecture`, `custom`), MCP ingestion tools, and layered AI guidance to convert legacy HTML or Markdown documents into traceable TOML items.

### CLI Ingestion & Scaffolding Commands

```bash
# Inspect a source document's TOC, source_hash, and byte-reduction stats (no doctree.toml required)
cargo run -p doctree-cli -- ingest extract docs/git_backed_requirements_structured_document_architecture_specification.html --toc --json

# Extract a single section as clean Markdown
cargo run -p doctree-cli -- ingest extract docs/git_backed_requirements_structured_document_architecture_specification.html --section sec-01-executive-summary

# Scaffold a new document using a profile (vision | requirements | architecture | custom)
cargo run -p doctree-cli -- --root /path/to/repo doc new architecture --prefix ARCH --title "Architecture Spec" --profile architecture
```

### MCP Ingestion Workflow & Portable Skill

1. **Layered guidance:** Clients receive a concise operating contract in `ServerInfo.instructions`, can read live config via `doctree://workspace/overview` and profile guides via `doctree://guidance/profile/*`, or invoke the `ingest_document` / `decompose_vision` prompts.
2. **Portable Agent Skill:** Clients without MCP prompt support can load [`.agents/skills/doctree-ingest/SKILL.md`](.agents/skills/doctree-ingest/SKILL.md) alongside the canonical reference [`docs/instructions/ingestion.md`](docs/instructions/ingestion.md).
3. **Plan-first execution:** Agents call `prepare_source_document` first, confirm a decomposition plan with a human, pull chunks via `read_source_section`, optionally scaffold with `propose_document`, and commit sections atomically with `propose_batch` (`$temp_id` aliases, up to 100 items, `[[provenance]]`, `status = "draft" | "proposed"`).
4. **Active dogfooding workspace:** This repository's self-hosting workspace keeps `doctree.toml` and `.doctree/schemas/` at the repo root while storing the live ingested specification under `spec/architecture/` (64 `ARCH-*` items, 63 traceability links, 3 Mermaid diagrams) and deterministic compiled outputs under [`spec/generated/`](spec/generated/architecture.md) — keeping `docs/` separate and `examples/vision/` as a standalone fixture workspace.

## Human Governance Workflow

Human-only sign-off and maintenance commands exist solely in the `doctree` CLI and are never exposed via `doctree-mcp`:

```bash
# Ratify an item's current canonical normative hash
doctree --root /path/to/repo ratify PV-7K2M9P4X --signer @lead-architect

# Approve a traceability link edge against the target's current normative hash
doctree --root /path/to/repo approve-link PV-9R4T6W1N verifies PV-7K2M9P4X --signer @qa-lead

# Verify no agent branch, Doctree-Agent-Session trailer, or new mcp item tampered with ratification
doctree --root /path/to/repo check-ratification --base main

# Purge stale temp caches and prune finished/stale agent worktrees (--all removes active DB & all worktrees)
doctree --root /path/to/repo gc-cache --all

# Validate and migrate workspace item schemas (idempotent)
doctree --root /path/to/repo migrate --to 1.0 --dry-run
```

### CI & `CODEOWNERS`

- [`.github/workflows/doctree-ci.yml`](.github/workflows/doctree-ci.yml) runs Rust checks (`cargo fmt --check`, `cargo clippy`, `cargo test --workspace`) plus `doctree` governance gates (`fmt --check`, `validate --strict --check-coverage`, `check-ratification` on pull requests, and `render --check`).
- [`CODEOWNERS`](CODEOWNERS) protects `.doctree/`, `doctree.toml`, `/examples/vision/`, and `/.github/workflows/doctree-ci.yml`. Replace the `@repo-maintainers` placeholder with real GitHub handles/teams and enable branch protection requiring `doctree-ci` status checks and Code Owner review on `main`.

## Development & Testing

```bash
# Formatting check
cargo fmt --all -- --check

# Clippy with warnings denied across all targets and features
cargo clippy --workspace --all-targets --all-features -- -D warnings

# Full workspace test suite (core, render, git, store, sqlite, CLI, MCP read/write, and 10-step E2E lifecycle)
cargo test --workspace

# TOML schema validation (using exported JSON Schemas)
taplo check

# Verify devcontainer post-create script with isolated mocks
bash tests/post-create.sh
```

> **Note:** In containers built prior to the `/usr/local/cargo/registry` permission fix in `.devcontainer/Dockerfile`, pass `CARGO_HOME="$HOME/.cargo"` when running Cargo commands until the next container rebuild.

## Documentation & Planning

- [Interactive Operational User Guide](docs/user-guide.html) (offline standalone HTML walkthrough for repo adopters)
- [Document Ingestion Guide](docs/instructions/ingestion.md) and [Portable `doctree-ingest` Skill](.agents/skills/doctree-ingest/SKILL.md)
- [Implementation Plan Overview](docs/plan/README.md)
- [Milestone 1 Discovery](docs/plan/discovery-m1.md)
- [Milestone 2 Discovery](docs/plan/discovery-m2.md)
- [Milestone 3 Discovery](docs/plan/discovery-m3.md)
- [Milestone 4 Discovery](docs/plan/discovery-m4.md)
- [Phase 4 Backlog](docs/plan/phase-4-backlog.md)

## License

This project is licensed under the MIT License. See [LICENSE](LICENSE) for details.
