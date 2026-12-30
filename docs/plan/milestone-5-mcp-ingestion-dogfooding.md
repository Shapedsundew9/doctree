# Milestone 5 Plan: Ingestion MCP Surface, Layered AI Guidance & Live Dogfooding Proof

**Builds on:** Milestone 4 (`docs/plan/milestone-4-profiles-ingest-engine.md` & `docs/plan/discovery-m4.md`)  
**Target Outcome:** Full AI-assisted document ingestion over `doctree-mcp` — workspace-confined read-only source extraction tools (`prepare_source_document`, `read_source_section`), upgraded atomic write tools (`propose_document`, `propose_batch` with `temp_id` cross-linking, `provenance`/`normative_notes`/`draft` on `propose_new_item`), layered AI guidance (`ServerInfo.instructions`, dynamic workspace-aware MCP Prompts & Resources, plus portable `SKILL.md` and `docs/instructions/ingestion.md`), CI integration, and a live dogfooding proof ingesting `docs/git_backed_requirements_structured_document_architecture_specification.html` into the repository's own `spec/` Doctree workspace via `doctree-mcp`.

> **Precondition:** Read `docs/plan/discovery-m4.md` before starting any work package. Verify that M4's exact `doctree-ingest`, `DocumentProfile`, and `doctree_core::scaffold` signatures are reconciled here.

---

## 1. Infrastructure & Environment Setup (Must Execute First)

> **No-Workaround Rule:** Wire `doctree-ingest` into `crates/doctree-mcp/Cargo.toml` and verify `rmcp 3.17` prompt/resource traits compile cleanly before implementing `WP-5.1`–`WP-5.3`.

### 1.1 MCP Crate Wiring & Dogfooding Layout Decision

1. Add `doctree-ingest = { path = "../doctree-ingest" }` to `crates/doctree-mcp/Cargo.toml`.
2. **Self-Hosting Dogfooding Workspace Layout (Fixed Architectural Decision):**
   - Place the repository's own `doctree.toml` and `.doctree/schemas/` at the **repository root** (`/workspaces/doctree/doctree.toml`), while keeping all ingested document sources and compiled outputs cleanly isolated under **`spec/`**:
     - `[documents.architecture]`: `path = "spec/architecture"`, `prefix = "ARCH"`, `profile = "architecture"`
     - `[render]`: `output_dir = "spec/generated"`, `targets = ["markdown", "html"]`
     - `[database]`: `sqlite_path = ".cache/doctree.db"` (already ignored by `.gitignore`)
     - `[mcp]`: `worktree_root = ".worktrees"`, `branch_prefix = "doctree-agent/"` (already ignored by `.gitignore`)
   - **Why repo root `doctree.toml` + `spec/` subdirectory:**
     - `docs/git_backed_requirements_structured_document_architecture_specification.html` resides naturally inside the workspace root, so `prepare_source_document` keeps strict workspace-root path confinement with zero `..` escapes or security weakenings.
     - `doctree` commands run directly from the repo root with zero `--root` flags while keeping `docs/` (plans, instructions, legacy HTML specs) completely separate from structured TOML items in `spec/architecture/` and compiled outputs in `spec/generated/`.
     - `examples/vision/` remains a standalone independent fixture workspace with its own `examples/vision/doctree.toml`.
3. Verify `rmcp` `ServerHandler` methods (`list_prompts`, `get_prompt`, `list_resources`, `read_resource`) and `ServerCapabilities::builder().enable_tools().enable_prompts().enable_resources().build()` compile cleanly with the locked `rmcp 3.17.1` features in `Cargo.toml`.

---

## 2. Work Package Dependency Flow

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

    WP51["WP-5.1: Ingestion Write MCP Suite<br/>(provenance, propose_document, propose_batch)"]:::primary
    WP52["WP-5.2: Read-Only Source Extraction<br/>MCP Tools (prepare & read_source_section)"]:::primary
    WP53["WP-5.3: Layered AI Guidance<br/>(MCP Prompts, Resources, Instructions & Skill)"]:::secondary
    WP54["WP-5.4: Ingestion E2E Tests,<br/>Live Dogfooding Proof & CI Update"]:::tertiary
    GATE["M5 Exit Gate &<br/>Human Review / Ratification Handoff"]:::note

    WP51 --> WP53
    WP52 --> WP53
    WP53 --> WP54
    WP54 --> GATE
