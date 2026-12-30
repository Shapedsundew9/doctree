# Milestone 4 Discovery Notes (Document Profiles, Rich Rendering & `doctree-ingest`)

This document records the exact public APIs, extraction metrics, parser quirks, rendering filter behavior, scaffolding signatures, CLI flags, and environment notes at the completion of Milestone 4.

---

## 1. `doctree-ingest` Public API (`crates/doctree-ingest`)

All types and functions below are re-exported at the `doctree_ingest` crate root (`crates/doctree-ingest/src/lib.rs`).

### 1.1 Entry-Point Functions

| Function | Exact Signature | Notes |
| --- | --- | --- |
| `extract_file` | `pub fn extract_file(path: &Path, format: SourceFormat) -> Result<ExtractedDocument, IngestError>` | Reads raw bytes, computes canonical `source_hash`, decodes strict UTF-8, delegates to `extract_str`. |
| `extract_str` | `pub fn extract_str(source_path: &str, content: &str, format: SourceFormat) -> ExtractedDocument` | In-memory extraction; resolves `SourceFormat::Auto` via `resolve_format`. |
| `resolve_format` | `pub fn resolve_format(source_path: &str, content: &str, requested: SourceFormat) -> SourceFormat` | Checks explicit override, then extension (`.html`/`.htm`, `.md`/`.markdown`/`.mdown`/`.mkd`), then sniffs first 512 bytes (char-boundary-safe) for HTML tags. |
| `slice_section` | `pub fn slice_section(section: &ExtractedSection, offset: usize, max_bytes: usize) -> SectionSlice` | UTF-8-safe and newline-preferring pagination over `section.rendered_markdown`; looping `offset = next_offset` reconstructs the section byte-for-byte. |
| `sha256_prefixed` | `pub fn sha256_prefixed(bytes: &[u8]) -> String` | Returns `sha256:<64-lowercase-hex>` over raw bytes. |

### 1.2 Error & Enum Types

- `IngestError` (`thiserror::Error`):
  - `Io { path: String, #[source] source: std::io::Error }`
  - `InvalidUtf8 { path: String, #[source] source: std::string::FromUtf8Error }`
- `SourceFormat` (`#[serde(rename_all = "snake_case")]`, `Default = Auto`, `as_str()`, `Display`, `FromStr`):
  - `Auto`, `Html`, `Markdown` (`FromStr` also accepts `"htm"` and `"md"`).
- `DiagramFormat` (`#[serde(rename_all = "snake_case")]`, `as_str()`, `Display`):
  - `Svg`, `Mermaid`, `Unknown`.

### 1.3 IR Structs & Tagged Block Enum

- `ExtractedDocument`:
  - Fields: `source_path: String`, `format: SourceFormat`, `title: Option<String>`, `source_hash: String`, `stats: ExtractionStats`, `sections: Vec<ExtractedSection>`
  - Methods: `pub fn section_summaries(&self) -> Vec<SectionSummary>`, `pub fn find_section(&self, section_id: &str) -> Option<&ExtractedSection>`
- `ExtractionStats`:
  - Fields: `raw_bytes: usize`, `extracted_bytes: usize`, `reduction_pct: f64`, `section_count: usize`, `table_count: usize`, `code_block_count: usize`, `diagram_count: usize`, `image_count: usize`
- `ExtractedSection`:
  - Fields: `section_id: String`, `heading: String`, `level: u8`, `excerpt_locator: String`, `approx_bytes: usize`, `table_count: usize`, `code_block_count: usize`, `diagram_count: usize`, `image_count: usize`, `blocks: Vec<ExtractedBlock>`, `rendered_markdown: String`
  - Method: `pub fn summary(&self) -> SectionSummary`
- `SectionSummary`:
  - Fields: `section_id: String`, `heading: String`, `level: u8`, `excerpt_locator: String`, `approx_bytes: usize`, `table_count: usize`, `code_block_count: usize`, `diagram_count: usize`, `image_count: usize`
