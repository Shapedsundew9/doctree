# Milestone 1 Plan: Workspace Infrastructure, Core Schema & Deterministic Compiler

**Maps to:** `SPEC-REQ-ARCH-001` Phase 1 (Core Schema & Compiler)  
**Target Outcome:** A clean `doctree` Cargo workspace with strict TOML schema parsing, Crockford Base32 ID generation, prefix-sharded storage layout, canonical normative SHA-256 hashing, JSON Schema export + extension validation, full graph/tree validation, deterministic Markdown/HTML compilation, and working CLI commands verified against `examples/vision/`.

---

## 1. Infrastructure & Environment Setup (Must Execute First)

> **No-Workaround Rule:** Complete every item below before starting WP-1.2. If `.devcontainer/Dockerfile` is updated and required tools (`sqlite3`, `jq`, `taplo`) are not present in the running container, **stop and ask the user to rebuild the Dev Container** before continuing.

### 1.1 Dev Container Tooling (One-Time Container Update for M1–M3)

Inspect `.devcontainer/Dockerfile` and verify whether the following tools are installed in the active container:

- `sqlite3` (SQLite CLI for M2 DB inspection & verification)
- `jq` (JSON inspection in CLI & MCP smoke tests for M2/M3)
- `taplo` (TOML schema validator for validating `#:schema` directives in CI & local dev)

**Required Changes:**

1. Update `.devcontainer/Dockerfile` to install `sqlite3`, `libsqlite3-dev`, and `jq` via `apt-get`, and install `taplo-cli` (via `cargo install taplo-cli --locked` or prebuilt binary) so all three milestones share a single clean container image.
2. Verify `.gitignore` includes:
   - `.cache/`
   - `.worktrees/`
3. Verify `tests/post-create.sh` still passes cleanly (`bash tests/post-create.sh`).

**Container Rebuild Gate:**

- Check `which sqlite3 jq taplo`.
- If any are missing in the current container after updating `.devcontainer/Dockerfile`, pause execution per `coordinator-runbook.md` §3.2 / H1 and prompt the user to run **Dev Containers: Rebuild Container**, then resume at WP-1.2.

### 1.2 Cargo Workspace & Repository Hygiene

Replace the `rust-base` / `protoproject` starter layout with the `doctree` Cargo workspace:

- Root `Cargo.toml`:
  - `[workspace]` with `resolver = "2"` and `members = ["crates/doctree-core", "crates/doctree-render", "crates/doctree-cli"]`.
  - `[workspace.package]` with `version = "0.1.0"`, `edition = "2024"`, `rust-version = "1.85"`, `license = "MIT"`.
  - `[workspace.dependencies]` declaring shared crates (no premature M2/M3 deps yet): `serde`, `serde_json`, `toml`, `toml_edit`, `schemars`, `jsonschema`, `sha2`, `unicode-normalization`, `rand`, `regex`, `thiserror`, `minijinja`, `clap`, `tempfile`.
  - Configure `[workspace.lints.clippy]` (e.g., `all = "warn"`, `pedantic = "warn"` with pragmatic allowances if needed, matching `-D warnings` policy).
- Remove template files `src/lib.rs`, `src/main.rs`, and update `tests/cli.rs` (moving integration tests into `crates/doctree-cli/tests/` or workspace-level `tests/`).
- Update `docs/instructions/repo-common.md` so repository layout instructions accurately describe the `doctree` Cargo workspace instead of `rust-base`.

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

    WP11["WP-1.1: Infra, Dockerfile &<br/>Cargo Workspace Bootstrap"]:::tertiary
    REBUILD["Gate: Container Rebuild<br/>(if tools missing)"]:::note
    WP12["WP-1.2: Config Discovery, AST<br/>& Crockford Base32 IDs"]:::primary
    WP13["WP-1.3: Normative Hasher,<br/>Canonical Fmt & Schemas"]:::primary
    WP14["WP-1.4: Workspace Loader &<br/>Integrity Validator"]:::primary
    WP15["WP-1.5: Deterministic Renderer<br/>(doctree-render)"]:::secondary
    WP16["WP-1.6: Core CLI &<br/>examples/vision Fixture"]:::secondary
    GATE["M1 Exit Gate +<br/>Discovery & M2 Update"]:::note

    WP11 --> REBUILD --> WP12
    WP12 --> WP13
    WP12 --> WP14
    WP13 --> WP14
    WP13 --> WP15
    WP14 --> WP16
    WP15 --> WP16
    WP16 --> GATE