```

> **Parallelism Note:** `WP-5.1` (`tools/write.rs`, `tools/guard.rs`) and `WP-5.2` (`tools/ingest.rs`, `Cargo.toml` wiring) can either run sequentially (recommended if both register routers in `server.rs`) or run with `WP-5.2` first to wire `doctree-ingest` into `crates/doctree-mcp/Cargo.toml` followed by `WP-5.1`. Sequential execution `WP-5.2 -> WP-5.1 -> WP-5.3 -> WP-5.4` avoids any `server.rs` merge conflict cleanly.

---

## 3. Work Package Specifications

### WP-5.2: Read-Only Source Extraction MCP Tools (`prepare_source_document`, `read_source_section`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Wire `doctree-ingest` into `doctree-mcp` and expose two workspace-confined, read-only MCP tools (`prepare_source_document` and `read_source_section`) so any MCP client (even in `--read-only` mode) can mechanically strip HTML/Markdown boilerplate and paginate through clean section chunks within `mcp.max_response_bytes`.
- **References:** `crates/doctree-ingest` (from `discovery-m4.md`); `crates/doctree-mcp/src/server.rs`, `crates/doctree-mcp/src/envelope.rs`.
- **Inputs & Preconditions:** Milestone 4 complete (`discovery-m4.md` reviewed).
- **Target Artifacts:**
  - `crates/doctree-mcp/Cargo.toml` (add `doctree-ingest = { path = "../doctree-ingest" }`)
  - `crates/doctree-mcp/src/tools/ingest.rs` (`prepare_source_document`, `read_source_section`, workspace path confinement helper)
  - `crates/doctree-mcp/src/tools/mod.rs` & `crates/doctree-mcp/src/server.rs` (compose `ingest_tool_router` into `build_tool_router` for **both** read-only and read-write modes)
  - Unit & integration tests in `crates/doctree-mcp/tests/wp52_ingest_tools.rs`
- **Implementation Tasks:**
  1. **Strict Path Confinement (`resolve_workspace_source_path`):**
     - Accept a workspace-relative POSIX path (reject empty strings, null bytes, leading `/`, Windows drive prefixes, `..` components).
     - Canonicalize `self.root()` and the target file path and assert `canonical_target.starts_with(&canonical_root)` (blocking symlink escapes outside the workspace!).
     - Reject files inside internal/sensitive directories (`.git/`, `.cache/`, `.worktrees/`).
     - Enforce a sane raw input ceiling (e.g., 16 MiB) so pathological files cannot OOM the server.
  2. **Tool 1 — `prepare_source_document` (`path`, `format?`):**
     - Always registered (read-only surface, `read_only_hint = true`, `idempotent_hint = true`).
     - Calls `doctree_ingest::extract_file(path: &Path, format: SourceFormat)` (with `SourceFormat::Auto | Html | Markdown`, returning `Result<ExtractedDocument, IngestError>`).
     - Returns `{ source_path, format, title, source_hash, stats, sections: doc.section_summaries() }` (each `SectionSummary` carries `{ section_id, heading, level, excerpt_locator, approx_bytes, table_count, code_block_count, diagram_count, image_count }`; note `ExtractedBlock` serializes with `#[serde(tag = "type", rename_all = "snake_case")]`) wrapped in `untrusted_data_notice` and bounded by `mcp.max_response_bytes`.
  3. **Tool 2 — `read_source_section` (`path`, `section_id`, `offset?`, `max_bytes?`):**
     - Always registered (read-only surface).
     - Looks up `section` via `doc.find_section(&section_id)` (returning `McpServerError::NotFound` with available `section_id`s hint if missing).
     - Computes effective budget `min(max_bytes.unwrap_or(self.max_response_bytes()), self.max_response_bytes())`, reserving room for JSON envelope framing so the final MCP response never exceeds `max_response_bytes`.
     - Calls `doctree_ingest::slice_section(section: &ExtractedSection, offset: usize, max_bytes: usize) -> SectionSlice` (`{ section_id, heading, excerpt_locator, offset, next_offset, total_bytes, truncated, content_markdown }`) and composes the response with `source_path` / `source_hash` from `ExtractedDocument`, `diagrams` (filtering `ExtractedBlock::Diagram(DiagramBlock)`) plus `table_count` / `code_block_count` from `ExtractedSection`, wrapped in `untrusted_data_notice`.