- `ExtractedBlock` (`#[serde(tag = "type", rename_all = "snake_case")]`):
  - `Paragraph { locator: String, text: String }`
  - `List { locator: String, ordered: bool, items: Vec<String> }`
  - `Table { locator: String, caption: Option<String>, headers: Vec<String>, rows: Vec<Vec<String>> }`
  - `CodeBlock { locator: String, language: Option<String>, code: String }`
  - `Diagram(DiagramBlock)`
  - `Callout { locator: String, kind: String, text: String }`
  - `Image { locator: String, alt: Option<String>, title: Option<String>, src: String }`
- `DiagramBlock`:
  - Fields: `locator: String`, `format: DiagramFormat`, `label: Option<String>`, `source: Option<String>`, `extracted_texts: Vec<String>`, `summary_markdown: String`, `raw_bytes_omitted: usize`
- `SectionSlice`:
  - Fields: `section_id: String`, `heading: String`, `excerpt_locator: String`, `offset: usize`, `next_offset: Option<usize>`, `total_bytes: usize`, `truncated: bool`, `content_markdown: String`

> **Note:** `SectionSlice` does not duplicate `source_path`, `source_hash`, `table_count`, `code_block_count`, or `diagrams`. Callers such as `read_source_section` in `doctree-mcp` read those from `ExtractedDocument` and `ExtractedSection` (filtering `ExtractedBlock::Diagram`).

---

## 2. Real-World Spec Extraction Metrics

Measured by `crates/doctree-ingest/tests/spec_html_ingest.rs` on `docs/git_backed_requirements_structured_document_architecture_specification.html`:

| Metric | Value |
| --- | --- |
| `format` | `SourceFormat::Html` |
| `title` | `Git-Backed Requirements & Structured Document Architecture Specification (v1.0.0-draft)` |
| `source_hash` | `sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec` |
| `raw_bytes` | `140025` |
| `extracted_bytes` | `41669` |
| `reduction_pct` | `70.24%` |
| `section_count` | `35` (1 preamble + 1 `h1` + all 10 numbered `h2` `01`–`10` + 23 nested `h3`/`h4`) |
| `table_count` | `8` |
| `code_block_count` | `12` |
| `diagram_count` | `3` (inline SVG diagrams; `source == None`, non-empty `extracted_texts`, `raw_bytes_omitted > 1000`) |
| `image_count` | `0` |

Extracted SVG diagram labels (in document order):

1. `End-to-End Architecture Diagram`
2. `Identity vs Hierarchy and Cross-Cutting Traceability Graph`
3. `Semantic Hash and Suspect-Link Propagation Flow`

---

## 3. `section_id`, `excerpt_locator` Rules & Parser Quirks

### 3.1 `section_id` and `excerpt_locator` Naming Rules (`crates/doctree-ingest/src/slice.rs`)

- **Preamble:** Always `sec-00-preamble` (`level = 0`, `excerpt_locator = "§00 Preamble"`), dropped if empty when real sections exist.
- **Heading cleaning:** `clean_heading` collapses whitespace and strips trailing `#` and `¶` anchor markers.
- **Slugification:** Lowercase ASCII alphanumeric tokens separated by `-`, capped at `MAX_SLUG_LEN = 64` bytes with trailing `-` stripped.
- **Section ID allocation:**
  - Heading starts with a section number (e.g. `01 Executive...`): `sec-{slug}`.
  - Unnumbered heading nested under a numbered ancestor: `sec-{parent_num_slug}-{slug}` (e.g. `sec-10-4-phase-delivery-roadmap`).
  - Unnumbered heading with no numbered ancestor: `sec-{seq:02}-{slug}` (or `sec-{seq:02}` if slug is empty).
  - Duplicate collisions append `-2`, `-3`, etc.
