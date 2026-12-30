# Doctree Implementation Plan

This directory contains the milestone-by-milestone implementation plan for **`doctree`**, the Rust implementation of the [Git-Backed Requirements & Structured Document Architecture Specification](../git_backed_requirements_structured_document_architecture_specification.html) (`SPEC-REQ-ARCH-001`, v1.0.0-draft).

## 1. Scope & Delivery Strategy

This plan covers **Phases 1–3** of `SPEC-REQ-ARCH-001` to deliver the **first working local prototype**:

- **Git-backed TOML system of record** (one file per atomic item, Crockford Base32 IDs, strict schemas, pure hierarchy via `outline.toml`, canonical normative SHA-256 hashing).
- **Deterministic pure-Rust compiler** (`generated/*.md` and standalone offline HTML).
- **Disposable SQLite + FTS5 read model** (with Git provenance, recursive CTE graph traversal, suspect-link detection, atomic rebuild swap, and a pluggable `StorageBackend` trait for future Phase 4 PostgreSQL/`tks` scale-out).
- **Read/Write-asymmetric MCP server (`doctree-mcp`)** (read tools backed strictly by the transient DB; write tools isolated in Git worktrees with CAS and forbidden ratification fields).
- **Human ratification CLI gate & CI governance** (`doctree ratify`, `doctree approve-link`, `doctree check-ratification`, `CODEOWNERS`, GitHub Actions CI).

Phase 4 (multi-repo federation, PostgreSQL 19 / `pgvector`, Neo4j / `tks` projection) is intentionally out of scope for the initial prototype, but architectural seams (`doctree-store` `StorageBackend` trait, prefix sharding, `[[workspace.sources]]` config parsing hook) are preserved so Phase 4 attaches cleanly later.

## 2. Plan Documents

| Document | Purpose | Primary Audience |
| :--- | :--- | :--- |
| [README.md](./README.md) | Master index, naming conventions, gap-fill design decisions, and architecture overview | Human, Coordinator, All Agents |
| [coordinator-runbook.md](./coordinator-runbook.md) | Execution protocol, model routing (`Helium-Medium` / `Helium-High` / `Neon-High`), Git workflow, escalation rules, and kickoff prompt (Milestones 1–3) | Coordinator Agent (`Gemini Helium (Medium)`) |
| [milestone-1-foundation-core-compiler.md](./milestone-1-foundation-core-compiler.md) | **Milestone 1 (Complete):** Devcontainer/workspace infrastructure, `doctree-core`, `doctree-render`, `doctree-cli` (core), schemas, fixtures | Coordinator + Implementers |
| [milestone-2-read-model-mcp.md](./milestone-2-read-model-mcp.md) | **Milestone 2 (Complete):** `doctree-git` (read/provenance), `doctree-store`, `doctree-store-sqlite`, read-only `doctree-mcp` | Coordinator + Implementers |
| [milestone-3-write-mcp-governance-ci.md](./milestone-3-write-mcp-governance-ci.md) | **Milestone 3 (Complete):** Git worktree sessions, write `doctree-mcp`, human ratification CLI, CI governance, Prototype User-Testing Gate | Coordinator + Implementers + Human Tester |
| [coordinator-runbook-ingestion.md](./coordinator-runbook-ingestion.md) | Execution protocol & kickoff prompt for **Milestones 4–5** (Document Ingestion & Authoring Pipeline) | Coordinator Agent (`Gemini Helium (Medium)`) |
| [milestone-4-profiles-ingest-engine.md](./milestone-4-profiles-ingest-engine.md) | **Milestone 4:** Document profiles (`vision` / `requirements` / `architecture`), rich/Mermaid rendering, `doctree-ingest` mechanical HTML/Markdown/SVG/Mermaid extractor, CLI (`ingest extract`, `doc new`) | Coordinator + Implementers |
| [milestone-5-mcp-ingestion-dogfooding.md](./milestone-5-mcp-ingestion-dogfooding.md) | **Milestone 5:** Ingestion MCP tools (`prepare_source_document`, `read_source_section`, `propose_document`, `propose_batch` with `temp_id`s), layered AI guidance (MCP Prompts/Resources/Instructions + `SKILL.md`), live dogfooding ingestion of `SPEC-REQ-ARCH-001` into `spec/` | Coordinator + Implementers + Human Reviewer |
| [phase-4-backlog.md](./phase-4-backlog.md) | Post-prototype scale-out backlog (federation, PostgreSQL/`pgvector`, Neo4j/`tks`, Streamable HTTP MCP, `doctree reshard`) | Human + Future Planning |