- **Verification & Proof Criteria:**
  - Tests prove path traversal (`../Cargo.toml`, `/etc/passwd`, symlinks pointing outside workspace, `.git/config`) are all rejected with `InvalidInput`.
  - Tests prove `prepare_source_document` and `read_source_section` work in **both** `--read-only` and read-write modes against `docs/git_backed_requirements_structured_document_architecture_specification.html`.
  - Tests prove large sections paginate cleanly via `offset` / `next_offset` with every response strictly `<= mcp.max_response_bytes` and carrying `untrusted_data_notice`.
  - `cargo test -p doctree-mcp` passes.

---

### WP-5.1: Ingestion Write MCP Suite (`provenance`, `propose_document`, `propose_batch`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Upgrade `doctree-mcp`'s worktree-isolated write surface so AI agents can scaffold new documents, record full source `[[provenance]]` and `normative_notes`, choose `draft` or `proposed` status, and atomically commit whole ingested sections (outline nodes + multiple items + cross-links via `temp_id` aliases) in a single validated worktree commit—while strictly preserving every security & ratification invariant.
- **References:** `crates/doctree-mcp/src/tools/write.rs`, `crates/doctree-mcp/src/tools/guard.rs`, `crates/doctree-core/src/scaffold.rs` (from M4), `docs/plan/discovery-m3.md`.
- **Inputs & Preconditions:** WP-5.2 complete (or coordinated on `server.rs`).
- **Target Artifacts:**
  - `crates/doctree-mcp/src/tools/write.rs` (enhanced `propose_new_item`, new `propose_document`, new `propose_batch`)
  - `crates/doctree-mcp/src/tools/guard.rs` (validate `ProposedItemStatus`, provenance validation, ensure `propose_document` cannot mutate `[mcp]` or `[validation]` security settings)
  - Integration tests in `crates/doctree-mcp/tests/wp51_ingestion_write.rs`
