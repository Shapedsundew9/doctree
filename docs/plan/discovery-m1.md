# Milestone 1 Discovery Notes (Handoff to Milestone 2)

This document records the exact implementation surfaces, dependency nuances, and operational discoveries from Milestone 1 so Milestone 2 (`doctree-git`, `doctree-store`, `doctree-store-sqlite`, `doctree-cli` index/query/diff commands, and `doctree-mcp`) can build directly on M1 APIs without guesswork.

---

## 1. Exact Crate & Public API Surfaces

All three M1 crates use `#![workspace]` lints (`clippy::all = "warn"`, `clippy::pedantic = "warn"`) and Rust edition `2024` (`rust-version = "1.85"`).

### 1.1 `doctree-core` (`crates/doctree-core/src/`)

Re-exported from `crates/doctree-core/src/lib.rs`:

| Module | Key Public Types & Functions |
| --- | --- |
| `config` | `CONFIG_FILE_NAME`, `DOC_CONFIG_FILE_NAME`, `ENV_CONFIG`, `ENV_ROOT`, `WorkspaceConfig` (includes `.database: DatabaseConfig`, `.mcp: McpConfig`), `DatabaseBackend`, `DatabaseConfig`, `McpConfig`, `DocConfig`, `DocRenderOverrides`, `DocumentEntry`, `EffectiveDocConfig`, `ExtensionConfig`, `HashAlgorithm`, `HashConfig`, `IdConfig`, `IdStrategy`, `LineEndings`, `LinkRelationRule`, `LinksConfig`, `ProjectConfig`, `RenderConfig`, `RenderTarget`, `StorageConfig`, `UnicodeNormalization`, `ValidationConfig`, `WorkspaceFederationConfig`, `WorkspaceSource`, `DiscoveredWorkspace`, `discover_root`, `discover_root_with_env` |
| `error` | `DoctreeError` (`thiserror` enum covering I/O, TOML parse, config discovery/validation, IDs, shard depth, lifecycle transitions, schema JSON/compile/serialize) |
| `model` | `ExtMap = BTreeMap<String, serde_json::Value>`, `Item`, `ItemKind`, `ItemStatus`, `ReviewInfo`, `Authorship`, `Provenance`, `Link`, `Lifecycle`, `Meta`, `Outline`, `OutlineNode`, `OutlineNodeKind`, `RenderHint`, `RenderStyle` |
| `id` | `CROCKFORD_ALPHABET`, `DEFAULT_ID_LENGTH`, `MIN_ID_LENGTH`, `MAX_ID_LENGTH`, `generate_id`, `id_regex`, `is_valid_id_any_length`, `item_relative_path`, `mint_unique_id`, `prefix_of`, `shard_bucket`, `suffix_of`, `validate_id`, `validate_id_length`, `validate_prefix`, `validate_shard_depth` |
| `lifecycle` | `allowed_transitions`, `can_transition`, `is_tombstone`, `validate_transition` |
| `hash` | `NORMATIVE_HASH_DOMAIN`, `NORMATIVE_HASH_PREFIX`, `compute_normative_hash`, `normalize_normative_string`, `normative_preimage` |
| `format` | `extract_schema_directive`, `format_item_toml`, `format_outline_toml` |
| `schema` | `CORE_ITEM_SCHEMA_FILE`, `OUTLINE_SCHEMA_FILE`, `CONFIG_SCHEMA_FILE`, `core_item_schema_json`, `outline_schema_json`, `config_schema_json`, `export_core_schemas`, `ExtensionSchemaRegistry` (`::empty`, `::load`, `::from_schemas`, `::is_registered`, `::registered_domains`), `ExtensionValidationError` |
| `outline` | `NumberedOutline`, `NumberedNode`, `OutlinePlacement`, `compute_numbered_outline` |
| `workspace` | `OUTLINE_FILE_NAME`, `ITEMS_DIR_NAME`, `LoadedWorkspace` (`::from_parts`, `::all_items`, `::loaded_items_by_id`, `::items_by_id`, `::item`, `::document`), `LoadedDocument`, `LoadedItem`, `load_workspace`, `load_workspace_with_config`, `load_item_from_str`, `load_outline_from_str` |
| `validate` | `Severity`, `Diagnostic`, `SuspectLink`, `UnratifiedItem`, `ValidateOptions`, `ValidationReport` (`::has_errors`), `validate_workspace` |

**Important M2 constraints:**

