# Milestone 3 Discovery Notes (Prototype Completion Summary)

This document records the final `doctree-mcp` tool inventory, security guards, Git worktree and ratification-check behavior, and known prototype limitations at the completion of Phases 1–3 (`SPEC-REQ-ARCH-001` prototype).

---

## 1. Final `doctree-mcp` Tool Inventory (12 Read + 7 Write)

`DoctreeMcpServer::build_tool_router(read_only)` registers the 12 read tools unconditionally and merges the 7 write tools only when `!cli_read_only && !config.mcp.read_only`.

### 1.1 Read Tools (12 — Always Registered)

| Tool | Backing Layer | Key Behavior |
| --- | --- | --- |
| `get_item` | `StorageBackend` | Returns item record, computed `display_num`, links, optional `[ext.*]` payloads, and `last_commit_sha` |
| `get_subtree` | `StorageBackend` | Ordered paginated items nested under an outline `node_id` with optional `depth` |
| `get_outline` | `StorageBackend` | Flat ordered outline node rows and computed display numbers for a document |
| `search_items` | `StorageBackend` (FTS5) | Ranked full-text search with optional `kind`, `tags`, and `doc` filters |
| `trace_upstream` | `StorageBackend` (CTE) | Cycle-safe incoming link traversal (`dst_id -> src_id`) up to `max_depth` |
| `trace_downstream` | `StorageBackend` (CTE) | Cycle-safe outgoing link traversal (`src_id -> dst_id`) up to `max_depth` |
| `impact_analysis` | `StorageBackend` + `doctree-core` | In-memory normative hash simulation predicting `newly_suspect_links` and `affected_sections` with zero disk writes |
| `list_suspect_links` | `StorageBackend` (`v_suspect_links`) | Paginated edges where `target_hash` differs from current target `normative_hash` |
| `coverage_report` | `StorageBackend` | Verification, orphan, suspect-link, and `unratified_count` metrics |
| `diff_refs` | `doctree-git` (`gix`) | Semantic diff (`added`, `removed`, `modified_normative`, `modified_cosmetic`, `status_changed`, `tombstoned`, link deltas) |
| `get_provenance` | `StorageBackend` | Authorship, external `[[provenance]]`, and Git commit history metadata |
| `render_preview` | `doctree-render` | Deterministic Markdown preview for a document or single `node_id` with zero disk writes |

### 1.2 Write Tools (7 — Read-Write Mode Only)

| Tool | CAS Required | Key Behavior |
| --- | --- | --- |
| `propose_new_item` | Optional `base_sha` | Mints unique Crockford Base32 ID, sets `authorship.source_system = "mcp"`, omits `review.reviewed_hash`, optionally appends to `outline.toml` |
| `propose_item_edit` | Required `base_sha` | RFC 7396 partial JSON patch with `ForbiddenFieldGuard`, immutable `id`/`doc`, preserves existing human ratification fields while recomputing `normative_hash` |
| `propose_link` | Optional `base_sha` | Validates `allowed_from`, `allowed_to`, `acyclic`, and `forbid_links_to_tombstones`; leaves `reviewed_by`, `reviewed_at`, and `target_hash` unset for human approval |
| `remove_link` | Optional `base_sha` | Removes link edge and returns `coverage_impact_delta` computed in memory |
| `propose_deprecate_or_split` | Optional `base_sha` | Transitions via lifecycle rules (`deprecate`, `split`, `merge`, `retire`), records `lifecycle.*`, never deletes item file or reuses ID |
| `propose_outline_reorder` | Required `base_sha` | Patches `outline.toml` only, leaving all item TOML files untouched |
| `validate_worktree` | None | Runs `validate_workspace(strict: true, check_coverage: true)`, ephemeral in-memory SQLite indexing, deterministic Markdown + HTML render checks, canonical formatting check, and baseline delta against `session.base_sha` |

All tool responses wrap payloads in `untrusted_data_notice` and enforce `mcp.max_response_bytes` (default `65_536`). Write tools execute pre-commit validation (`strict: true, check_coverage: false`) before committing; on failure, changes are hard-reset and cleaned inside the worktree and structured validation diagnostics are returned.

---

## 2. `ForbiddenFieldGuard` (`crates/doctree-mcp/src/tools/guard.rs`)

- Always protects `CORE_PROTECTED_FIELDS`: `review.reviewed_hash`, `review.ratified_by`, and `review.ratified_at` (even if omitted from `doctree.toml`).
- Always protects `links.{reviewed_by, reviewed_at, target_hash}` inside `links` arrays and flat dotted paths.
- Merges any additional entries declared under `[mcp].forbidden_fields`.
- Normalizes array-index notation (`links[0].reviewed_by`, `links.*.reviewed_by`) into canonical dotted paths before matching both nested JSON objects and flat dotted keys.
- Note: `patch: { "review": {} }` is allowed when no protected child key is present; any protected key (including `null` clears) is rejected with `ForbiddenFieldViolation`.

---

## 3. Worktree Session, CAS & Cleanup Characteristics (`crates/doctree-git/src/worktree.rs`)

- **Isolation boundary:** Mutating operations use the `git` CLI (`std::process::Command` with explicit `-C` and sanitized author/committer environment variables); `gix` remains strictly read-only.
- **Session naming:** `session_id` is validated strictly against `^[a-zA-Z0-9_-]{1,64}$` (rejecting empty strings, `..`, separators, and non-ASCII characters). Worktree directories live at `<repo_root>/<worktrees_dir>/<session_prefix><session_id>` (default `.worktrees/agent-<session_id>`) on branch `<branch_prefix><session_id>` (default `doctree-agent/<session_id>`).
  - **Naming note:** Because `DEFAULT_SESSION_PREFIX` is `"agent-"`, passing `session_id = "agent-demo"` creates branch `doctree-agent/agent-demo` and directory `.worktrees/agent-agent-demo/` (whereas `session_id = "demo"` creates `doctree-agent/demo` and `.worktrees/agent-demo/`).