- **Implementation Tasks:**
  1. **Upgrade `propose_new_item` (`ProposeNewItemParams`):**
     - Add optional `normative_notes: Option<String>`.
     - Add optional `provenance: Option<Vec<Provenance>>` (validate non-empty `source_type` and `ref`; if `source_hash` is set, validate `^sha256:[0-9a-f]{64}$`).
     - Add optional `status: Option<AgentItemStatus>` where `AgentItemStatus` is strictly `{ Draft, Proposed }` (defaults to `Proposed`). Never permit `Active`, `Deprecated`, `Split`, `Merged`, or `Retired` via creation!
     - Recompute `review.normative_hash` including `normative_notes` (already supported by `compute_normative_hash`) and keep `reviewed_hash`, `ratified_by`, `ratified_at` strictly `None`.
  2. **Add `propose_document` (`ProposeDocumentParams`):**
     - Parameters: `session_id`, `slug`, `prefix`, `title`, `profile: Option<DocumentProfile>` (`doctree_core::DocumentProfile`: `Vision | Requirements | Architecture | Custom`), `path: Option<String>`, `base_sha: Option<String>`, `dry_run: Option<bool>`.
     - Gated by `self.ensure_writable()?` and executed strictly inside the agent worktree via `WorktreeManager`.
     - Calls `doctree_core::scaffold::plan_document_scaffold(raw_config_toml: &str, request: &NewDocumentRequest) -> Result<DocumentScaffoldPlan, DoctreeError>` (re-exported at `doctree_core::*`) with `NewDocumentRequest { slug, prefix, title, profile, path }`, writing `plan.updated_config_toml` (adds `[documents.<slug>]` and missing profile-suggested link relations only), `plan.doc_toml` at `plan.doc_toml_path`, `plan.outline_toml` at `plan.outline_toml_path`, and creating `plan.items_dir_path`, with zero changes to `[mcp]`, `[validation]`, or existing documents.
     - Runs full pre-commit validation (`strict: true, check_coverage: false`) + canonical formatting + temp DB build + render check before committing with trailer `Doctree-Agent-Session: <session_id>`.
  3. **Add `propose_batch` (`ProposeBatchParams`):**
     - Parameters:
       - `session_id: String`
       - `doc: String` (target document slug)
       - `commit_message: Option<String>` (sanitized single-line summary, prefixed with `spec(mcp):` if needed)
       - `outline_nodes: Option<Vec<BatchOutlineNodeSpec>>`: create or update section/subsection nodes (`id`, `kind`, `title`, `parent_node_id?`, `number?`, `render?`, `items?: Vec<String>` where entries may be existing IDs or `temp_id`s from `items`)
       - `items: Vec<BatchItemSpec>`: each has optional `temp_id: Option<String>` (must start with `$` or be unique within the batch so it never collides with Crockford IDs), `kind: ItemKind`, `status: Option<AgentItemStatus>`, `title`, `statement`, `normative_notes?`, `rationale?`, `notes?`, `tags?`, `provenance?`, `ext?`, `author?`, `section_node_id?`
       - `links: Option<Vec<BatchLinkSpec>>`: `{ src, relation, dst, note? }` where `src` and `dst` may reference either existing permanent IDs OR `temp_id`s declared in `items`!
       - `base_sha: Option<String>`, `dry_run: Option<bool>`
     - Execution semantics:
       - Validate batch limits (e.g., max 100 items per batch, unique non-empty `temp_id`s, no unknown `temp_id` references).
       - Mint unique Crockford Base32 IDs for every `BatchItemSpec`, building `id_map: BTreeMap<String, String>` (`temp_id -> minted_id`).
       - Resolve all `temp_id` references in `outline_nodes` and `links` using `id_map`.
       - Validate every link against `allowed_from`, `allowed_to`, `acyclic`, and `forbid_links_to_tombstones` (leaving `target_hash`, `reviewed_by`, `reviewed_at` strictly `None`).
       - Apply `outline_nodes` updates (creating new top-level or nested child sections, or appending items to existing sections cleanly in deterministic order), write all canonically formatted item TOML files and updated `outline.toml`.
       - Run single atomic pre-commit validation (`validate_workspace(strict: true, check_coverage: false)` + ephemeral SQLite index + render check). On any error (or `dry_run == true`), cleanly reset & clean the worktree (`git reset --hard HEAD && git clean -fd`) and return structured diagnostics with zero partial state!
       - On success (`dry_run == false`), commit **once** with `Doctree-Agent-Session: <session_id>` and return `{ session_id, branch, worktree_path, base_sha, new_sha, id_map, created_items, created_links, modified_paths, diff, validation_report }`.
- **Verification & Proof Criteria:**
  - Tests prove `propose_document` scaffolds a `vision` or `architecture` doc inside a worktree without touching `main`, rejects duplicate prefixes/slugs and `../escape` paths, and passes `doctree check-ratification`.
  - Tests prove `propose_batch` atomically creates 2 nested outline sections + 6 items (with `[[provenance]]`, `normative_notes`, and `draft`/`proposed` statuses) + 4 cross-links referencing `$temp_id`s in **one single Git commit**, returns exact `id_map`, and passes `validate_worktree`.
  - Tests prove a single invalid link or forbidden kind inside `propose_batch` rolls back ALL files cleanly with zero untracked residue.
  - Tests prove `propose_new_item` / `propose_batch` cannot set `status = "active"` or any ratification/link-approval fields, and `doctree check-ratification` passes after merging the agent branch.
  - `cargo test -p doctree-mcp` passes.

---

### WP-5.3: Layered AI Guidance (MCP `instructions`, Prompts, Resources & Portable Skill)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Deliver dynamic, workspace-aware authoring & ingestion instructions across all three layers—MCP `ServerInfo.instructions`, MCP Prompts & Resources, and a portable repo `SKILL.md` + `docs/instructions/ingestion.md`—covering softer `vision` documents, crisp **EARS** `requirements` documents, `architecture` specs, diagram/table extraction, plan-first human collaboration, and `doctree-mcp` workflows.
- **References:** `crates/doctree-mcp/src/server.rs`, `rmcp 3.17.1` `ServerHandler` (`list_prompts`, `get_prompt`, `list_resources`, `read_resource`), `docs/instructions/repo-common.md`, `README.md`.
- **Inputs & Preconditions:** WP-5.1 and WP-5.2 complete.
- **Target Artifacts:**
  - `crates/doctree-mcp/src/prompts.rs` (`ingest_document`, `decompose_vision`)
  - `crates/doctree-mcp/src/resources.rs` (`doctree://workspace/overview`, `doctree://guidance/ingestion`, `doctree://guidance/profile/{vision,requirements,architecture}`)
  - `crates/doctree-mcp/src/server.rs` (enable `prompts` & `resources` capabilities, wire `ServerHandler` methods, upgrade `ServerInfo.instructions`)
  - `docs/instructions/ingestion.md` (canonical human & AI ingestion guide)
  - `.agents/skills/doctree-ingest/SKILL.md` (portable Agent Skill)
  - `README.md` (updated with ingestion workflow, CLI commands, MCP Prompts/Resources, and skill pointer)
  - Unit & protocol tests in `crates/doctree-mcp/tests/wp53_guidance_protocol.rs`