```

> **Parallelism Note:** `WP-1.4` and `WP-1.5` can run in parallel once `WP-1.3` lands, since `WP-1.4` touches `crates/doctree-core/src/validate.rs` and `WP-1.5` touches `crates/doctree-render/`.

---

## 3. Work Package Specifications

### WP-1.1: Infrastructure, Devcontainer & Cargo Workspace Bootstrap

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Prepare container tooling, `.gitignore`, workspace `Cargo.toml`, empty crate skeletons (`doctree-core`, `doctree-render`, `doctree-cli`), and updated `docs/instructions/repo-common.md`. No domain logic yet.
- **References:** `SPEC-REQ-ARCH-001` §5, §10; `docs/plan/README.md` §3.
- **Target Artifacts:**
  - `.devcontainer/Dockerfile`
  - `.gitignore`
  - `Cargo.toml`
  - `crates/doctree-core/{Cargo.toml,src/lib.rs}`
  - `crates/doctree-render/{Cargo.toml,src/lib.rs}`
  - `crates/doctree-cli/{Cargo.toml,src/main.rs}`
  - `docs/instructions/repo-common.md`
- **Implementation Tasks:**
  1. Add `sqlite3`, `libsqlite3-dev`, `jq`, and `taplo-cli` to `.devcontainer/Dockerfile`.
  2. Add `.cache/` and `.worktrees/` to `.gitignore`.
  3. Convert root `Cargo.toml` to a Cargo workspace with `doctree-core`, `doctree-render`, and `doctree-cli` (binary name `doctree`). Remove template `src/lib.rs`, `src/main.rs`, and `tests/cli.rs`.
  4. Update `docs/instructions/repo-common.md` to reflect the multi-crate `doctree` workspace layout and `cargo test --workspace`.
  5. Run `cargo check --workspace` and `bash tests/post-create.sh`.
- **Verification & Proof Criteria:**
  - `cargo check --workspace` succeeds with zero warnings.
  - `cargo run -p doctree-cli -- --help` executes cleanly.
  - `bash tests/post-create.sh` passes.
  - Report output of `which sqlite3 jq taplo` so Coordinator can evaluate the Container Rebuild Gate.

---

### WP-1.2: Config Discovery, Strict TOML Data Model & Crockford Base32 IDs

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Implement core domain structs, config discovery (`doctree.toml` + `doc.toml` inheritance), `outline.toml` AST, strict `serde` deserialization (`#[serde(deny_unknown_fields)]`), `BTreeMap`-only collections, lifecycle transition rules, Crockford Base32 ID generation/validation, and shard path resolution.
- **References:** `SPEC-REQ-ARCH-001` §3, §4, §5, §6; `docs/plan/README.md` §5.
- **Inputs & Preconditions:** WP-1.1 complete and container tools verified.
- **Target Artifacts:**
  - `crates/doctree-core/src/error.rs` (structured `DoctreeError` via `thiserror`)
  - `crates/doctree-core/src/config.rs` (`WorkspaceConfig`, `DocConfig`, discovery precedence: CLI `--config`/`--root` → `DOCTREE_CONFIG`/`DOCTREE_ROOT` → upward walk for `doctree.toml`)
  - `crates/doctree-core/src/id.rs` (Crockford Base32 alphabet `0123456789ABCDEFGHJKMNPQRSTVWXYZ`, generator, validator regex `^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{6,12}$` parameterized by configured length, shard path computation for `shard_depth = 0 | 2 | 3`)
  - `crates/doctree-core/src/model.rs` (`Item`, `ItemKind`, `ItemStatus`, `ReviewInfo`, `Authorship`, `Provenance`, `Link`, `Lifecycle`, `Meta`, `ExtMap = BTreeMap<String, toml::Table>` or JSON-backed `BTreeMap<String, serde_json::Value>`, `Outline`, `OutlineNode`, `RenderHint`)
  - `crates/doctree-core/src/lifecycle.rs` (allowed state transitions table matching Spec §3, tombstone detection `split | merged | retired`)