## 3. Specification-to-Codebase Naming Map

`SPEC-REQ-ARCH-001` uses generic `spec` identifiers. Throughout this repository, all crates, binaries, config paths, and environment variables are branded as **`doctree`**:

| `SPEC-REQ-ARCH-001` Term | `doctree` Canonical Name |
| :--- | :--- |
| Crates `spec-core`, `spec-render`, `spec-git`, `spec-store-sqlite`, `spec-mcp`, `spec-cli` | `doctree-core`, `doctree-render`, `doctree-git`, `doctree-store`, `doctree-store-sqlite`, `doctree-mcp`, `doctree-cli` |
| CLI binary `spec` | `doctree` (from `crates/doctree-cli`) |
| MCP server binary `spec-mcp` | `doctree-mcp` (from `crates/doctree-mcp`) |
| Workspace config `spec.toml` | `doctree.toml` |
| Hidden schema/template dir `.spec/` | `.doctree/` (`schemas/`, `templates/`) |
| Transient SQLite database `.cache/spec.db` | `.cache/doctree.db` |
| Environment overrides `SPEC_CONFIG` / `SPEC_ROOT` | `DOCTREE_CONFIG` / `DOCTREE_ROOT` |
| Agent worktree branch prefix `spec-agent/` | `doctree-agent/` (under `.worktrees/agent-<session>/`) |
| CI workflow `.github/workflows/spec-ci.yml` | `.github/workflows/doctree-ci.yml` |

All internal TOML fields (`schema_version`, `id`, `doc`, `kind`, `status`, `review.normative_hash`, `[[links]]`, `[ext.*]`, etc.), `outline.toml`, `doc.toml`, SQL table/view names, and MCP tool names remain **exact matches** with `SPEC-REQ-ARCH-001`.

## 4. Architecture & Crate Topology

```mermaid
%%{init: {
  'theme': 'base',
  'themeVariables': {
    'darkMode': true,
    'background': '#161922',
    'mainBkg': '#1e2230',
    'nodeBorder': '#434c5e',
    'textColor': '#e2e8f0',
    'fontFamily': 'ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
    'fontSize': '14px',
    'lineColor': '#8892b0',
    'primaryColor': '#422026',
    'primaryTextColor': '#fde8ec',
    'primaryBorderColor': '#e06c75',
    'secondaryColor': '#1b3528',
    'secondaryTextColor': '#e6f7ee',
    'secondaryBorderColor': '#73c991',
    'tertiaryColor': '#1d2c44',
    'tertiaryTextColor': '#e4f0fc',
    'tertiaryBorderColor': '#61afef',
    'clusterBkg': '#13161f',
    'clusterBorder': '#373e51',
    'noteBkgColor': '#2e271a',
    'noteTextColor': '#fdf4db',
    'noteBorderColor': '#e5c07b',
    'edgeLabelBackground': '#1a1d27'
  }
}}%%
flowchart TD
    classDef primary fill:#422026,stroke:#e06c75,stroke-width:1.5px,color:#fde8ec;
    classDef secondary fill:#1b3528,stroke:#73c991,stroke-width:1.5px,color:#e6f7ee;
    classDef tertiary fill:#1d2c44,stroke:#61afef,stroke-width:1.5px,color:#e4f0fc;
    classDef note fill:#2e271a,stroke:#e5c07b,stroke-width:1.5px,color:#fdf4db;

    subgraph M1["Milestone 1: Core & Compiler"]
        CORE["doctree-core<br/>(AST, Hasher, IDs, Schemas, Validator)"]:::primary
        RENDER["doctree-render<br/>(Deterministic MD & HTML)"]:::secondary
        CLI["doctree-cli<br/>(doctree binary)"]:::secondary
    end

    subgraph M2["Milestone 2: Read Model & Read MCP"]
        GIT["doctree-git<br/>(Provenance, Ref Reads, Worktrees in M3)"]:::tertiary
        STORE["doctree-store<br/>(StorageBackend Trait & Query DTOs)"]:::primary
        SQLITE["doctree-store-sqlite<br/>(SQLite + FTS5 + Recursive CTEs)"]:::tertiary
        MCP["doctree-mcp<br/>(doctree-mcp binary)"]:::secondary
    end

    RENDER --> CORE
    GIT --> CORE
    STORE --> CORE
    SQLITE --> STORE
    SQLITE --> GIT
    CLI --> CORE
    CLI --> RENDER
    CLI --> GIT
    CLI --> SQLITE
    MCP --> CORE
    MCP --> RENDER
    MCP --> GIT
    MCP --> STORE
    MCP --> SQLITE
```