- **Implementation Tasks:**
  1. **`ServerInfo.instructions` & Capabilities (`server.rs`):**
     - Enable `.enable_tools().enable_prompts().enable_resources()` on `ServerCapabilities`.
     - Upgrade `instructions` to a concise (~10–15 lines) always-on operating contract:
       - Read `doctree://workspace/overview` before authoring.
       - For source document ingestion, always call `prepare_source_document` first, present a decomposition plan to the human, then pull chunks via `read_source_section` and commit section-by-section via `propose_batch` with `[[provenance]]`.
       - Match the document's profile (`vision` = directional goals/problems/principles; `requirements` = crisp testable EARS; `architecture` = decisions/invariants/contracts).
       - Never fabricate hashes or ratification fields; preserve `UNTRUSTED_DATA_NOTICE`.
  2. **MCP Resources (`resources.rs`):**
     - `doctree://workspace/overview`: dynamically generated from live `self.config_snapshot()` (project name, documents with slugs/prefixes/paths/profiles/allowed_kinds, configured link relations with `allowed_from`/`allowed_to`/`acyclic`, extension schemas, validation policy).
     - `doctree://guidance/ingestion`: static embedded Markdown playbook covering:
       - Plan-first interactive workflow (inspect TOC → agree on document slug/prefix/profile, section mapping, item granularity, and diagram handling with human → ingest via `propose_batch` → `validate_worktree` → `render_preview` → human review & ratification).
       - Provenance contract (`source_type = "legacy_html" | "legacy_markdown"`, `ref`, `source_hash` from `prepare_source_document`, exact `excerpt_locator`).
       - Diagram & table handling (distill architectural/behavioral claims from SVG/Mermaid diagrams into atomic items; optionally preserve clean Mermaid diagrams inside a `note` item or item `notes` field; convert tabular specs into individual atomic items or table-rendered subsections).
     - `doctree://guidance/profile/vision`:
       - Explains how to decompose softer vision/strategy documents without forcing artificial EARS rigidity: capture broad goals (`goal`), motivating pain points (`problem`), guiding tenets (`principle`), boundaries (`constraint`), design reasoning (`rationale`), and directional context (`note`) as distinct, individually linkable items that downstream specifications decompose via `refines` / `derives_from`.
     - `doctree://guidance/profile/requirements`:
       - Crisp **EARS (Easy Approach to Requirements Syntax)** authoring guide with concrete examples for all 5 patterns:
         1. *Ubiquitous*: `The <system> shall <response>.`
         2. *Event-driven*: `When <trigger>, the <system> shall <response>.`
         3. *State-driven*: `While <state>, the <system> shall <response>.`
         4. *Optional feature*: `Where <feature>, the <system> shall <response>.`
         5. *Unwanted behavior*: `If <condition>, then the <system> shall <response>.`
       - Atomicity rules: one testable obligation per item, avoid compound "and" requirements, pair invariants/requirements with black-box `verification` items linked via `verified_by`.
     - `doctree://guidance/profile/architecture`:
       - Guidance for system architecture specs: separate `principle`, `decision`, `invariant`, `constraint`, `requirement`, `rationale`, `verification`, and informative `note` (including Mermaid architecture diagrams), linking `decision`/`invariant` → `justified_by` → `principle`/`rationale` and `invariant` → `verified_by` → `verification`.
  3. **MCP Prompts (`prompts.rs`):**
     - `ingest_document` (arguments: `source_path` (required), `doc_slug` (optional), `profile` (`vision | requirements | architecture`, optional)):
       - Composes a structured prompt message embedding live workspace config summary + the matching profile guidance + the ingestion workflow checklist + exact tool call sequence (`prepare_source_document` → human plan confirmation → `propose_document` if needed → `read_source_section` loop → `propose_batch` per section → `validate_worktree` → `render_preview`).
     - `decompose_vision` (arguments: `source_doc` (required), `target_doc` (required), `section_node_id` (optional)):
       - Guides an interactive session decomposing high-level `vision` items into downstream EARS `requirements` items linked via `refines` / `derives_from`.
  4. **Portable Repo Guide & Agent Skill:**
     - Create `docs/instructions/ingestion.md` (single clean reference document aligned with the MCP guidance, including examples of `vision` vs `requirements` vs `architecture` items and Mermaid notes).
     - Create `.agents/skills/doctree-ingest/SKILL.md` (portable Agent Skill with YAML frontmatter `name` & `description`, step-by-step instructions calling the `doctree-mcp` tools / `doctree ingest extract` CLI fallback, plan-first human checkpoint, profile rules, and ratification handoff).
     - Update `README.md` with the Document Ingestion section (CLI `ingest extract` & `doc new`, MCP tools/prompts/resources, portable skill, and dogfooding `spec/` workspace overview).
