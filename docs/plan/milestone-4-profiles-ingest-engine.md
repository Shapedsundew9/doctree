# Milestone 4 Plan: Document Profiles, Rich/Mermaid Rendering & Mechanical Ingestion Engine (`doctree-ingest`)

**Builds on:** Completed Phases 1–3 Prototype (`docs/plan/discovery-m1.md` through `discovery-m3.md`)  
**Target Outcome:** Document profiles (`vision`, `requirements`, `architecture`, `custom`) enabling both softer vision/strategy documents and crisp EARS specifications in one workspace, block-preserving Markdown/HTML rendering (with safe offline Mermaid & fenced code pass-through), a pure-Rust `doctree-ingest` mechanical document preprocessor for HTML and Markdown (stripping boilerplate, extracting tables/code/Mermaid/inline SVG diagrams, hashing source files, and producing section-chunked IR with `excerpt_locator`s), and CLI commands (`doctree ingest extract`, `doctree doc new`).

> **Precondition:** Read `docs/plan/README.md`, `docs/plan/discovery-m3.md`, and `docs/plan/coordinator-runbook-ingestion.md` before starting any work package.

---

## 1. Infrastructure & Environment Setup (Must Execute First)

> **No-Workaround Rule:** Wire the new `crates/doctree-ingest` workspace member and shared parser dependencies cleanly in root `Cargo.toml` in `WP-4.1` before running `WP-4.2` and `WP-4.3` in parallel. Do not duplicate dependency versions across member crates.

### 1.1 Cargo Workspace & Shared Dependencies

1. Add `"crates/doctree-ingest"` to `[workspace].members` in root `Cargo.toml`.
2. Add well-established pure-Rust parsing dependencies to `[workspace.dependencies]` in root `Cargo.toml`:
   - `scraper` (HTML5 DOM parsing + CSS selectors built on `html5ever`)
   - `pulldown-cmark` (CommonMark + GFM tables/strikethrough/tasklists event parser)
   - Keep `doctree-ingest` lightweight with zero network or headless-browser dependencies; reuse existing `serde`, `serde_json`, `sha2`, `thiserror`, `regex`, and `unicode-normalization` workspace dependencies.
3. Update `docs/instructions/repo-common.md` to document `crates/doctree-ingest` in the Repository Layout section.
4. Verify `cargo check --workspace` resolves and compiles cleanly offline/with cached crates (no devcontainer rebuild required unless a missing OS library appears—which `scraper` and `pulldown-cmark` do not need since both are pure Rust).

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

    WP41["WP-4.1: Workspace Scaffolding &<br/>doctree-ingest Crate Setup"]:::tertiary
    WP42["WP-4.2: Document Profiles (doctree-core)<br/>& Rich/Mermaid Rendering (doctree-render)"]:::primary
    WP43["WP-4.3: Mechanical HTML/MD/Diagram<br/>Extractor (doctree-ingest)"]:::primary
    WP44["WP-4.4: CLI Commands<br/>(doctree ingest extract & doc new)"]:::secondary
    GATE["M4 Exit Gate &<br/>Discovery Capture (discovery-m4.md)"]:::note

    WP41 --> WP42
    WP41 --> WP43
    WP42 --> WP44
    WP43 --> WP44
    WP44 --> GATE