- **Implementation Tasks:**
  1. Implement strict `serde` structs using `#[serde(deny_unknown_fields)]` on every core struct (`WorkspaceConfig`, `DocConfig`, `Outline`, `OutlineNode`, `Item`, `ReviewInfo`, `Authorship`, `Provenance`, `Link`, `Lifecycle`, `Meta`). Use `BTreeMap` everywhere—zero `HashMap`.
  2. Parse `[extensions.<domain>]` including `schema` path and optional `normative_fields: Vec<String>`, plus optional `[[workspace.sources]]` (parsed and preserved for Phase 4).
  3. Implement `discover_root(explicit_config, explicit_root, cwd)` following the exact 3-tier precedence in Spec §6.
  4. Implement `doc.toml` inheritance merging document-local overrides (`prefix`, `allowed_kinds`, `required_links`, `render` templates) onto workspace defaults.
  5. Implement Crockford Base32 ID generation using cryptographically secure randomness (`rand`), format validation, collision-avoiding helper `mint_unique_id(&existing_ids)`, and `item_relative_path(doc_path, id, shard_depth)`.
  6. Implement lifecycle transition validator enforcing Spec §3 state machine and terminal tombstone rules.
- **Verification & Proof Criteria:**
  - Unit tests verifying unknown fields (e.g., `statemnt`, `auther`) fail loudly at parse time.
  - Unit tests verifying all 4 canonical TOML examples + `outline.toml` from Spec §4 deserialize losslessly.
  - Unit tests for Crockford Base32 alphabet exclusions (`I`, `L`, `O`, `U`), shard path calculation (`shard_depth = 0` vs `2`), upward config discovery, and lifecycle transition matrix.
  - `cargo test -p doctree-core` passes.

---

### WP-1.3: Canonical Normative SHA-256 Hasher, Canonical Formatter & JSON Schema Engine

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Implement the 6-step deterministic normative SHA-256 hasher, canonical TOML formatter (`doctree fmt`), `schemars` JSON Schema generation for core files, and `jsonschema` runtime validation for `[ext.*]` domain payloads.
- **References:** `SPEC-REQ-ARCH-001` §3, §4, §9; `docs/plan/README.md` §5.1–5.2.
- **Inputs & Preconditions:** WP-1.2 complete.
- **Target Artifacts:**
  - `crates/doctree-core/src/hash.rs` (`compute_normative_hash(&Item, &WorkspaceConfig) -> String`)
  - `crates/doctree-core/src/format.rs` (`format_item_toml(&Item, Option<&str>) -> String`, `format_outline_toml(&Outline, Option<&str>) -> String`, preserving leading `#:schema` directive, LF-only, sorted `tags`, sorted `[[links]]` by `(relation, target)`, canonical field order)
  - `crates/doctree-core/src/schema.rs` (`export_core_schemas(dir)`, `ExtensionSchemaRegistry` loading & compiling `.doctree/schemas/ext/*.schema.json` via `jsonschema`)
- **Implementation Tasks:**
  1. Implement NFKC + CRLF→LF + per-line trailing whitespace trim + leading/trailing blank line trim normalization.
  2. Build the canonical `BTreeMap` preimage with `"doctree-normative-v1\n"` domain separator covering `kind`, `title`, `statement`, optional `normative_notes`, and any extension fields registered in `config.extensions.<domain>.normative_fields`. Verify excluded fields (`tags`, `meta`, `links`, `authorship`, `rationale`, `provenance`, `review.*`) never change the hash.
  3. Implement deterministic canonical TOML serializer: preserves `#:schema ...` header line on line 1, outputs top-level scalar fields in fixed canonical order, uses multiline basic strings (`"""`) cleanly for multiline `statement`/`rationale`/`notes`, sorts `tags` alphabetically (deduplicated), sorts `[[links]]` by `(relation, target)`, sorts `[meta.labels]` and `[ext.*]` keys via `BTreeMap`, and enforces `\n` (LF) line endings with single trailing newline.
  4. Ensure formatting is strictly idempotent (`fmt(fmt(x)) == fmt(x)`).
  5. Derive `schemars::JsonSchema` on `Item`, `Outline`, and `WorkspaceConfig` and implement `export_core_schemas` producing `core-item.v1.schema.json`, `outline.v1.schema.json`, and `config.v1.schema.json`.
  6. Implement `ExtensionSchemaRegistry` that rejects unregistered `[ext.<domain>]` namespaces and validates registered extension tables against their JSON Schema via `jsonschema`.