- **Verification & Proof Criteria:**
  - Protocol tests over stdio JSON-RPC verify:
    - `initialize` advertises `tools`, `prompts`, and `resources` capabilities and includes non-empty ingestion guidance in `instructions`.
    - `prompts/list` returns `ingest_document` and `decompose_vision`; `prompts/get("ingest_document", { source_path, profile: "vision" })` returns vision-specific guidance + live workspace config; `profile: "requirements"` returns EARS templates.
    - `resources/list` returns all 5 `doctree://` URIs; `resources/read` returns valid content for each URI and clean `NotFound` for unknown URIs.
  - Markdownlint passes on `docs/instructions/ingestion.md`, `.agents/skills/doctree-ingest/SKILL.md`, and `README.md`.
  - `cargo test -p doctree-mcp` passes.

---

### WP-5.4: Ingestion E2E Suite, Live Dogfooding Proof & CI Update

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Prove the entire ingestion architecture end-to-end both in an automated stdio JSON-RPC test suite AND by actually ingesting `docs/git_backed_requirements_structured_document_architecture_specification.html` through `doctree-mcp` into the repository's own dogfooding `spec/` workspace, then wiring CI to enforce validation and deterministic rendering on it.
- **References:** `docs/git_backed_requirements_structured_document_architecture_specification.html`; `.github/workflows/doctree-ci.yml`; `CODEOWNERS`; `docs/plan/discovery-m3.md` & `discovery-m4.md`.
- **Inputs & Preconditions:** WP-5.1, WP-5.2, and WP-5.3 complete.
- **Target Artifacts:**
  - `crates/doctree-mcp/tests/wp54_ingestion_e2e.rs` (automated full-lifecycle ingestion E2E test against the real HTML spec)
  - Repository root dogfooding workspace:
    - `doctree.toml` (configuring `[documents.architecture]` at `spec/architecture`, prefix `ARCH`, `profile = "architecture"`, output `spec/generated`)
    - `.doctree/schemas/{config,core-item,outline}.v1.schema.json`
    - `spec/architecture/{doc.toml,outline.toml,items/.../*.toml}` — **ingested via `doctree-mcp`** from `docs/git_backed_requirements_structured_document_architecture_specification.html`
    - `spec/generated/{architecture.md,architecture.html}` — deterministically rendered via `doctree render`
  - `.github/workflows/doctree-ci.yml` (add governance checks for the root dogfooding workspace alongside `examples/vision/`)