## 5. Prototype Design Decisions (Filling in the Gaps)

To eliminate ambiguity for implementer agents while honoring `SPEC-REQ-ARCH-001`, the following concrete decisions resolve the open questions in Spec §10 and underspecified implementation details:

1. **Canonical Normative Hash Preimage (`doctree-normative-v1`):**
   - Normalize every included string with Unicode **NFKC**, convert `\r\n` and `\r` to `\n`, trim trailing horizontal whitespace on each line, and strip leading/trailing blank lines.
   - Build a canonical `BTreeMap<String, serde_json::Value>` containing `kind`, `title`, `statement`, optional `normative_notes` (if present in core or future schema), plus any extension fields registered as normative under keys `"ext.<domain>.<field_path>"` (omitting missing optional fields).
   - Hash UTF-8 bytes of `"doctree-normative-v1\n"` concatenated with compact `serde_json::to_vec` of the sorted `BTreeMap` using SHA-256, formatted as `sha256:<64-lowercase-hex>`.
2. **Normative Extension Field Registration:**
   - Declared directly in `doctree.toml` per extension domain:

     ```toml
     [extensions.verification]
     schema = ".doctree/schemas/ext/verification.schema.json"
     normative_fields = ["protocol", "pass_signal"]
     ```

   - Defaults to `normative_fields = []` when omitted.
3. **Document Prefix & Initial Extension Schemas:**
   - Document prefixes are validated against `^[A-Z][A-Z0-9]{1,5}$` and configured per `[documents.<slug>]` in `doctree.toml`.
   - Ship built-in example schemas `hardware.schema.json` and `verification.schema.json` in `examples/vision/.doctree/schemas/ext/` (and scaffoldable via `doctree init`).
4. **Git Implementation Boundary (`doctree-git`):**
   - Use **`gix`** (pure Rust) for read-only repository discovery, HEAD resolution, tree/blob reads at arbitrary refs (`--ref`, `diff_refs`), and per-file commit provenance (`first_commit_sha`, `last_commit_sha`, `last_commit_at`, `last_committer`) parallelized with `rayon`.
   - Use the **`git` CLI** (`std::process::Command` with explicit `-C` / sanitized environment) for worktree creation/removal/pruning, staging, committing inside worktrees, and unified diff generation so worktree admin metadata and Git hooks behave identically to human Git operations.
5. **SQLite Packaging (`doctree-store-sqlite`):**
   - Depend on `rusqlite` with `features = ["bundled"]` so SQLite + FTS5 behavior is 100% deterministic across devcontainers and CI runners.
   - Install `sqlite3` CLI and `jq` in `.devcontainer/Dockerfile` for developer and integration test inspection.