- **Excerpt locators:**
  - Numbered heading: `§{heading}`.
  - Nested unnumbered heading under a numbered ancestor: `§{numbered_ancestor} / ... / {heading}`.
  - Unnumbered root heading: `{heading}`.
  - Block-level locators append `/ Table {n}`, `/ Code {n}`, `/ Diagram {n}`, or `/ Image {n}` (1-indexed per section).

### 3.2 `scraper 0.29.0` (`default-features = false, features = ["deterministic"]`) Quirks

- **CSS `.active` tabs & toggle panels preserved:** The spec HTML hides inactive panels purely via CSS (`.tab-panel, .toggle-panel { display: none; }`) rather than the HTML `hidden` attribute. Because `doctree-ingest` skips `hidden` attributes and `role="tablist"` chrome without evaluating CSS, all 5 `§04` code tabs (`tab-problem`, `tab-invariant`, `tab-dod`, `tab-tombstone`, `tab-outline`) and both `§05` folder trees (`layout-flat`, `layout-sharded`) are preserved cleanly.
- **`.code-block` / `.code-header` extraction:** Code wrappers use `<div class="code-block">` with `<div class="code-header">` containing a `.lang-tag` span. `handle_code_block_wrapper` extracts the language hint via `normalize_lang_hint` (splitting on `·`, `|`, `-`, `,`) and delegates to `handle_pre`; standalone `.code-header` and `.tab-bar` divs are skipped so header chrome does not leak into prose.
- **`<details class="spec-details">` recursion:** `handle_details` emits `<summary>` as a `Callout { kind: "details", ... }` and recursively walks all remaining child elements so nested tables/code blocks inside expandable sections are preserved.
- **Inline `<code>` in headings:** `collect_inline_into` wraps non-nested inline `<code>` elements in backticks even inside headings (producing e.g. ``§06 Configuration & Discovery (`spec.toml`)``) while skipping heading `<svg>` icons and `#`/`¶` anchor links.
- **`4-Phase` dash handling:** `split_leading_section_number` requires a separator after the number (`' '`, `'\t'`, `':'`, `" - "`, `"- "`, `'—'`, `'–'`), preventing hyphenated words like `4-Phase` from being misparsed as section number `4`. `4-Phase Delivery Roadmap` therefore nests under `§10` as `sec-10-4-phase-delivery-roadmap` with locator `§10 Rust Implementation Blueprint & Phased Roadmap / 4-Phase Delivery Roadmap`.

### 3.3 `pulldown-cmark 0.13.6` (`default-features = false`) Quirks

- Enabled options: `Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS`.
- Leading YAML (`---`) or TOML (`+++`) frontmatter (with optional UTF-8 BOM) is stripped manually before parsing, extracting `title` if present.
- `Event::Html`, `Event::InlineHtml`, `Event::Rule`, `Event::FootnoteReference`, `Event::InlineMath`, and `Event::DisplayMath` are ignored.
- Task-list markers emit `[x]` or `[ ]` text inline; nested lists flatten into the parent list with 2-space indentation.
- Fenced code blocks whose info string's first whitespace-delimited token is `mermaid` (case-insensitive) emit `DiagramBlock { format: DiagramFormat::Mermaid, source: Some(code), ... }`; all others emit `ExtractedBlock::CodeBlock`.

---

## 4. Document Profiles (`doctree-core`) & Rich Rendering (`doctree-render`)

### 4.1 Profile APIs (`crates/doctree-core/src/config.rs`, re-exported at `doctree_core::*`)

- `DocumentProfile` (`#[serde(rename_all = "snake_case")]`, `as_str()`, `Display`, `FromStr`, `JsonSchema`):
  - `Vision`, `Requirements`, `Architecture`, `Custom`.