```

> **Parallelism Note:** `WP-4.2` (`doctree-core` + `doctree-render` + `examples/vision/.doctree/schemas/config.v1.schema.json`) and `WP-4.3` (`crates/doctree-ingest`) touch completely disjoint crates once `WP-4.1` lands all root `Cargo.toml` / `Cargo.lock` dependency updates, so they may execute in parallel.

---

## 3. Work Package Specifications

### WP-4.1: Workspace Scaffolding & `doctree-ingest` Crate Setup

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Add `crates/doctree-ingest` to the Cargo workspace, pin `scraper` and `pulldown-cmark` in root `[workspace.dependencies]`, and update `docs/instructions/repo-common.md`.
- **References:** `docs/instructions/repo-common.md`; `Cargo.toml`.
- **Target Artifacts:**
  - `Cargo.toml` (workspace members + `scraper`, `pulldown-cmark`, `doctree-ingest` path dep if helpful)
  - `crates/doctree-ingest/Cargo.toml`
  - `crates/doctree-ingest/src/lib.rs` (minimal stub + crate doc)
  - `docs/instructions/repo-common.md` (document `crates/doctree-ingest`)
- **Implementation Tasks:**
  1. Add `scraper` and `pulldown-cmark` to `[workspace.dependencies]` in root `Cargo.toml` (using current stable crates compatible with `rust-version = "1.101"` and edition `2024`).
  2. Create `crates/doctree-ingest` with `edition.workspace = true`, `rust-version.workspace = true`, `license.workspace = true`, and `[lints] workspace = true` matching existing workspace crates.
  3. Update `docs/instructions/repo-common.md` Repository Layout list to include `crates/doctree-ingest`.
  4. Verify `cargo check --workspace` and `cargo test --workspace` pass cleanly.
- **Verification & Proof Criteria:**
  - `cargo check --workspace` exits `0`.
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings` exits `0`.
  - `Cargo.lock` contains resolved `scraper` and `pulldown-cmark` entries with zero conflicts.

---

### WP-4.2: Document Profiles (`doctree-core`) & Rich/Mermaid Rendering (`doctree-render`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Add configurable `DocumentProfile` support (`vision`, `requirements`, `architecture`, `custom`) while keeping the 10 core `ItemKind` values unchanged and preserving full v1.0 backwards compatibility; upgrade `doctree-render` so multi-line fenced code blocks and Mermaid charts inside item fields render cleanly in both Markdown and offline HTML.
- **References:** `crates/doctree-core/src/config.rs`, `crates/doctree-core/src/validate.rs`, `crates/doctree-core/src/schema.rs`, `crates/doctree-render/src/lib.rs`, `crates/doctree-render/src/templates/{markdown,html}.jinja`.
- **Inputs & Preconditions:** WP-4.1 complete.
- **Target Artifacts:**
  - `crates/doctree-core/src/config.rs` (`DocumentProfile`, `ProfileDefaults`, optional `profile` on `DocumentEntry` & `DocConfig`, optional `require_verification_for` override on `DocConfig`, updated `EffectiveDocConfig`)
  - `crates/doctree-core/src/validate.rs` (per-document `require_verification_for` enforcement with fallback to workspace `[validation].require_verification_for`)
  - `crates/doctree-core/src/schema.rs` + regenerated `examples/vision/.doctree/schemas/config.v1.schema.json`
  - `crates/doctree-render/src/lib.rs` + `crates/doctree-render/src/templates/{markdown,html}.jinja` (block-preserving Markdown & safe offline HTML rendering for fenced code / Mermaid blocks)
  - Unit & integration tests in `doctree-core` and `doctree-render`