- **`ExtensionSchemaRegistry` and `LoadedWorkspace` implement `Debug` but NOT `Clone`**, because `jsonschema::Validator` is not `Clone`. Pass `&LoadedWorkspace` by reference or wrap in `Arc<LoadedWorkspace>` when sharing across async/parallel tasks in `doctree-mcp` or `doctree-store-sqlite`.
- **`ExtMap = BTreeMap<String, serde_json::Value>`:** Extension payloads are already JSON-backed (with `BTreeMap` object keys under `serde_json`'s default feature set), so M2 can serialize them directly into `item_extensions.payload` with `serde_json::to_string`.
- **In-memory Git-blob seam already exists:** `LoadedWorkspace::from_parts(...)`, `load_item_from_str(...)`, `load_outline_from_str(...)`, and `ExtensionSchemaRegistry::from_schemas(...)` already allow M2's `doctree-git::load_workspace_at_ref` to construct a complete, numbered `LoadedWorkspace` from in-memory Git object blobs with zero disk I/O and no additional loader trait required in `doctree-core`.
- **Zero unordered collections:** `doctree-core` and `doctree-render` contain zero `HashMap` / `HashSet` usages.

### 1.2 `doctree-render` (`crates/doctree-render/src/`)

Re-exported from `crates/doctree-render/src/lib.rs`:

- **Types:** `RenderOptions` (`include_drafts: bool`), `RenderError` (`DocumentNotFound`, `NodeNotFound`, `TemplateIo`, `TemplateCompile`, `TemplateRender`).
- **Functions:** `render_document`, `render_markdown`, `render_html`, `render_section_preview`, `resolve_dotted_path` (from `context`).
- **Context builders & types (`context`):** `DocumentContext`, `ItemContext`, `LifecycleContext`, `LinkContext`, `LinkRefContext`, `SectionContext`, `TableCellContext`, `TableColumnContext`, `TableRowContext`, `TombstoneContext`, `build_document_context`, `build_section_context_doc`.
- **Template constants:** `DEFAULT_MARKDOWN_TEMPLATE`, `DEFAULT_HTML_TEMPLATE`, `WORKSPACE_TEMPLATES_DIR` (`.doctree/templates`).
- `render_section_preview(workspace, doc_slug, node_id, options)` is ready for direct reuse by M2's MCP `render_preview` tool.

### 1.3 `doctree-cli` (`crates/doctree-cli/src/`)

- **Global flags:** `--config <PATH>`, `--root <PATH>`, `--doc <SLUG>`, `--json`.
- **Subcommands:**
  - `init <dir>` (`--name`, `--doc-slug`, `--prefix`)
  - `schema export` (`--out`)
  - `new` (`--kind`, `--title`, `--statement`, `--author`, `--status`, `--section`, `--rationale`, `--notes`, `--tag`)
  - `fmt` (`--check`, `--update-hashes`)
  - `validate` (`--strict`, `--check-coverage`)
  - `render` (`--check`, `--include-drafts`, `--targets`)
- **Command module layout:** `crates/doctree-cli/src/commands/` (`fmt.rs`, `init.rs`, `mod.rs`, `new.rs`, `render.rs`, `schema.rs`, `validate.rs`) — not `cmd/`.

### 1.4 `examples/vision/` Fixture

- Contains 8 TOML files total (`doctree.toml`, `docs/vision/doc.toml`, `docs/vision/outline.toml`, and 5 items under `docs/vision/items/`).
- All 5 items carry real computed SHA-256 `normative_hash` values; `PV-1B5C8D2Q` is a `status = "split"` tombstone.
- `taplo check` passes cleanly across all 8 TOML files against exported `.doctree/schemas/*.schema.json` directives.

---

## 2. Toolchain, Crate Versions & API Nuances

- **Toolchain:** `rustc 1.101.0 (4fe83d837 2026-12-22)` / `cargo 1.101.0 (6b5fa4792 2026-12-16)`. Cargo warns on `cargo::unused_workspace_dependencies`.
- **`toml 1.2.3+spec-1.1.0` + `serde_json::Value`:** Quoted ISO dates (e.g. `"2026-12-30"`) deserialize as `Value::String`. Unquoted TOML datetimes would wrap in `$__toml_private_datetime`, so item/schema date fields should stay quoted ISO strings.
- **`toml_edit` unused:** `doctree-core::format` implemented a pure-Rust canonical TOML emitter and did not need `toml_edit`. The unused `toml_edit` entry was removed from root `Cargo.toml` to keep `cargo check --workspace` warning-free.
- **`rand 0.10.5`:** Uses `rand::fill(&mut random_bytes[..])` (no `thread_rng().fill(...)`).
- **`schemars 1.2.3`:** Uses `schemars::schema_for!(T)` returning `schemars::Schema`.
- **`jsonschema 0.68.0`:** Uses `jsonschema::validator_for(&schema_value)`. Note that default features transitively pull in `reqwest`, `tokio`, `tokio-rustls`, and `aws-lc-sys` — a candidate for `default-features = false` later if compile time or dependency weight becomes an issue (M2 already introduces `tokio` via `rmcp`).
- **`minijinja 3.1.0`:**
  - `serde` feature is enabled locally in `crates/doctree-render/Cargo.toml` (`minijinja = { workspace = true, features = ["serde"] }`).
  - Pass contexts with `minijinja::value::Serde(ctx)` rather than `Value::from_serialize`.
  - Configure block trimming with `minijinja::syntax::SyntaxConfig`.
  - `AutoEscape` is not `Copy`.

---

## 3. Dev Container Note

- `.devcontainer/Dockerfile` ran `RUN cargo install taplo-cli --locked` as `root`, leaving `/usr/local/cargo/registry` non-group-writable for the `vscode` user.
- Workaround used during M1: `CARGO_HOME="$HOME/.cargo"`.
- Fixed in `.devcontainer/Dockerfile` after M1 by granting group write permissions on `/usr/local/cargo/registry` (and `/usr/local/cargo/git` if present) so the next container rebuild is clean without needing `CARGO_HOME` overrides.