- `ProfileDefaults`:
  - Fields: `description: &'static str`, `allowed_kinds: Option<Vec<ItemKind>>`, `require_verification_for: Option<Vec<ItemKind>>`, `suggested_relations: BTreeMap<String, LinkRelationRule>`.
  - `DocumentProfile::defaults(self) -> ProfileDefaults`:
    - `Vision`: `allowed_kinds = [Problem, Goal, Principle, Constraint, Rationale, Decision, Note]`, `require_verification_for = []`, `suggested_relations = {refines/refined_by, derives_from/derived_by, justified_by/justifies}`.
    - `Requirements`: `allowed_kinds = [Requirement, Invariant, Constraint, Verification, Rationale, Note]`, `require_verification_for = [Invariant, Requirement]`, `suggested_relations = {refines/refined_by, derives_from/derived_by, justified_by/justifies, verified_by/verifies}`.
    - `Architecture`: all 10 `ItemKind` variants allowed, `require_verification_for = [Invariant]`, `suggested_relations = {refines/refined_by, derives_from/derived_by, justified_by/justifies, verified_by/verifies}`.
    - `Custom`: `allowed_kinds = None`, `require_verification_for = None`, empty `suggested_relations`.
- `DocumentEntry`: added `#[serde(default, skip_serializing_if = "Option::is_none")] pub profile: Option<DocumentProfile>`.
- `DocConfig`: added `profile: Option<DocumentProfile>` and `require_verification_for: Option<Vec<ItemKind>>` (both `#[serde(default, skip_serializing_if = "Option::is_none")]`).
- `EffectiveDocConfig`: added `pub profile: Option<DocumentProfile>` and `pub require_verification_for: Vec<ItemKind>`.
  - Resolution order in `WorkspaceConfig::effective_doc_config`:
    - `profile`: `doc.toml` overrides `doctree.toml` (`None` if unset in both).
    - `allowed_kinds`: explicit `doc.toml` overrides profile default (ignored for `Custom`), else `None`.
    - `require_verification_for`: explicit `doc.toml` overrides profile default (ignored for `Custom`), else workspace `[validation].require_verification_for`.
- Coverage validation (`crates/doctree-core/src/validate.rs`): `check_verification_coverage` now checks each document against `doc.config.require_verification_for`.
- Embedded and example `config.v1.schema.json` (`examples/vision/.doctree/schemas/config.v1.schema.json`) were regenerated to include `profile` and `require_verification_for`.

### 4.2 Rich / Mermaid Filters (`crates/doctree-render/src/lib.rs`)

- `md_block(value: &str, indent: Option<usize>) -> String`:
  - Single-paragraph prose with no fenced blocks (` ``` ` / `~~~`) collapses identically to `md_inline`, preserving **zero-drift** compatibility with `examples/vision/generated/vision.md`.
  - Multi-paragraph text or fenced code/Mermaid blocks preserve line breaks indented by `indent.unwrap_or(2)` spaces (`markdown.jinja` calls `md_block` for `statement` and `md_block(4)` for `normative_notes` and `notes`).
  - A block starting immediately with a fence emits a leading `\n\n` so CommonMark parses it as a valid child block of the list item.
- `html_rich(value: &str) -> minijinja::Value`:
  - Splits prose and fenced code/Mermaid blocks via `parse_rich_segments` (` ``` ` and `~~~` fences with length >= 3).
  - Strictly escapes `&` -> `&amp;`, `<` -> `&lt;`, `>` -> `&gt;`, `"` -> `&quot;`, `'` -> `&#x27;`, and `/` -> `&#x2f;` in all prose and code content before calling `Value::from_safe_string`.
  - Sanitizes fence info strings to ASCII `[a-z0-9_-]` via `sanitize_code_lang`.
  - Single-paragraph prose returns bare escaped text (no `<p>` wrapper).
  - Multi-paragraph prose wraps each paragraph in `<p>...</p>`.
  - Fenced `mermaid` blocks render as `<figure class="diagram-block" data-diagram="mermaid"><figcaption>Mermaid Diagram</figcaption><pre class="code-block"><code class="language-mermaid">...</code></pre></figure>`.
  - Other fenced blocks render as `<pre class="code-block"><code class="language-{lang}">...</code></pre>` (or without `class` if no language).