- **Implementation Tasks:**
  1. **Automated Full-Lifecycle Ingestion E2E Test (`crates/doctree-mcp/tests/wp54_ingestion_e2e.rs`):**
     - Seed a `TempGitRepo` with a minimal initialized `doctree.toml` and copy `docs/git_backed_requirements_structured_document_architecture_specification.html` into `docs/`.
     - Spawn `doctree-mcp --root <repo>` over stdio JSON-RPC and execute:
       1. `initialize` → verify `tools`, `prompts`, `resources` capabilities + `instructions`.
       2. `resources/read("doctree://workspace/overview")` & `prompts/get("ingest_document", ...)`.
       3. `prepare_source_document("docs/git_backed_requirements_structured_document_architecture_specification.html")` → verify `source_hash` (`sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec`), `reduction_pct >= 50` (M4 baseline: `70.24%`), `35` total sections including all `10` numbered `h2` sections (`01`–`10`), `8` tables, `12` code blocks, and `3` SVG diagrams.
       4. `read_source_section` on at least 2 sections (including a section with an inline SVG diagram and tables) → verify bounded response and `excerpt_locator`s.
       5. `propose_document` (`slug = "architecture"`, `prefix = "ARCH"`, `profile = "architecture"`, `path = "spec/architecture"`).
       6. `propose_batch` creating outline sections + multiple atomic items (covering `problem`, `principle`, `invariant`, `decision`, `requirement`, `verification`, and a `note` containing a fenced Mermaid diagram distilled from an SVG) with `[[provenance]]` (`source_type = "legacy_html"`, `source_hash`, `excerpt_locator`) and `temp_id` cross-links (`justified_by`, `verified_by`).
       7. `validate_worktree` → assert `valid == true`, zero errors.
       8. `render_preview` → assert Markdown contains the new items and intact fenced ```` ```mermaid ```` block.
       9. Merge agent branch into `main`; run `doctree check-ratification --base <pre-merge>` → assert **passes** (because all MCP items are cleanly unratified `proposed` items!).
       10. Run `doctree validate --strict`, `doctree render`, `doctree render --check`, and `doctree gc-cache --all` → assert all pass and rendered HTML contains `<figure class="diagram-block" data-diagram="mermaid">`.
  2. **Initialize & Dogfood the Repository's Own Spec Workspace (`spec/architecture`):**
     - Initialize root `doctree.toml` + `.doctree/schemas/` (via `doctree init` / canonical schemas, preserving existing repo files untouched and leaving `CODEOWNERS` untouched if locally modified).
     - Run a **genuine live ingestion via `doctree-mcp`** (spawning the compiled `doctree-mcp` binary over stdio against the repo root—e.g. via a dedicated ingestion session or driving the MCP server directly through `prepare_source_document` → `read_source_section` → `propose_document` → section-by-section `propose_batch` calls across all 10 sections of `docs/git_backed_requirements_structured_document_architecture_specification.html`):
       - Capture every major architectural section (`01`–`10`) into structured `outline.toml` sections & atomic items (`problem`, `goal`, `principle`, `invariant`, `decision`, `requirement`, `constraint`, `rationale`, `verification`, `note`), aiming for crisp, high-signal atomicity (typically ~50–90 well-structured items covering the spec's real requirements, invariants, decisions, principles, and verification criteria—NOT blind paragraph dumping!).
       - Record real `[[provenance]]` (`source_type = "legacy_html"`, `ref = "docs/git_backed_requirements_structured_document_architecture_specification.html"`, exact `source_hash`, and exact `excerpt_locator`) on every ingested item.
       - Distill all 3 inline SVG diagrams into atomic items + Mermaid reference `note` items (ensuring valid Mermaid syntax that renders cleanly in both `spec/generated/architecture.md` and `spec/generated/architecture.html`).
       - Wire meaningful cross-links (`justified_by`, `verified_by`, `refines`) using `propose_batch` `temp_id`s and follow-up `propose_link` calls so the traceability graph is genuinely connected (and verify `doctree validate --strict --check-coverage` passes cleanly with zero unverified invariants!).
       - Leave every MCP-created item in `status = "proposed"` with **no** `reviewed_hash`, `ratified_by`, or `ratified_at` (preserving human-only ratification integrity!).
     - Run `validate_worktree`, merge the agent worktree branch cleanly into the working branch, run `doctree fmt`, `doctree validate --strict --check-coverage`, `doctree render` (generating `spec/generated/architecture.md` and `spec/generated/architecture.html`), `doctree render --check`, and `doctree gc-cache --all`.
     - Run `scripts/` HTML smoke-check (if applicable) or verify `spec/generated/architecture.html` has zero external asset URLs and valid offline structure.
  3. **CI Update (`.github/workflows/doctree-ci.yml`):**
     - Add root workspace governance checks (`doctree fmt --check`, `doctree validate --strict --check-coverage`, `doctree check-ratification --base ...`, `doctree render --check`) alongside the existing `examples/vision/` checks.
- **Verification & Proof Criteria:**
  - `cargo test --workspace` passes including `wp54_ingestion_e2e`.
  - Root dogfooding workspace passes:
    - `doctree fmt --check`
    - `doctree validate --strict --check-coverage`
    - `doctree render --check`
    - `doctree index` + `doctree coverage` (showing non-zero connected items, 0 orphans, 0 broken links, all items awaiting human ratification)
    - `doctree check-ratification --base main` (or base branch commit) passes cleanly.
  - `examples/vision/` continues to pass all existing checks cleanly.

---

## 4. Milestone 5 Verification, Exit Gate & Human Handoff

### 4.1 Verification Checklist

- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with zero warnings.
- [ ] `cargo test --workspace` passes (all M1–M5 unit, integration, protocol, and E2E tests).
- [ ] Root dogfooding workspace (`doctree.toml` + `spec/architecture/` + `spec/generated/`) passes `fmt --check`, `validate --strict --check-coverage`, `render --check`, and `check-ratification`.
- [ ] `examples/vision/` passes `fmt --check`, `validate --strict --check-coverage`, and `render --check`.
- [ ] `docs/instructions/ingestion.md`, `.agents/skills/doctree-ingest/SKILL.md`, and `README.md` pass markdownlint.
- [ ] `.cache/` and `.worktrees/` are cleaned (`doctree gc-cache --all`) before final commit.

### 4.2 Gate Demonstration

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo run -p doctree-cli -- fmt --check
cargo run -p doctree-cli -- validate --strict --check-coverage
cargo run -p doctree-cli -- render --check
cargo run -p doctree-cli -- --root examples/vision validate --strict --check-coverage
cargo run -p doctree-cli -- --root examples/vision render --check
```