- **Implementation Tasks:**
  1. **Document Profiles in `doctree-core::config`:**
     - Define `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)] #[serde(rename_all = "snake_case")] pub enum DocumentProfile { Vision, Requirements, Architecture, Custom }`.
     - Implement `DocumentProfile::defaults(self) -> ProfileDefaults` providing:
       - `Vision`: softer, directional authoring style; default `allowed_kinds = [Problem, Goal, Principle, Constraint, Rationale, Decision, Note]`; default `require_verification_for = []`; suggested link relations (`refines`, `derives_from`, `justified_by`).
       - `Requirements`: crisp, testable **EARS** style; default `allowed_kinds = [Requirement, Invariant, Constraint, Verification, Rationale, Note]`; default `require_verification_for = [Invariant, Requirement]`; suggested link relations (`verified_by`/`verifies`, `refines`/`refined_by`, `derives_from`/`derived_by`, `justified_by`/`justifies`).
       - `Architecture`: system design & invariants; default `allowed_kinds = [Problem, Goal, Principle, Invariant, Requirement, Constraint, Rationale, Decision, Verification, Note]` (all 10); default `require_verification_for = [Invariant]`; suggested link relations (`verified_by`/`verifies`, `justified_by`/`justifies`, `refines`/`refined_by`, `derives_from`/`derived_by`).
       - `Custom`: no automatic kind restrictions; inherits workspace defaults verbatim.
     - Add optional `#[serde(default, skip_serializing_if = "Option::is_none")] pub profile: Option<DocumentProfile>` to `DocumentEntry` (`[documents.<slug>]`) and `DocConfig` (`doc.toml`), plus optional `#[serde(default, skip_serializing_if = "Option::is_none")] pub require_verification_for: Option<Vec<ItemKind>>` to `DocConfig`.
     - In `WorkspaceConfig::effective_doc_config`:
       - Resolve `profile`: `doc.toml` overrides `doctree.toml` entry (`None` when neither specifies one, preserving 100% backwards compatibility with existing workspaces!).
       - Resolve `allowed_kinds`: explicit `doc.toml` `allowed_kinds` wins; else if `profile` is set (and not `Custom`), use profile default `allowed_kinds`; else `None` (all kinds allowed).
       - Resolve `require_verification_for`: explicit `doc.toml` override wins; else if `profile` is set (and not `Custom`), use profile default `require_verification_for`; else fall back to workspace `[validation].require_verification_for`.
     - Expose `DocumentProfile::as_str()` and `FromStr` for CLI/MCP use.
  2. **Per-Document Coverage Validation (`doctree-core::validate`):**
     - Update the coverage check (`check_coverage: true`) to check each item against its owning document's `doc.config.require_verification_for` instead of only the global `workspace.config.validation.require_verification_for`.
     - Verify `examples/vision/` (which has no `profile` set) behaves identically to M3.
  3. **JSON Schema Sync:**
     - Regenerate embedded `config.v1.schema.json` via `doctree_core::schema` (and update `examples/vision/.doctree/schemas/config.v1.schema.json` if needed) so strict schema validation accepts `profile` on `[documents.<slug>]`.
  4. **Rich / Mermaid Block-Preserving Rendering (`doctree-render`):**
     - Currently `filter_md_inline` collapses all newlines into spaces, which destroys fenced code blocks (` ```mermaid `, ` ```toml `, etc.) and multi-paragraph notes.
     - Add a `md_block` filter in `doctree-render/src/lib.rs`:
       - If the text contains no fenced code blocks (` ``` ` / `~~~`) and no blank-line paragraph breaks, return inline collapsed text matching current single-line output (preserving zero-drift compatibility with existing rendered fixtures like `examples/vision/generated/vision.md`!).
       - If the text contains fenced code blocks or multiple paragraphs, preserve line breaks cleanly with deterministic 2-space list-item indentation so CommonMark renders the fenced code/Mermaid block as a valid child of the item bullet.
     - Add an `html_rich` filter (returning `minijinja::Value::from_safe_string` **only after** escaping every character of non-HTML text safely):
       - Split input deterministically on fenced code blocks (` ```[lang]\n...\n``` `).
       - Escape all prose segments with strict HTML escaping (`&`, `<`, `>`, `"`, `'`) and wrap paragraphs cleanly (preserving single-line compatibility for simple items).
       - Render fenced blocks as `<pre class="code-block"><code class="language-{sanitized_lang}">{escaped_code}</code></pre>`; when `lang == "mermaid"`, wrap in `<figure class="diagram-block" data-diagram="mermaid"><figcaption>Mermaid Diagram</figcaption><pre class="code-block"><code class="language-mermaid">{escaped_code}</code></pre></figure>`.
       - **Zero external CDNs, zero inline `<script>` execution, zero raw unescaped HTML pass-through** (100% offline, deterministic, XSS-safe).
     - Apply `md_block` / `html_rich` to `statement`, `normative_notes`, and `notes` in `markdown.jinja` and `html.jinja` (keeping table cells on `md_cell` / escaped inline text).
     - Add CSS styling for `.code-block` and `.diagram-block` in `html.jinja`.
- **Verification & Proof Criteria:**
  - `examples/vision/generated/vision.md` passes `doctree render --check` with zero unexpected drift (or if CSS in `html.jinja` changes, re-render `examples/vision/generated/vision.html` cleanly and verify determinism).
  - Unit tests in `doctree-core` proving:
    - A workspace with a `vision` document (`profile = "vision"`) and a `requirements` document (`profile = "requirements"`) allows unverified `goal`/`principle` items in `vision` while enforcing verification links on `requirement`/`invariant` items in `requirements`.
    - `profile = "vision"` rejects `verification` items unless overridden in `doc.toml`.
    - Existing configs without `profile` parse and validate identically to M3.
  - Unit tests in `doctree-render` proving:
    - An item with a fenced ```` ```mermaid ```` block in `notes` renders valid fenced Mermaid in Markdown and escaped `<figure class="diagram-block" data-diagram="mermaid">...<code class="language-mermaid">` in HTML.
    - Embedded `<script>alert(1)</script>` inside prose or fenced blocks is strictly HTML-escaped.
  - `cargo test -p doctree-core -p doctree-render` passes.

---

### WP-4.3: Mechanical HTML / Markdown / Diagram Preprocessor (`crates/doctree-ingest`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Build a deterministic, pure-Rust mechanical document preprocessor that strips markup/CSS/JS/chrome boilerplate from HTML and Markdown documents, extracts structured sections, tables, code blocks, Mermaid diagrams, and inline SVG diagram text/labels, computes a canonical `source_hash`, assigns stable `excerpt_locator`s, and slices sections within caller byte budgets.
- **References:** `docs/git_backed_requirements_structured_document_architecture_specification.html` (real-world test corpus); `crates/doctree-core/src/model.rs` (`Provenance`).
- **Inputs & Preconditions:** WP-4.1 complete.
- **Target Artifacts:**
  - `crates/doctree-ingest/src/lib.rs` (public API & format auto-detection)
  - `crates/doctree-ingest/src/model.rs` (`SourceFormat`, `ExtractedDocument`, `ExtractionStats`, `ExtractedSection`, `ExtractedBlock`, `DiagramBlock`, `DiagramFormat`, `SectionSummary`, `SectionSlice`)
  - `crates/doctree-ingest/src/html.rs` (HTML5 DOM extractor using `scraper`)
  - `crates/doctree-ingest/src/markdown.rs` (CommonMark/GFM extractor using `pulldown-cmark`)
  - `crates/doctree-ingest/src/slice.rs` (deterministic Markdown rendering of sections + UTF-8-safe byte-bounded slicing)
  - `crates/doctree-ingest/tests/spec_html_ingest.rs` (real-document proof against `docs/git_backed_requirements_structured_document_architecture_specification.html` + Markdown/Mermaid/SVG fixture tests)
- **Implementation Tasks:**
  1. **Public Data Model (`model.rs`):**
     - `SourceFormat`: `Auto`, `Html`, `Markdown`. Auto-detection checks file extension (`.html`/`.htm` → `Html`, `.md`/`.markdown` → `Markdown`) and falls back to content sniffing (`<!doctype html` / `<html` / leading tag).
     - `ExtractedDocument`:
       - `source_path: String` (POSIX relative display name)
       - `format: SourceFormat` (resolved `Html` or `Markdown`)
       - `title: Option<String>`
       - `source_hash: String` (`sha256:<64-lowercase-hex>` over raw source bytes — exact match with standard SHA-256 of the source file)
       - `stats: ExtractionStats` (`raw_bytes`, `extracted_bytes`, `reduction_pct`, `section_count`, `table_count`, `code_block_count`, `diagram_count`, `image_count`)
       - `sections: Vec<ExtractedSection>`
     - `ExtractedSection`:
       - `section_id: String` (deterministic unique slug, e.g. `"sec-00-preamble"`, `"sec-01-executive-strategy-design-principles"`, deduplicated with `-2`, `-3` suffix if headings repeat)
       - `heading: String`
       - `level: u8` (`0` for preamble, `1..=6` for headings)
       - `excerpt_locator: String` (e.g., `"§01 Executive Strategy & Design Principles"` or `"§02 / Layer Breakdown"`)
       - `approx_bytes: usize`
       - `table_count: usize`, `code_block_count: usize`, `diagram_count: usize`, `image_count: usize`
       - `blocks: Vec<ExtractedBlock>`
       - `rendered_markdown: String` (token-lean normalized Markdown for this section, with embedded locator markers like `<!-- locator: §02 / Table 1 -->` or structured block headers)
     - `ExtractedBlock` (tagged serde enum):
       - `Paragraph { locator, text }`
       - `List { locator, ordered, items: Vec<String> }`
       - `Table { locator, caption: Option<String>, headers: Vec<String>, rows: Vec<Vec<String>> }`
       - `CodeBlock { locator, language: Option<String>, code: String }`
       - `Diagram(DiagramBlock)`
       - `Callout { locator, kind: String, text: String }`
       - `Image { locator, alt: Option<String>, title: Option<String>, src: String }`
     - `DiagramBlock`:
       - `locator: String`
       - `format: DiagramFormat` (`Svg`, `Mermaid`, `Unknown`)
       - `label: Option<String>` (e.g. `aria-label`, `<title>`, or caption)
       - `source: Option<String>` (verbatim Mermaid source for `Mermaid` diagrams; `None` for verbose inline `<svg>` so SVG path noise never bloats AI context!)
       - `extracted_texts: Vec<String>` (ordered unique/sequential text labels extracted from `<svg>` `<text>`/`<tspan>` nodes, or empty for Mermaid where `source` already contains all text)
       - `summary_markdown: String` (compact human/AI-readable representation of the diagram)
       - `raw_bytes_omitted: usize`
  2. **HTML Extractor (`html.rs`):**
     - Parse with `scraper::Html::parse_document`.
     - Extract `<title>` (and fallback to first `<h1>`).
     - Locate primary content root (`<main>`, `<article>`, or `<body>`).
     - **Skip non-content boilerplate subtrees completely:** `<style>`, `<script>`, `<noscript>`, `<template>`, `<nav>`, `<aside>`, `<footer>`, elements with `hidden` attribute or `aria-hidden="true"` (unless an explicit diagram container), and interactive copy/anchor buttons (`<button>`, `.copy-btn`, `.anchor-link` `#` suffixes inside headings).
     - Walk DOM elements in document order:
       - Headings `<h1>`–`<h6>`: clean anchor `#` markers and excess whitespace; start a new `ExtractedSection` maintaining a heading breadcrumb stack so `excerpt_locator` reflects parent section hierarchy (e.g. `§02 System Architecture / Layer Breakdown`).
       - `<p>`: emit `Paragraph` (skip empty).
       - `<ul>`, `<ol>`: emit `List` preserving nested items cleanly as indented text.
       - `<table>`: extract `<caption>`, header cells (`thead th` or first `tr th`), and body rows (`tbody tr` / `tr`), normalizing inner whitespace and emitting `Table`.
       - `<pre>`: detect `<code>` child class (`language-*` / `lang-*`); if `mermaid`, emit `DiagramBlock { format: Mermaid, source: Some(code), ... }`; otherwise emit `CodeBlock` preserving newlines/indentation.
       - `<div class="mermaid">` / `<pre class="mermaid">`: emit `DiagramBlock { format: Mermaid, ... }`.
       - `<svg>`: ignore tiny decorative icons (no `<text>` elements and no meaningful `aria-label`/`<title>`). For meaningful diagrams (has `aria-label`, `<title>`, or `>= 2` `<text>` elements), extract `aria-label`, `<title>`, `<desc>`, and all `<text>` elements (joining `<tspan>` children per `<text>` element cleanly), compute `raw_bytes_omitted = svg_html.len()`, and emit `DiagramBlock { format: Svg, ... }`.
       - `<blockquote>`, `<details>` (capturing `<summary>` + body): emit `Callout`.
       - `<img>`: emit `Image { alt, title, src }`.
       - Generic containers (`<div>`, `<section>`, `<header>`, `<figure>`): recurse into children cleanly without duplicating text already captured by inner blocks! (Important: handle tabbed/hidden panels like interactive schema viewers carefully — extract tab labels/code panels without dropping content or duplicating nested `<div>` text.)
  3. **Markdown Extractor (`markdown.rs`):**
     - Strip leading YAML (`--- ... ---`) or TOML (`+++ ... +++`) frontmatter, extracting `title` if present.
     - Parse with `pulldown-cmark` (`Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS`).
     - Split into `ExtractedSection`s on heading events (`h1`–`h6`) with deterministic `section_id`s and breadcrumb `excerpt_locator`s.
     - Emit `Paragraph`, `List`, `Table`, `CodeBlock`, `Diagram(Mermaid)` (for fenced info strings starting with `mermaid`), `Callout` (blockquotes), and `Image`.
  4. **Deterministic Section Rendering & Slicing (`slice.rs`):**
     - Render each `ExtractedSection` into compact, token-lean Markdown (`rendered_markdown`) with clear block headers (`[Diagram: <label> | locator: ...]`, fenced Mermaid/code blocks, Markdown tables).
     - Compute `ExtractionStats` deterministically (`extracted_bytes` = sum of `rendered_markdown` lengths, `reduction_pct` = `(1.0 - extracted/raw) * 100.0` clamped to `[0.0, 100.0]`).
     - Implement `slice_section(&ExtractedSection, offset: usize, max_bytes: usize) -> SectionSlice` splitting cleanly on UTF-8 character/line boundaries and returning `{ section_id, heading, excerpt_locator, offset, next_offset, total_bytes, truncated, content_markdown }`.
- **Verification & Proof Criteria:**
  - `crates/doctree-ingest/tests/spec_html_ingest.rs` runs `extract_file` on `docs/git_backed_requirements_structured_document_architecture_specification.html` and asserts:
    - `format == SourceFormat::Html` and `source_hash` starts with `"sha256:"` and matches raw file SHA-256.
    - `stats.reduction_pct >= 50.0` (CSS/JS/SVG/HTML boilerplate stripped).
    - Zero `<style>` or `<script>` text leaks into any section's `rendered_markdown`.
    - All 10 numbered sections (`01` through `10`) are present in order with clean headings (no trailing `#` anchor noise).
    - `stats.table_count >= 8`, `stats.code_block_count >= 12`, and `stats.diagram_count == 3`.
    - The 3 SVG diagrams carry `label` matching `End-to-End Architecture Diagram`, `Identity vs Hierarchy and Cross-Cutting Traceability Graph`, and `Semantic Hash and Suspect-Link Propagation Flow`, each with non-empty `extracted_texts` and `source.is_none()`.
  - Unit tests for Markdown ingestion with YAML frontmatter, GFM tables, fenced Rust/TOML blocks, and fenced ```` ```mermaid ```` blocks (verifying Mermaid source is preserved verbatim in `DiagramBlock.source`).
  - Unit tests for `slice_section` UTF-8 boundary safety (including multi-byte Unicode like `§`, `—`, `→`) and exact pagination reconstruction.
  - `cargo test -p doctree-ingest` passes.

---

### WP-4.4: CLI Commands (`doctree ingest extract` & `doctree doc new`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Expose the mechanical extractor and document scaffolding via `doctree-cli` so humans and scripts can run `doctree ingest extract` and `doctree doc new` cleanly.
- **References:** `crates/doctree-cli/src/main.rs`, `crates/doctree-cli/src/commands/init.rs`, `crates/doctree-ingest`, `crates/doctree-core`.
- **Inputs & Preconditions:** WP-4.2 and WP-4.3 complete.
- **Target Artifacts:**
  - `crates/doctree-cli/Cargo.toml` (add `doctree-ingest` workspace path dep)
  - `crates/doctree-cli/src/commands/ingest.rs` (`doctree ingest extract`)
  - `crates/doctree-cli/src/commands/doc.rs` (`doctree doc new`)
  - `crates/doctree-cli/src/commands/mod.rs` & `crates/doctree-cli/src/main.rs`
  - Integration tests in `crates/doctree-cli/tests/wp44_ingest_cli.rs`
- **Implementation Tasks:**
  1. **`doctree ingest extract <file>`:**
     - Flags: `--format <auto|html|markdown>` (default `auto`), `--section <section_id>` (optional single-section output), `--toc` (print section table of contents & stats only), `--out <path>` (write output to file instead of stdout), `--json` (emit structured `ExtractedDocument` / `ExtractedSection` JSON).
     - Does **not** require an active `doctree.toml` workspace so users can inspect any source HTML/Markdown file before initializing a workspace.
  2. **`doctree doc new <slug>`:**
     - Flags: `--prefix <PREFIX>` (required, validated against `^[A-Z][A-Z0-9]{1,5}$`), `--title <TITLE>` (optional, defaults to title-cased slug), `--profile <vision|requirements|architecture|custom>` (optional), `--path <rel-dir>` (optional, defaults to `docs/<slug>`).
     - Validates slug uniqueness (not already in `doctree.toml`), prefix uniqueness across existing documents, and safe relative path (no `..` or absolute path).
     - Updates `doctree.toml` cleanly (adding `[documents.<slug>]` with `path`, `prefix`, and optional `profile`; adding profile-suggested link relations such as `refines`/`refined_by`, `derives_from`/`derived_by`, `justified_by`/`justifies`, `verified_by`/`verifies` only when not already defined in `[links.relations]`).
     - Creates `<path>/doc.toml` and `<path>/outline.toml` (valid empty `nodes = []` outline with proper relative `#:schema` directive) and `<path>/items/` directory.
     - Runs `load_workspace` + `validate_workspace` to guarantee the workspace remains valid after scaffolding.
  3. **Shared helper extraction (important for M5 reuse):**
     - Put pure document-scaffolding logic (validating slug/prefix/path, updating `WorkspaceConfig`, generating `doc.toml` & `outline.toml` TOML strings) in a reusable `doctree_core` helper (e.g. `crates/doctree-core/src/scaffold.rs`) so `WP-5.1`'s `propose_document` MCP tool calls the exact same validated logic without duplicating code!
- **Verification & Proof Criteria:**
  - `doctree ingest extract docs/git_backed_requirements_structured_document_architecture_specification.html --toc --json` outputs valid JSON showing all sections, `source_hash`, and `reduction_pct >= 50`.
  - `doctree doc new vision --prefix VIS --profile vision --title "Product Vision"` in a temp workspace creates valid `doc.toml`, `outline.toml`, updates `doctree.toml`, and passes `doctree validate --strict`.
  - Duplicate slug, duplicate prefix, invalid prefix, or `../escape` paths return clear non-zero CLI errors.
  - `cargo test -p doctree-cli` passes.

---

## 4. Milestone 4 Verification & Exit Gate

### 4.1 Verification Checklist

- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with zero warnings.
- [ ] `cargo test --workspace` passes (including `doctree-ingest` tests on the real 139 KB HTML spec, profile validation tests, rich/Mermaid render tests, and `doctree-cli` tests).
- [ ] `doctree --root examples/vision validate --strict --check-coverage` and `doctree --root examples/vision render --check` pass cleanly.
- [ ] `doctree ingest extract docs/git_backed_requirements_structured_document_architecture_specification.html --toc` succeeds and demonstrates >50% token/byte reduction while preserving all 10 sections, tables, code blocks, and 3 inline SVG diagrams.
- [ ] Markdownlint passes on any modified `.md` files.

### 4.2 Gate Demonstration

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo run -p doctree-cli -- --root examples/vision validate --strict --check-coverage
cargo run -p doctree-cli -- --root examples/vision render --check
cargo run -p doctree-cli -- ingest extract docs/git_backed_requirements_structured_document_architecture_specification.html --toc --json
```

**Expected Output:** All commands exit `0`; `ingest extract --toc --json` prints deterministic `source_hash`, `reduction_pct >= 50`, 10 numbered sections, 8+ tables, 12+ code blocks, and 3 SVG diagrams.

---

## 5. End-of-Milestone Discovery & Next-Milestone Reconciliation Protocol (Mandatory)

Before committing Milestone 4 and advancing to Milestone 5, the Coordinator **MUST** execute:

1. **Create `docs/plan/discovery-m4.md`** (delegated to `Gemini Helium (High)`):
   - Record exact `doctree-ingest` public structs/functions, `section_id` naming rules, actual byte-reduction numbers achieved on `docs/git_backed_requirements_structured_document_architecture_specification.html`, `DocumentProfile` API & `doctree_core::scaffold` helper signatures, and `doctree-render` block/Mermaid filter behavior.
   - Note any `scraper` or `pulldown-cmark` quirks discovered (e.g., interactive tab panels or nested `<details>` handling in the HTML spec).
2. **Reconcile `docs/plan/milestone-5-mcp-ingestion-dogfooding.md`:**
   - If discoveries are mechanical (exact helper paths, struct names, field names), have `Gemini Helium (High)` update `milestone-5-mcp-ingestion-dogfooding.md`.
   - If discoveries alter cross-crate contracts or security invariants, escalate to **`Gemini Neon (High)`** per `docs/plan/coordinator-runbook-ingestion.md`.
3. Run markdownlint on `docs/plan/*.md` and `docs/instructions/repo-common.md`.
4. Commit Milestone 4 (`feat(m4): document profiles, rich mermaid rendering, and doctree-ingest engine`) and proceed immediately to Milestone 5.