- Template wrapper change in `crates/doctree-render/src/templates/html.jinja`:
  - `statement`, `normative_notes`, and `notes` now use `<div class="item-statement">` / `<div class="item-meta">` wrappers instead of `<p>` so nested `<p>`, `<pre>`, and `<figure>` elements stay valid HTML5.
  - Added `.code-block` and `.diagram-block` CSS rules. As a result, `examples/vision/generated/vision.html` was re-rendered cleanly, while `examples/vision/generated/vision.md` remained byte-identical (zero drift).

---

## 5. `doctree_core::scaffold` API & New CLI Commands

### 5.1 Shared Scaffolding Helper (`crates/doctree-core/src/scaffold.rs`, re-exported at `doctree_core::*`)

- `NewDocumentRequest`: `{ slug: String, prefix: String, title: Option<String>, profile: Option<DocumentProfile>, path: Option<String> }`
- `DocumentScaffoldPlan`: `{ slug: String, prefix: String, title: String, profile: Option<DocumentProfile>, rel_path: String, updated_config_toml: String, doc_toml: String, outline_toml: String, doc_toml_path: String, outline_toml_path: String, items_dir_path: String, added_relations: Vec<String> }`
- `pub fn plan_document_scaffold(raw_config_toml: &str, request: &NewDocumentRequest) -> Result<DocumentScaffoldPlan, DoctreeError>`
  - Validates slug/prefix/path safety and uniqueness against existing `[documents]`, defaults `path` to `docs/<slug>` and `title` to `title_case_slug(&slug)`, appends only missing profile-suggested `[links.relations.<name>]` entries, preserves comments / `#:schema` / `[mcp]` / `[validation]` / existing documents & relations, and re-parses generated TOML in memory (zero disk I/O).
- `pub fn validate_document_slug(slug: &str) -> Result<(), DoctreeError>` (`^[a-z0-9][a-z0-9_-]{0,63}$`)
- `pub fn normalize_relative_doc_path(raw: &str) -> Result<String, DoctreeError>` (rejects empty, null bytes, absolute paths, Windows drive prefixes, `..`, and reserved `.git`/`.doctree`/`.worktrees`/`.cache` roots)
- `pub fn title_case_slug(slug: &str) -> String`

### 5.2 CLI Subcommands (`crates/doctree-cli`)

- `doctree ingest extract <file>` (does **not** require an active `doctree.toml`):
  - `--format <auto|html|markdown>` (default `auto`)
  - `--section <section_id>` (mutually exclusive with `--toc`)
  - `--toc` (table of contents + `source_hash` + stats only)
  - `--out <PATH>` (write to file instead of stdout)
  - Global `--json` emits `ExtractedDocument`, `ExtractedSection`, or TOC payload JSON.
- `doctree doc new <slug>`:
  - `--prefix <PREFIX>` (required, `^[A-Z][A-Z0-9]{1,5}$`)
  - `--title <TITLE>` (optional)
  - `--profile <vision|requirements|architecture|custom>` (optional)
  - `--path <rel-dir>` (optional, defaults to `docs/<slug>`)
  - Checks symlink/root confinement on destination, refuses to overwrite existing `doc.toml` or `outline.toml`, writes files and updates `doctree.toml`, then runs `load_workspace_with_config` + `validate_workspace`.
- **`docs/user-guide.html` drift tests:** Both `crates/doctree-cli/tests/user_guide_drift.rs` and `crates/doctree-mcp/tests/user_guide_drift.rs` enforce that `docs/user-guide.html` matches live CLI subcommands (`data-cli-cmd`) and live MCP tool routers. `docs/user-guide.html` was updated with `doc` and `ingest` rows in M4; Milestone 5 must update the MCP tool rows when registering new read/write tools.

---

## 6. Environment Note

- `CARGO_HOME=/usr/local/cargo` is writable in the current dev container, so crates resolve and compile cleanly without `CARGO_HOME="$HOME/.cargo"` or a container rebuild.
