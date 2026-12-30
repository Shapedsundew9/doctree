# Milestone 5 Discovery Notes (Ingestion MCP Surface, Layered AI Guidance & Live Dogfooding)

This document records the final `doctree-mcp` inventory, path-confinement and pagination contracts, `propose_document` / `propose_batch` semantics, `rmcp 3.17.1` prompt/resource handler notes, live dogfooding ingestion metrics for `spec/architecture/`, and follow-up quirks and milestone ideas at the completion of Milestone 5.

---

## 1. Final `doctree-mcp` Inventory

### 1.1 Read Tools (14 total — registered in both `--read-only` and read-write modes)

| Group | Tools | Source |
| --- | --- | --- |
| Prototype query, graph & render (12) | `get_item`, `get_subtree`, `get_outline`, `search_items`, `trace_upstream`, `trace_downstream`, `impact_analysis`, `list_suspect_links`, `coverage_report`, `diff_refs`, `get_provenance`, `render_preview` | `crates/doctree-mcp/src/tools/read.rs` |
| Source extraction (2, new in M5) | `prepare_source_document`, `read_source_section` | `crates/doctree-mcp/src/tools/ingest.rs` |

### 1.2 Write Tools (9 total — registered only when `!effective_read_only`)

| Group | Tools | Source |
| --- | --- | --- |
| Prototype worktree writes (7) | `propose_new_item` (upgraded in M5 with `normative_notes`, `provenance`, and `status: AgentItemStatus`), `propose_item_edit`, `propose_link`, `remove_link`, `propose_deprecate_or_split`, `propose_outline_reorder`, `validate_worktree` | `crates/doctree-mcp/src/tools/write.rs` |
| Document & batch ingestion (2, new in M5) | `propose_document`, `propose_batch` | `crates/doctree-mcp/src/tools/write.rs` |

### 1.3 Prompts (2)

Registered via `crates/doctree-mcp/src/prompts.rs`:

- `ingest_document` (`source_path` required; `doc_slug?`, `profile?`) — embeds live workspace overview, optional profile guidance (`vision`, `requirements`, or `architecture`), `UNTRUSTED_DATA_NOTICE`, and the step-by-step tool sequence.
- `decompose_vision` (`source_doc` required, `target_doc` required; `section_node_id?`) — guides interactive decomposition of high-level `vision` items into downstream EARS `requirements` items linked via `refines` or `derives_from`.

### 1.4 Resources (5)

Registered via `crates/doctree-mcp/src/resources.rs` (all `text/markdown`):

| URI | Mode | Purpose |
| --- | --- | --- |
| `doctree://workspace/overview` | Dynamic | Live `WorkspaceConfig` summary (documents, prefixes, profiles, allowed kinds, link relations, extensions, validation policy) plus optional per-document `doc.toml` overrides. |
| `doctree://guidance/ingestion` | Embedded | Plan-first ingestion playbook, `[[provenance]]` contract, diagram/table extraction rules, and safety boundaries. |
| `doctree://guidance/profile/vision` | Embedded | Guidance for softer strategy/vision docs (`problem`, `goal`, `principle`, `constraint`, `rationale`, `decision`, `note`) without forcing EARS phrasing. |
| `doctree://guidance/profile/requirements` | Embedded | Crisp EARS patterns (ubiquitous, event-driven, state-driven, optional feature, unwanted behavior), atomicity, and `verified_by` pairing. |
| `doctree://guidance/profile/architecture` | Embedded | Architecture spec rules for `decision`, `invariant`, `constraint`, `principle`, `requirement`, `rationale`, `verification`, and Mermaid `note` items. |

### 1.5 Capabilities & Mode-Aware `ServerInfo.instructions`

In `crates/doctree-mcp/src/server.rs` (`ServerHandler::get_info`):

- `ServerCapabilities` enables `tools`, `prompts`, and `resources`:
  `ServerCapabilities::builder().enable_tools().enable_prompts().enable_resources().build()`.