- **Path containment & nested repos:** Rejects absolute paths, drive prefixes, null bytes, `..`, and symlinks resolving outside the worktree root. Supports monorepo subdirectories via `workspace_prefix`.
- **CAS semantics:** On reuse, `base_sha` is checked against the worktree's `HEAD`; on creation, against the target branch or repository `HEAD`. Short SHAs and valid refs are resolved before returning `GitError::StaleBaseSha`.
- **Commit trailer & dry-run:** Every non-`dry_run` commit appends `Doctree-Agent-Session: <session_id>`. `dry_run = true` computes tracked + untracked unified diffs and then runs `git reset --hard HEAD && git clean -fd`.
- **Cleanup (`gc-cache`):** `prune_sessions(false)` removes only missing/prunable worktrees or clean worktrees whose `HEAD` is an ancestor of repository `HEAD`. `prune_sessions(true)` (`doctree gc-cache --all`) forcibly removes all managed session worktrees, runs `git worktree prune`, and deletes empty `.worktrees/` and `.cache/` directories.

---

## 4. `check-ratification` Design (`crates/doctree-git/src/ratification.rs`)

`check_ratification_integrity` executes three layered checks across `<base_ref>..HEAD`:

1. **Per-commit trailer inspection (`agent_trailer_ratification`):** Walks `<base_ref>..HEAD` for commits carrying a `Doctree-Agent-Session:` trailer (`git log --format=...%(trailers:key=Doctree-Agent-Session,valueonly=true)`), inspects changed item files via `git diff-tree --find-renames`, and flags unauthorized creation or modification of protected fields or link approval fields (`links.reviewed_by`, `links.reviewed_at`, `links.target_hash` on existing edges; `reviewed_by`/`reviewed_at` on newly added edges).
2. **Active branch-prefix net diff (`agent_branch_ratification`):** When the checked-out branch starts with `mcp.branch_prefix` (`doctree-agent/`), compares `<base_ref>..HEAD` for any net tampering with protected fields.
3. **Pre-ratified MCP item check (`mcp_preratified_item`):** Flags any newly added item with `authorship.source_system = "mcp"` that already carries protected ratification or link approval fields, even if merged without trailers.

Deduplication ensures violations already attributed to a specific agent commit are not double-reported under the net branch/item rules. Clean human-branch ratification commits (`doctree ratify`, `doctree approve-link`) without agent trailers pass cleanly.

---

## 5. Human-Only CLI Governance & Maintenance Commands

Implemented under `crates/doctree-cli/src/commands/` and intentionally excluded from `doctree-mcp`:

- `doctree ratify <id> --signer <actor> [--date <YYYY-MM-DD>]` — recomputes canonical `normative_hash`, sets `review.reviewed_hash`, `review.ratified_by`, and `review.ratified_at`.
- `doctree approve-link <src> <relation> <dst> --signer <actor> [--date <YYYY-MM-DD>]` — advances `target_hash` to `<dst>`'s current `normative_hash` and sets `reviewed_by`/`reviewed_at`.
- `doctree check-ratification --base <ref> [--json]` — CI integrity gate backed by `check_ratification_integrity`.
- `doctree gc-cache [--all]` — removes `.cache/doctree.db.tmp.*` (and active DB/WAL/SHM with `--all`) and prunes agent worktrees.
- `doctree migrate --to <version> [--dry-run]` — invokes `doctree_core::migrate_workspace` (currently validates `"1.0"` idempotently with a `MIGRATION_STEPS` registry seam for future schema versions).

---

## 6. Prototype Limitations & Advisories

- **Transport:** `doctree-mcp` supports **stdio JSON-RPC only**. Streamable HTTP transport is deferred to Phase 4.
- **MSRV advisory:** Root `Cargo.toml` declares `rust-version = "1.85"`, which is below locked dependency MSRVs (`gix 0.91.0` requires `1.95`, `rusqlite 0.44.0` requires `1.89.0`, `rmcp 3.17.1` requires `1.88`). The container toolchain builds cleanly on `rustc 1.101.0`.
- **Dev container Cargo registry permissions:** `.devcontainer/Dockerfile` has been updated with `chmod -R g+w /usr/local/cargo/registry` (and `/usr/local/cargo/git`), but containers started before that edit still require `CARGO_HOME="$HOME/.cargo"` until the next container rebuild.
- **Transitive `jsonschema` features:** `jsonschema 0.68.0` default features pull in `reqwest`, `tokio-rustls`, and `aws-lc-sys` for remote `$ref` fetching even though `doctree` validates local schemas.
- **`sync_db` read check:** `doctree_store_sqlite::sync_db` currently opens a RW WAL connection to inspect `meta` even when the index ends up `SyncMode::UpToDate`.
- **Migration registry:** `doctree migrate` currently ships only the `"1.0"` baseline check/no-op without concrete `1.0 -> 1.1` / `1.0 -> 2.0` transform steps.
- **External GitHub settings:** Replacing `@repo-maintainers` in `CODEOWNERS` and enabling GitHub branch protection requiring `doctree-ci` and Code Owner reviews on `main` are deferred manual steps documented in the Prototype User-Testing Handoff.
- **Full-lifecycle proof:** `crates/doctree-mcp/tests/prototype_lifecycle_e2e.rs` exercises all 10 steps (index → RW stdio MCP → read/search/impact → isolated edit → forbidden-field rejection → `validate_worktree` → merge + `check-ratification` → suspect detection → human `ratify`/`approve-link`/`render`/`validate` → clean re-index + `render --check` → `gc-cache --all`).