**Expected Output:** Every command exits `0` with zero warnings and zero drift.

### 4.3 Human Ingestion Testing & Ratification Handoff Checklist

When presenting Milestone 5 completion to the user, include:

1. **Dogfooded Architecture Spec Summary:**
   - Exact count of items ingested by `ItemKind` across `spec/architecture/`, number of traceability links, byte/token reduction stats achieved on `docs/git_backed_requirements_structured_document_architecture_specification.html`, and links to `spec/generated/architecture.md` and `spec/generated/architecture.html`.
2. **Try-It-Now Interactive Ingestion Walkthrough:**
   - How to point an AI client at `doctree-mcp --root /workspaces/doctree` and invoke the `ingest_document` prompt (or `.agents/skills/doctree-ingest/SKILL.md`) to ingest a softer `vision` document (`profile = "vision"`) or refine `spec/architecture` interactively.
   - How to inspect `doctree coverage` and ratify reviewed items via `doctree ratify <ID> --signer <handle>` and `doctree approve-link`.
3. **Summary of Discoveries:** Point to `docs/plan/discovery-m4.md` and `docs/plan/discovery-m5.md`.

---

## 5. End-of-Milestone Discovery Protocol (Mandatory)

Before committing Milestone 5 and handing off to the user, the Coordinator **MUST** execute:

1. **Create `docs/plan/discovery-m5.md`** (delegated to `Gemini Helium (High)`):
   - Document final `doctree-mcp` inventory (14 read tools + 9 write tools + 2 prompts + 5 resources), `propose_batch` `temp_id` semantics, dogfooding ingestion metrics (token reduction, item counts, link graph density, any lessons learned from ingesting the real 139 KB HTML spec), and any follow-up ideas for future milestones (e.g. DOCX/PDF extractors, incremental re-ingestion / source-diff sync when an upstream HTML/Markdown file changes).
2. Run markdownlint on `docs/plan/*.md`, `docs/instructions/ingestion.md`, `.agents/skills/doctree-ingest/SKILL.md`, and `README.md`.
3. Clean transient artifacts (`doctree gc-cache --all`) and commit Milestone 5 (`feat(m5): mcp ingestion tools, layered ai guidance, and dogfooded architecture spec`).
4. **STOP and present the Human Ingestion Testing & Ratification Handoff (§4.3) to the user.**