- `instructions` is mode-aware (`read-only` vs `read-write`), embeds the workspace root path and `UNTRUSTED_DATA_NOTICE`, directs callers to `doctree://workspace/overview` and `prepare_source_document` before proposing writes, and adjusts step 9:
  - In `read-only` mode: notes that write tools are disabled and instructs the agent to output proposed plans or CLI commands for human application.
  - In `read-write` mode: notes that all writes execute inside isolated Git worktrees (`doctree-agent/<session_id>`) and forbids modifying ratification fields.

---

## 2. Source Path Confinement & Envelope-Aware Pagination (`tools/ingest.rs`)

### 2.1 `resolve_workspace_source_path` Security Confinement

`crates/doctree-mcp/src/tools/ingest.rs` enforces strict workspace confinement on every `prepare_source_document` and `read_source_section` call:

- `MAX_SOURCE_BYTES = 16 * 1024 * 1024` (16 MiB raw input ceiling).
- Rejects empty / whitespace-only paths, null bytes (`\0`), leading `/` or `\`, Windows drive prefixes (`C:...`), and `..` traversal components.
- Canonicalizes both `workspace_root` and the joined target path and requires `canonical_target.starts_with(&canonical_root)` via `strip_prefix`, blocking symlink escapes outside the workspace.
- Blocks internal metadata directories (`FORBIDDEN_INTERNAL_DIRS = &[".git", ".cache", ".worktrees"]`) both logically in `parse_safe_relative_segments` and again on the canonicalized relative path (blocking symlinks pointing into internal directories).
- Rejects non-regular files (e.g. directories) and files exceeding `MAX_SOURCE_BYTES` with `McpServerError::InvalidInput`.
- Always returns the normalized workspace-relative POSIX path (`doc.source_path = normalized_rel`) rather than exposing the absolute host path.

### 2.2 Envelope-Aware Binary-Search Pagination

In `build_section_envelope`:

- Measures JSON envelope framing overhead with full diagram metadata first via `wrap_envelope(..., usize::MAX, None)`. If diagram metadata alone exceeds `max_response_bytes`, diagram details are omitted and `"diagrams_omitted": true` is added so pagination can still proceed.
- Reserves `FRAMING_DIGIT_HEADROOM = 16` bytes for numeric width growth of `bytes_returned` / `next_offset`, then clamps the slice budget to `min(requested_max_bytes, available_budget)`.
- Because JSON escaping (quotes, backslashes, newlines, control chars) can expand raw Markdown bytes up to 6× inside JSON, if the initial `slice_section` envelope exceeds `max_response_bytes`, `build_section_envelope` binary-searches the largest raw byte budget in `[0, initial_slice.content_markdown.len() - 1]` whose serialized envelope fits strictly within `max_response_bytes`.
- `ensure_progress_if_capped` guards against zero-progress loops (`truncated && content_markdown.is_empty() && next_offset == Some(offset)`), returning `McpServerError::InvalidInput` if `max_bytes` / `max_response_bytes` is too small to emit even a single UTF-8 character.

---

## 3. `propose_document` and `propose_batch` Contracts

### 3.1 Shared Guardrails (`tools/guard.rs`)

- **`AgentItemStatus`**: strictly `{ Draft, Proposed }` (default `Proposed`). `active`, `deprecated`, `split`, `merged`, and `retired` are rejected at deserialization and never permitted during item creation.
- **Provenance validation** (`validate_provenance_entries`): requires non-empty `source_type` and `ref`; when `source_hash` is provided, requires `^sha256:[0-9a-f]{64}$`.
- **Ratification fields**: newly created items leave `review.reviewed_hash`, `review.ratified_by`, and `review.ratified_at` strictly `None`, and links leave `target_hash`, `reviewed_by`, and `reviewed_at` strictly `None`.
- **`source_system`**: stamped to `Some("mcp")` on every item created by `propose_new_item` and `propose_batch`.
- **Scaffold security policy** (`verify_scaffold_preserves_security_policy`): `propose_document` verifies that `[mcp]`, `[validation]`, existing `[documents.*]`, and existing `[links.relations.*]` entries are completely unchanged before writing.

### 3.2 `propose_document` & `outline.toml` Canonicalization Quirk

- Calls `doctree_core::scaffold::plan_document_scaffold` inside the isolated agent worktree, refusing to overwrite existing files.
- **Canonicalization quirk:** `doctree_core::scaffold::build_empty_outline_toml` emits an explicit `nodes = []` line (`crates/doctree-core/src/scaffold.rs`), whereas `format_outline_toml` omits empty `nodes`. To pass pre-commit canonical formatting checks, `propose_document` (`crates/doctree-mcp/src/tools/write.rs`) reloads the scaffolded `outline.toml` and re-formats it with `format_outline_toml` before writing it to the worktree.
- On failure (or `dry_run == true`), rolls back the worktree via `manager.reset_session(&session)`.

### 3.3 `propose_batch` Semantics

- **Item limit:** `MAX_BATCH_ITEMS = 100` items per call.
- **Empty `items` allowed:** `items: []` is permitted for outline-only or link-only batches; the batch is rejected only when `items`, `outline_nodes`, and `links` are all empty.
- **`$temp_id` alias rules** (`validate_temp_id` / `resolve_batch_ref`):
  - Must start with `$`.
  - Suffix after `$` must be 1–64 characters containing only ASCII letters, digits, `_`, or `-` (`^\$[a-zA-Z0-9_-]{1,64}$`).
  - Must be unique within the batch; duplicate or unknown `$temp_id` references fail before commit.
  - Resolved via `id_map` (`temp_id -> minted Crockford Base32 ID`) for both `outline_nodes` item placement and `links` (`src` / `dst`).
- **Combined-graph validation:** Validates outline updates and all links (including `allowed_from`, `allowed_to`, `forbid_links_to_tombstones`, and `rule.acyclic` via `creates_cycle_in_map`) against the combined graph of existing workspace items/edges plus all newly minted batch items/edges.
- **Commit message trailer sanitization** (`sanitize_batch_commit_message`): replaces `\n`, `\r`, and `\t` with spaces, strips all control characters, collapses whitespace, and ensures a `spec(mcp):` prefix (falling back to `spec(mcp): propose batch of <N> item(s) in <doc_slug>` when empty or omitted).
- **Atomic rollback:** Runs pre-commit validation (`strict: true, check_coverage: false`, ephemeral SQLite build, render check, canonical formatting check). Any failure — or `dry_run == true` — triggers `manager.reset_session(&session)` so zero partial or untracked state remains in the worktree.

---

## 4. `rmcp 3.17.1` Prompt & Resource Handler Discoveries

- **`ServerHandler` return types:** With `rmcp 3.17.1`, `get_prompt` returns `Result<GetPromptResponse, ErrorData>` and `read_resource` returns `Result<ReadResourceResponse, ErrorData>`, converting from `GetPromptResult` / `ReadResourceResult` via `.into()` (`crates/doctree-mcp/src/server.rs`).
- **Pagination cursors:** Both `list_prompts` and `list_resources` reject non-`None` `cursor` values with `ErrorData::invalid_params`.
- **Unknown resource error codes:** `read_resource` returns `ErrorData::resource_not_found` (`-32002`) with `available_uris` in error data (`crates/doctree-mcp/src/resources.rs`). As noted in `read_resource`, `rmcp 3.17` documents that the server layer may upgrade `-32002` to `INVALID_PARAMS` (`-32602`) on some protocol paths; callers and protocol tests should handle either code gracefully when checking unknown URIs.

---

## 5. Live Dogfooding Ingestion Metrics (`spec/architecture/`)

The repository's own architecture specification (`spec/architecture/`) was ingested live through `doctree-mcp` session `dogfood-arch-spec` from `docs/git_backed_requirements_structured_document_architecture_specification.html`.

### 5.1 Extraction & Compression Metrics

| Metric | Value |
| --- | --- |
| Source file | `docs/git_backed_requirements_structured_document_architecture_specification.html` |
| `source_hash` | `sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec` |
| Raw → Extracted bytes | `140,025` → `41,669` bytes (`70.24%` reduction) |
| Sections | `35` total (`10` numbered `h2` sections `01`–`10`) |
| Embedded structures | `8` tables, `12` code blocks, `3` inline SVG diagrams |

### 5.2 Ingested Items & Traceability Graph

- **Total atomic items:** `64` across all 10 `ItemKind` variants:

| `ItemKind` | Count |
| --- | --- |
| `requirement` | `17` |
| `decision` | `10` |
| `invariant` | `9` |
| `verification` | `6` |
| `constraint` | `5` |
| `goal` | `5` |
| `note` | `5` |
| `principle` | `5` |
| `problem` | `1` |
| `rationale` | `1` |
| **Total** | **`64`** |

- **Governance & provenance integrity:**
  - `64 / 64` items have `source_system = "mcp"`.
  - `64 / 64` items have `status = "proposed"`.
  - `64 / 64` items carry real `[[provenance]]` entries (`source_type`, `ref`, `source_hash`, `excerpt_locator`).
  - `0` items are ratified (`reviewed_hash`, `ratified_by`, `ratified_at` all unset) and `0` links are signed (`reviewed_by`, `reviewed_at`, `target_hash` all unset).
- **Traceability links:** `63` total (`39` intra-batch via `$temp_id` aliases + `24` cross-section via `propose_link`).
- **Mermaid diagrams & offline HTML:** `3` Mermaid diagrams distilled from the source inline SVGs into `ARCH-GB0GQ55S`, `ARCH-8M2Y9964`, and `ARCH-1PGEQ6KS`. Rendered `spec/generated/architecture.html` contains `3` `<figure class="diagram-block" data-diagram="mermaid">` blocks and `0` external asset URLs.
- **`doctree coverage` output:** `0` suspect, `0` unratified, `0` missing verification, `0` orphans. (`0` unratified is expected because `v_unratified_items` in `crates/doctree-store-sqlite/src/schema.sql` filters `WHERE status = 'active' AND (reviewed_hash IS NULL OR reviewed_hash != normative_hash)`, so newly ingested `proposed` items are not counted there.)

---

## 6. Quirks & Future Milestone Ideas

### 6.1 Observed Quirks

1. **`render_preview` lacks optional `session_id`:** `RenderPreviewParams` (`crates/doctree-mcp/src/tools/read.rs`) accepts `{ doc, node_id?, include_drafts? }` only, so callers cannot preview an unmerged agent worktree branch directly via `render_preview`. Adding optional `session_id` would let agents inspect rendered Markdown/Mermaid before merging.
2. **`v_unratified_items` visibility for `proposed` items:** Because `v_unratified_items` filters `status = 'active'`, `doctree coverage` reports `0` unratified items right after ingestion even when all `64` items are `proposed` awaiting human review. Exposing a separate `proposed_awaiting_review_count` metric in coverage reports would improve review visibility without muddying active-spec compliance checks.
3. **`validate_worktree` nesting:** The validation summary is nested under `validation_report` (e.g. `validation_report.error_count`, `validation_report.valid`) rather than top-level fields. Worth documenting clearly in client guidance or considering a flatter schema in a future API revision.
4. **Thin `h2` container sections:** Some HTML `h2` container sections hold only a heading or brief lead-in (e.g. `sec-06-...` is only `45` bytes). Ingestion callers must walk nested `h3`/`h4` `section_id`s from `prepare_source_document` rather than assuming every `h2` contains all prose for that chapter.
5. **Scaffold vs formatter mismatch on empty `outline.toml`:** Align `doctree_core::scaffold::build_empty_outline_toml` (`crates/doctree-core/src/scaffold.rs`) with `format_outline_toml` so both omit empty `nodes = []` and `propose_document` no longer needs a re-format pass.

### 6.2 Future Milestone Ideas

- **DOCX / PDF extractors:** Extend `doctree-ingest` with deterministic extractors for `.docx` and `.pdf` source specs while reusing the same `ExtractedDocument` / `SectionSlice` IR and MCP tools.
- **Incremental re-ingestion & source-diff sync:** Detect when an upstream HTML/Markdown file's `source_hash` changes compared to recorded `[[provenance]]` entries, diff changed sections by `section_id` / `excerpt_locator`, and propose targeted edits or review tasks only for affected items.