6. **Pluggable Storage Boundary (`doctree-store`):**
   - Keep `StorageBackend` trait and query/response DTOs in a thin `doctree-store` crate with zero SQLite dependencies. `doctree-mcp` queries through `StorageBackend` so Phase 4 (`doctree-store-pg`) can be added without modifying `doctree-mcp`.
7. **Render Templates (`doctree-render`):**
   - Embed default `markdown.jinja` and standalone offline `html.jinja` templates inside `doctree-render` (`include_str!`), overridable by `.doctree/templates/` in the workspace or per-document `doc.toml`.
8. **MCP Transport & Write Session Semantics (`doctree-mcp`):**
   - Implement **stdio JSON-RPC** via `rmcp` as the prototype transport (standard for local MCP clients). Require explicit `--root <abs-path>` (or `DOCTREE_ROOT`) to prevent ambient `$PWD` misrouting.
   - Write tools (`propose_*`) execute inside `.worktrees/agent-<session>/` on branch `doctree-agent/<session>`. When `dry_run` is `false` (default), after passing full schema validation, canonical formatting, temp DB sync, and render checks, the server commits inside the worktree with trailer `Doctree-Agent-Session: <session>` and returns `{ session_id, branch, worktree_path, base_sha, new_sha, diff, validation_report }`. When `dry_run` is `true`, changes are validated and diffed without mutating the branch commit state.
   - Every response includes `untrusted_data_notice` and enforces `mcp.max_response_bytes` (default `65536`) with deterministic truncation/pagination metadata.
9. **CI Ratification Integrity Enforcement (`doctree check-ratification --base <ref>`):**
   - Inspects the diff from `<base>..HEAD` for all item TOML files.
   - Detects any creation or modification of `review.reviewed_hash`, `review.ratified_by`, `review.ratified_at`, or link approval fields (`reviewed_by`, `reviewed_at`, or `target_hash` advances on existing links).
   - Fails if the active branch starts with `mcp.branch_prefix` (`doctree-agent/`) OR if any commit modifying protected fields carries a `Doctree-Agent-Session:` trailer (or `authorship.source_system = "mcp"` on a newly added ratified item). Paired with `CODEOWNERS` in GitHub for branch-level human enforcement.
10. **Fixture & Dogfooding Corpus:**
    - Maintain a canonical, self-contained fixture workspace at `examples/vision/` modeled directly on the `SPEC-REQ-ARCH-001` examples (`PV-3F9A2K7M`, `PV-7K2M9P4X`, `PV-5M8P2R6C`, `PV-9R4T6W1N`, tombstone `PV-1B5C8D2Q`, `outline.toml`, `doctree.toml`, and `generated/vision.md` + `generated/vision.html`). Every milestone verifies end-to-end against this workspace plus temporary Git repos in integration tests.

## 6. Milestone Execution & Discovery Loop

Each milestone is structured in four phases:

1. **Infrastructure & Environment Setup (First):** Add required container tools, Cargo workspace crates, CI files, or fixtures. Never work around missing infrastructure—pause for container rebuild / user action if required.
2. **Work Packages (`Gemini Helium (High)`):** Execute scoped implementation packages in dependency order (parallelizing independent packages where safe).
3. **Milestone Exit Gate:** Run full workspace quality gates (`cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --workspace`, markdownlint) plus the milestone's end-to-end demonstration.
4. **Discovery Capture & Next-Milestone Reconciliation:** Record actual APIs, crate quirks, and schema refinements in `docs/plan/discovery-m<N>.md` and update the next milestone document before committing and advancing (escalating to `Gemini Neon (High)` if discoveries change cross-crate contracts or architecture).

To begin execution, hand a fresh `Gemini Helium (Medium)` agent the kickoff prompt in [coordinator-runbook.md](./coordinator-runbook.md).