- **Verification & Proof Criteria:**
  - Unit tests proving cosmetic edits (whitespace, comments, tag reordering, `rationale` edits, link additions) yield an **identical** `normative_hash`, while changing `kind`, `title`, `statement`, or a normative `[ext.*]` field changes the hash.
  - Unit tests proving Unicode NFC vs NFD / fullwidth NFKC equivalence yields identical hashes.
  - Round-trip & idempotency tests: parse → format → parse → format produces byte-identical output.
  - Extension schema validation tests: valid `hardware`/`verification` tables pass; unregistered domain or invalid field type fails with clear path diagnostics.
  - `cargo test -p doctree-core` passes.

---

### WP-1.4: Workspace Loader & Integrity Validator

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Load all configured documents, outlines, and items from disk (deterministic sorted file traversal), compute outline display numbering (`§1`, `§1.1`, `§3.3`), and run the full validation suite from Spec §9 (checks 1–6).
- **References:** `SPEC-REQ-ARCH-001` §3, §4, §6, §9.
- **Inputs & Preconditions:** WP-1.2 and WP-1.3 complete.
- **Target Artifacts:**
  - `crates/doctree-core/src/workspace.rs` (`LoadedWorkspace`, `LoadedDocument`, `load_workspace(root)`)
  - `crates/doctree-core/src/outline.rs` (outline numbering engine computing `display_num`, `depth`, `sort_order`, and mapping `item_id -> Vec<OutlinePlacement>`)
  - `crates/doctree-core/src/validate.rs` (`ValidationReport`, `Diagnostic`, `Severity`, `validate_workspace(&LoadedWorkspace, &ValidateOptions)`)
- **Implementation Tasks:**
  1. Implement deterministic workspace loader: reads `doctree.toml`, loads each document's optional `doc.toml`, `outline.toml`, and all `*.toml` under `items/` (verifying filename matches `<ID>.toml` and shard directory matches `shard_depth` when configured).
  2. Compute outline display numbers purely from `outline.toml` (e.g., numbered sections `§1`, `§2`, `§2.1`; items within sections `§3.1`, `§3.2`, etc., configurable cleanly via outline node `number = true/false`).
  3. Implement all core validation checks returning structured, deterministically sorted `Diagnostic` items (with file path, item ID, rule code, severity):
     - Schema & strict keys + registered `[ext.*]` JSON Schema validation.
     - Global ID uniqueness across all documents (active items and tombstones).
     - Path/ID consistency (`id` matches filename stem, `doc` matches document slug, prefix matches document `prefix`, shard bucket matches `shard_depth`).
     - Tree integrity: no duplicate `node_id`, no outline cycles, no missing item IDs referenced in `outline.toml`, and (when `validation.reject_orphans = true`) no active items omitted from `outline.toml` (tombstones `split`/`merged`/`retired` are permitted outside the main outline body).
     - Referential integrity: every `[[links]]` target exists; validate `allowed_from` / `allowed_to` relation rules from `doctree.toml`; enforce `validation.forbid_links_to_tombstones`.
     - Acyclic relation check: DFS cycle detection for relations configured with `acyclic = true` (when `validation.reject_cycles = true`).
     - Tombstone metadata integrity: `split` requires non-empty `lifecycle.split_into`; `merged` requires `lifecycle.superseded_by`; `retired` requires `lifecycle.retired_reason`; `deprecated` warns/errors if `superseded_by` missing.
     - Normative hash verification: if `review.normative_hash` is present in TOML and mismatches computed hash, report error (in `--strict` mode) or drift diagnostic.
     - Suspect-link & unratified-item computation (`target_hash != current_target_hash`; `status == active` and `reviewed_hash != normative_hash`).
     - Coverage policy: enforce `validation.require_verification_for` (e.g., every active `invariant` has at least one `verified_by` link or incoming `verifies` inverse link).
- **Verification & Proof Criteria:**
  - Dedicated unit/integration test matrix covering every single failure mode (duplicate ID, orphan active item, cycle in `justified_by`, dangling link target, link to tombstone, invalid `allowed_from`/`allowed_to`, missing verification coverage, suspect link detection, unratified detection, wrong shard bucket).
  - `cargo test -p doctree-core` passes.

---

### WP-1.5: Deterministic Markdown & Standalone HTML Renderer (`doctree-render`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Build the pure, deterministic compiler pass that renders `generated/<doc>.md` and standalone offline `generated/<doc>.html` strictly from `LoadedWorkspace` (`outline.toml` + validated items + `minijinja` templates), with zero volatile metadata.
- **References:** `SPEC-REQ-ARCH-001` §2, §4, §9; `docs/plan/README.md` §5.7.
- **Inputs & Preconditions:** WP-1.2, WP-1.3 (and `outline.rs` numbering from WP-1.4, or coordinate exact `NumberedOutline` struct interface cleanly).
- **Target Artifacts:**
  - `crates/doctree-render/src/lib.rs`
  - `crates/doctree-render/src/context.rs` (deterministic `BTreeMap`-backed template view models, dotted-path resolver e.g. `ext.verification.protocol`)
  - `crates/doctree-render/src/templates/markdown.jinja`
  - `crates/doctree-render/src/templates/html.jinja` (clean, self-contained dark/light-readable offline HTML with embedded CSS and anchor IDs, zero external CDN links)
- **Implementation Tasks:**
  1. Build deterministic render context strictly from `outline.toml` + validated items, breaking any ties by permanent item ID.
  2. Respect item lifecycle render behavior from Spec §3:
     - `draft`: hidden unless `RenderOptions { include_drafts: true }`.
     - `proposed`: rendered with `[Proposed]` badge.
     - `active`: rendered normally with computed display number & permanent ID anchor.
     - `deprecated`: rendered with deprecation notice and `superseded_by` links.
     - `split` / `merged` / `retired`: omitted from main body, collected in a sorted **Tombstone Appendix** at the bottom of the document.
  3. Support `outline.toml` render hints:
     - `style = "bullet_list"` (default/section prose bullets)
     - `style = "table"` with `columns = [...]` resolving both core fields (`title`, `statement`, `id`, `status`) and dotted extension paths (`ext.verification.protocol`, etc.).
  4. Support custom workspace template overrides in `.doctree/templates/` falling back to embedded defaults.
  5. Guarantee zero volatile metadata: no timestamps, hostnames, absolute filesystem paths, or unordered maps anywhere in output.
  6. Implement `render_document` and `render_section_preview` (reusable in M2's MCP `render_preview` tool!).
- **Verification & Proof Criteria:**
  - Determinism test: render twice across different temp directory paths and assert byte-for-byte equality (`md_1 == md_2`, `html_1 == html_2`).
  - Verify rendered HTML has no external `http://`/`https://` asset dependencies and contains valid anchors for item IDs.
  - Verify table rendering extracts `ext.verification.*` columns cleanly and Tombstone Appendix includes `PV-1B5C8D2Q` while omitting it from the body.
  - `cargo test -p doctree-render` passes.

---

### WP-1.6: Core CLI (`doctree`) & Canonical `examples/vision/` Fixture

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Wire up `doctree-cli` commands for Phase 1 and build the canonical `examples/vision/` fixture workspace (modeled on `SPEC-REQ-ARCH-001` §4) with full end-to-end CLI tests.
- **References:** `SPEC-REQ-ARCH-001` §4, §5, §6, §9, §10; `docs/plan/README.md` §5.10.
- **Inputs & Preconditions:** WP-1.4 and WP-1.5 complete.
- **Target Artifacts:**
  - `crates/doctree-cli/src/main.rs` and command modules (`init`, `new`, `fmt`, `validate`, `render`, `schema`)
  - `examples/vision/doctree.toml`
  - `examples/vision/.doctree/schemas/{core-item.v1,outline.v1,config.v1}.schema.json`
  - `examples/vision/.doctree/schemas/ext/{hardware,verification}.schema.json`
  - `examples/vision/docs/vision/{doc.toml,outline.toml}`
  - `examples/vision/docs/vision/items/{1B/PV-1B5C8D2Q.toml,3F/PV-3F9A2K7M.toml,5M/PV-5M8P2R6C.toml,7K/PV-7K2M9P4X.toml,9R/PV-9R4T6W1N.toml}`
  - `examples/vision/generated/{vision.md,vision.html}`
  - `crates/doctree-cli/tests/phase1_e2e.rs`
- **Implementation Tasks:**
  1. Implement global flags `--config <path>`, `--root <path>`, `--doc <slug>`, `--json` (optional machine-readable output for `validate`).
  2. Implement subcommands:
     - `doctree init <dir>`: scaffolds `doctree.toml`, `.doctree/schemas/`, default doc, and `outline.toml`.
     - `doctree schema export [--out <dir>]`: regenerates JSON Schemas from Rust types via `schemars`.
     - `doctree new --doc <slug> --kind <kind> --title <title> --statement <text> --author <author>`: mints unique Crockford Base32 ID, computes normative hash, writes canonically formatted sharded file, optionally appends to an outline section (`--section <node_id>`).
     - `doctree fmt [--check] [--update-hashes]`: formats all item TOML files canonically (in `--check` mode exits non-zero if any file differs; `--update-hashes` recalculates `review.normative_hash` without touching `review.reviewed_hash`).
     - `doctree validate [--strict] [--check-coverage]`: runs full validator and exits non-zero on errors.
     - `doctree render [--check] [--include-drafts] [--targets markdown,html]`: renders into configured `output_dir`; in `--check` mode compares generated bytes against files on disk and exits non-zero on any drift without writing.
  3. Populate `examples/vision/` with all 5 items (using exact real computed SHA-256 normative hashes and valid `target_hash` links so `doctree validate --strict --check-coverage` passes cleanly!), exported JSON Schemas, extension schemas, and committed `generated/vision.{md,html}`.
  4. Validate all `examples/vision/**/*.toml` files against their `#:schema` directives using `taplo check`!
  5. Write comprehensive CLI integration tests (`phase1_e2e.rs`) covering `init`, `new`, `fmt --check`, `validate --strict --check-coverage`, `render --check`, and drift detection.
- **Verification & Proof Criteria:**
  - `cargo test --workspace` passes (including `phase1_e2e.rs`).
  - `taplo check` on `examples/vision/` TOML files passes with zero schema errors.

---

## 4. Milestone 1 Verification & Exit Gate

### 4.1 Verification Checklist

- [ ] Container tools installed and verified (`sqlite3`, `jq`, `taplo`).
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with zero warnings.
- [ ] `cargo test --workspace` passes.
- [ ] `examples/vision/` passes `fmt --check`, `validate --strict --check-coverage`, `render --check`, and `taplo check`.
- [ ] Double-render determinism verified (byte-identical Markdown and HTML).

### 4.2 Gate Demonstration

```bash
cargo run -p doctree-cli -- --root examples/vision fmt --check
cargo run -p doctree-cli -- --root examples/vision validate --strict --check-coverage
cargo run -p doctree-cli -- --root examples/vision render --check
```

**Expected Output:** All three commands exit with status `0` and report zero formatting drift, zero validation/coverage errors, and zero render drift.

---

## 5. End-of-Milestone Discovery & Next-Milestone Update Protocol (Mandatory)

Before committing Milestone 1 and starting Milestone 2, the Coordinator **MUST** execute the following reconciliation step:

1. **Create `docs/plan/discovery-m1.md`** (delegated to `Gemini Helium (High)`):
   - Document exact public types, module paths, and function signatures in `doctree-core` and `doctree-render` that Milestone 2 will consume (`LoadedWorkspace`, `Item`, `Outline`, `NumberedOutline`, `ValidationReport`, `render_section_preview`, `WorkspaceConfig::database`, `WorkspaceConfig::mcp`).
   - Record any `toml_edit`, `schemars`, `jsonschema`, or `minijinja` API nuances or constraints discovered during M1.
   - Note any deviations or refinements to `doctree.toml` or `Item` fields (e.g., how `ext.*` values are stored in memory — `serde_json::Value` vs `toml::Value` — because M2 will serialize them into `item_extensions.payload`).
   - Flag any technical debt or missing helper needed by M2 (e.g., loading an item/outline from in-memory bytes instead of disk paths, which M2's `--ref` / `diff_refs` feature needs!).
2. **Update `docs/plan/milestone-2-read-model-mcp.md`:**
   - **If discoveries are mechanical** (exact struct names, helper function signatures, path updates): have `Gemini Helium (High)` update `milestone-2-read-model-mcp.md` directly.
   - **If discoveries affect cross-crate boundaries, in-memory loading from Git blobs, SQL schema mapping, or `StorageBackend` trait design:** escalate to **`Gemini Neon (High)`** (`coordinator-runbook.md` §5.2) to review `discovery-m1.md` and revise `milestone-2-read-model-mcp.md` (and `docs/plan/README.md` if shared decisions changed).
3. Run markdownlint on `docs/plan/*.md`.
4. Commit Milestone 1 + `docs/plan/discovery-m1.md` + updated `milestone-2-read-model-mcp.md` on `feat/doctree-prototype`, then proceed to Milestone 2.
