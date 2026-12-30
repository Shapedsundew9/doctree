# Milestone 3 Plan: Worktree-Isolated Write MCP, Human Ratification Gate & CI Governance

**Maps to:** `SPEC-REQ-ARCH-001` Phase 3 (Agent Worktrees & CI) — **Prototype Completion Milestone**  
**Target Outcome:** Worktree-isolated agent write proposals with compare-and-swap (CAS) and strict ratification field protection in `doctree-mcp`, human-only CLI governance commands (`ratify`, `approve-link`, `check-ratification`, `gc-cache`, `migrate`), CI pipeline + `CODEOWNERS`, comprehensive end-to-end prototype tests, and a ready-to-run **Prototype User-Testing Handoff**.

> **Precondition:** Read `docs/plan/discovery-m2.md` before starting any work package. This plan should already reflect M2's reconciled `rmcp`, `doctree-git`, and `SqliteBackend` details.

---

## 1. Infrastructure & Environment Setup (Must Execute First)

> **No-Workaround Rule:** Set up CI, governance files, and Git worktree verification before implementing write tools. Keep local prototype execution unblocked while clearly separating any external GitHub repository settings for the user's post-prototype checklist.

### 1.1 Environment & Worktree Verification

1. Verify `git worktree list` functions cleanly in the container and that `.worktrees/` is ignored in `.gitignore`.
2. Ensure test environments set deterministic Git author identity (`GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME`, `GIT_COMMITTER_EMAIL`) inside isolated test repos without relying on global user Git config.

### 1.2 CI & Repository Governance Scaffolding

Create the repository governance & CI files cleanly upfront:

1. `.github/workflows/doctree-ci.yml`:
   - Rust workspace verification job (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`).
   - `doctree` governance validation job running against `examples/vision/` (matching `SPEC-REQ-ARCH-001` §9):
     - `doctree fmt --check`
     - `doctree validate --strict --check-coverage`
     - `doctree check-ratification --base ${{ github.base_ref }}` (on `pull_request` events)
     - `doctree render --check && git diff --exit-code examples/vision/generated/`
2. `CODEOWNERS`:
   - Define clean ownership rules protecting `.doctree/schemas/`, `doctree.toml`, `examples/vision/`, and `.github/workflows/doctree-ci.yml` (with placeholder `@repo-maintainers` documented for the user to customize on GitHub).
3. **External GitHub Settings (Deferred to Prototype Handoff — Non-Blocking):**
   - Enabling GitHub branch protection rules and requiring `CODEOWNERS` review on `main` is an external GitHub UI/API action. Document the exact checklist in the Prototype Handoff (§4.3) rather than blocking local prototype completion.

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

    WP31["WP-3.1: CI Workflow &<br/>CODEOWNERS Scaffolding"]:::tertiary
    WP32["WP-3.2: Git Worktree Session<br/>Manager & CAS (doctree-git)"]:::primary
    WP33["WP-3.3: Write Surface Tools<br/>(doctree-mcp)"]:::secondary
    WP34["WP-3.4: Human Ratification &<br/>Maintenance CLI (doctree-cli)"]:::primary
    WP35["WP-3.5: Full Prototype E2E Suite<br/>& README Walkthrough"]:::secondary
    GATE["M3 Exit Gate &<br/>Prototype User-Testing Handoff"]:::note

    WP31 --> WP32
    WP31 --> WP34
    WP32 --> WP33
    WP33 --> WP35
    WP34 --> WP35
    WP35 --> GATE
```

> **Parallelism Note:** `WP-3.2` (`doctree-git` worktrees) and `WP-3.4` (`doctree-cli` human ratification/maintenance commands) can run in parallel once `WP-3.1` lands, provided `WP-3.4`'s `check-ratification` Git diff helper coordinates cleanly with `doctree-git` (or put the shared `ratification_diff` helper in `doctree-git` first). To avoid any merge friction, running `WP-3.2` before `WP-3.4` or putting `ratification.rs` in `doctree-core` + diff reader in `doctree-git` is recommended.

---

## 3. Work Package Specifications

### WP-3.1: Infrastructure, CI Workflow & Governance Scaffolding

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Add `.github/workflows/doctree-ci.yml` and `CODEOWNERS`, verify `.worktrees/` ignore rules and `git worktree` behavior.
- **References:** `SPEC-REQ-ARCH-001` §9; `docs/plan/README.md` §3, §5.9.
- **Target Artifacts:**
  - `.github/workflows/doctree-ci.yml`
  - `CODEOWNERS`
- **Implementation Tasks:**
  1. Create `.github/workflows/doctree-ci.yml` running Rust checks (`fmt`, `clippy`, `test`) and `doctree` governance checks (`fmt --check`, `validate --strict --check-coverage`, `check-ratification`, `render --check` + `git diff --exit-code`) on `push` and `pull_request` with `fetch-depth: 0`.
  2. Create `CODEOWNERS` protecting `.doctree/`, `doctree.toml`, `examples/vision/`, and `.github/workflows/doctree-ci.yml`.
  3. Validate YAML syntax cleanly.
- **Verification & Proof Criteria:**
  - Workflow YAML is syntactically valid and references exact `doctree` CLI subcommands.
  - `git status` confirms `.worktrees/` and `.cache/` are properly ignored.

---

### WP-3.2: Git Worktree Session Manager & CAS Engine (`doctree-git`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Implement isolated Git worktree lifecycle management, compare-and-swap (CAS) base-SHA verification, safe path containment, commit creation with agent session trailers, unified diff extraction, and worktree pruning in `doctree-git`.
- **References:** `SPEC-REQ-ARCH-001` §2, §6, §8 (Worktree Isolation & Concurrency Rules); `docs/plan/README.md` §5.4, §5.8.
- **Inputs & Preconditions:** WP-3.1 complete.
- **Target Artifacts:**
  - `crates/doctree-git/src/worktree.rs` (`WorktreeManager`, `WorktreeSession`, `SessionConfig`)
  - `crates/doctree-git/src/ratification.rs` (Git diff inspector identifying modified protected ratification fields between `<base>..HEAD` + commit trailer & branch prefix checks)
- **Implementation Tasks:**
  1. Implement `WorktreeManager::ensure_session(session_id, base_sha?)` (using the `git` CLI per `docs/plan/README.md` §5.4 and reusing `TempGitRepo`'s sanitized `git -C` env pattern for deterministic author/committer metadata while keeping `gix` strictly read-only):
     - Sanitizes `session_id` strictly (`^[a-zA-Z0-9_-]{1,64}$`) preventing any path traversal.
     - Creates `.worktrees/agent-<session_id>/` on branch `<branch_prefix><session_id>` (default `doctree-agent/<session_id>`) via `git worktree add`.
     - Reuses an existing worktree for the same `session_id` safely, enforcing **CAS** (`base_sha` must match current worktree `HEAD` or main `HEAD` on creation, otherwise return a clear `StaleBaseSha` conflict error).
  2. Implement `commit_session_changes(session, message, paths)` staging only modified workspace files, committing with trailer `Doctree-Agent-Session: <session_id>`, and returning `(new_sha, unified_diff)`.
  3. Implement `dry_run_diff(session)` computing unified diff and cleanly resetting the worktree (`git reset --hard HEAD && git clean -fd`) so `dry_run = true` leaves zero residual mutations.
  4. Implement `prune_sessions(older_than / all)` removing finished worktrees via `git worktree remove --force` + `git worktree prune` (used by `doctree gc-cache`).
  5. Implement `check_ratification_integrity(repo_root, base_ref, branch_prefix, forbidden_fields)` inspecting `git diff <base_ref>..HEAD` on item TOML files and commits, flagging unauthorized modifications to `review.reviewed_hash`, `review.ratified_by`, `review.ratified_at`, and link approval fields (`reviewed_by`, `reviewed_at`, or advancing `target_hash` on an agent branch / session-trailer commit).
- **Verification & Proof Criteria:**
  - Integration tests in real temporary Git repos verifying:
    - Two concurrent agent sessions operate in separate `.worktrees/agent-s1/` and `.worktrees/agent-s2/` without interfering with `main` or each other.
    - Stale `base_sha` is rejected with `StaleBaseSha`.
    - Path traversal attempts in `session_id` (`../escape`) are rejected.
    - `dry_run` returns a valid unified diff and leaves the worktree clean.
    - `check_ratification_integrity` blocks agent-branch or agent-trailer edits to `review.reviewed_hash`, while allowing human-branch ratification commits.
  - `cargo test -p doctree-git` passes.

---

### WP-3.3: Write Surface Tools in `doctree-mcp`

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Implement all **7 write tools** from `SPEC-REQ-ARCH-001` §8 inside `doctree-mcp`, gated by `!config.mcp.read_only` (and CLI `--read-only`), strictly confined to `WorktreeManager`, enforcing `mcp.forbidden_fields`, and running atomic pre-commit validation (schema + canonical fmt + temp SQLite DB + render check) before returning diffs.
- **References:** `SPEC-REQ-ARCH-001` §2, §6, §8; `docs/plan/README.md` §5.8.
- **Inputs & Preconditions:** WP-3.2 complete.
- **Target Artifacts:**
  - `crates/doctree-mcp/src/tools/write.rs`
  - `crates/doctree-mcp/src/tools/guard.rs` (`ForbiddenFieldGuard` rejecting any patch targeting `mcp.forbidden_fields` or link review sign-off fields)
  - Updates to `crates/doctree-mcp/src/server.rs` (compose `Self::read_tool_router() + Self::write_tool_router()` inside `build_tool_router(read_only)` when `!read_only`, using `#[tool_router(router = write_tool_router, vis = "pub")]` matching `read_tool_router`)
- **Implementation Tasks:**
  1. Enforce read-only guard: when `--read-only` or `doctree.toml`'s `mcp.read_only = true` is active, write tools are **not registered** (or rejected with explicit `ReadOnlyMode` error).
  2. Implement `ForbiddenFieldGuard`: reject any edit payload attempting to set/modify `review.reviewed_hash`, `review.ratified_by`, `review.ratified_at`, or link `reviewed_by` / `reviewed_at` (always leave ratification unset on agent edits; update `review.normative_hash` automatically from computed canonical hash).
  3. Implement all 7 write tools matching Spec §8:
     1. `propose_new_item` (`session_id`, `doc`, `kind`, `title`, `statement`, `rationale?`, `notes?`, `tags?`, `section_node_id?`, `ext?`, `author?`, `base_sha?`, `dry_run?`): mints unique Crockford Base32 ID, sets `authorship.source_system = "mcp"`, omits `review.reviewed_hash`, writes canonically formatted sharded TOML (and appends to `outline.toml` section if `section_node_id` given).
     2. `propose_item_edit` (`session_id`, `id`, `base_sha`, `patch`, `dry_run?`): verifies CAS on `base_sha`, enforces `ForbiddenFieldGuard`, applies patch, recomputes `review.normative_hash`, formats canonically.
     3. `propose_link` (`session_id`, `src`, `relation`, `dst`, `note?`, `base_sha?`, `dry_run?`): validates relation rules (`allowed_from`, `allowed_to`, `acyclic`, `forbid_links_to_tombstones`), records current `dst` normative hash as `target_hash` ONLY as unreviewed proposal OR leaves `reviewed_by` and `reviewed_at` unset (specifically: leave `reviewed_by`/`reviewed_at` unset per Spec §8, and keep `target_hash` unset until human `doctree approve-link` OR set only with explicit unreviewed status—follow Spec §8 strictly: *leaves `reviewed_by` unset*, and do NOT fabricate human approval).
     4. `remove_link` (`session_id`, `src`, `relation`, `dst`, `base_sha?`, `dry_run?`): removes edge in worktree and returns coverage impact delta.
     5. `propose_deprecate_or_split` (`session_id`, `id`, `mode` (`deprecate | split | merge | retire`), `targets?`, `reason`, `base_sha?`, `dry_run?`): transitions item to tombstone (`deprecated`, `split`, `merged`, `retired`), populates `lifecycle.*` fields, never deletes the file or reuses the ID.
     6. `propose_outline_reorder` (`session_id`, `doc`, `base_sha`, `patch`, `dry_run?`): edits `outline.toml` only, verifying item files remain completely untouched.
     7. `validate_worktree` (`session_id`): runs full `doctree_core::validate_workspace` + ephemeral indexing via `doctree_store_sqlite::build_in_memory_from_workspace` (or an isolated temp SQLite file under `.worktrees/agent-<session_id>/.cache/` — never touching main `.cache/doctree.db`) + deterministic `doctree_render` check inside `.worktrees/agent-<session_id>/` and returns structured diagnostics & coverage/suspect deltas.
  4. On every non-`dry_run` write tool: run schema validation, canonical formatting, temp DB build, and render check inside the worktree before committing; if validation fails, revert worktree changes cleanly and return structured validation diagnostics instead of creating a broken commit.
- **Verification & Proof Criteria:**
  - Unit & integration tests verifying:
    - Attempting to set `review.reviewed_hash`, `review.ratified_by`, or `review.ratified_at` via `propose_item_edit` is rejected with a clear forbidden-field error.
    - Attempting to mutate files when `--read-only` is set fails / tools are absent.
    - `propose_new_item` mints a valid Base32 ID, sets `source_system = "mcp"`, commits on `doctree-agent/<session>`, and leaves main branch untouched.
    - `propose_deprecate_or_split` preserves the tombstone file and records `split_into` / `superseded_by`.
    - `propose_outline_reorder` touches `outline.toml` only.
  - `cargo test -p doctree-mcp` passes.

---

### WP-3.4: Human-Only CLI Gate & Maintenance Commands (`doctree-cli`)

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Implement the human-only governance and maintenance commands from `SPEC-REQ-ARCH-001` §8 & §9 in `doctree-cli`: `ratify`, `approve-link`, `check-ratification`, `gc-cache`, and `migrate`.
- **References:** `SPEC-REQ-ARCH-001` §3, §4, §8, §9; `docs/plan/README.md` §5.9.
- **Inputs & Preconditions:** WP-3.1 and WP-3.2 (or shared ratification helper) complete.
- **Target Artifacts:**
  - `crates/doctree-cli/src/commands/{ratify,approve_link,check_ratification,gc_cache,migrate}.rs`
  - `crates/doctree-core/src/migrate.rs` (idempotent schema migration framework)
- **Implementation Tasks:**
  1. `doctree ratify <id> --signer <actor> [--date <YYYY-MM-DD>]`:
     - Loads item, recomputes canonical `normative_hash`, sets `review.normative_hash`, `review.reviewed_hash = normative_hash`, `review.ratified_by = signer`, `review.ratified_at` (explicit `--date` or current UTC date in RFC 3339 date format), writes canonically formatted TOML.
     - Explicitly NOT exposed in `doctree-mcp`.
  2. `doctree approve-link <src> <relation> <dst> --signer <actor> [--date <YYYY-MM-DD>]`:
     - Finds matching `[[links]]` edge on `<src>`, fetches current `normative_hash` of `<dst>`, advances `target_hash`, sets `reviewed_by` and `reviewed_at`, writes canonically formatted TOML.
     - Explicitly NOT exposed in `doctree-mcp`.
  3. `doctree check-ratification --base <ref> [--json]`:
     - Calls `doctree-git::check_ratification_integrity` and exits non-zero with exact file/field/commit diagnostics if unauthorized ratification modifications occurred.
  4. `doctree gc-cache [--all]`:
     - Purges stale `.cache/doctree.db.tmp.*` files (and `.cache/doctree.db` when `--all` is passed) and prunes finished/stale `.worktrees/agent-*` worktrees cleanly.
  5. `doctree migrate --to <version> [--dry-run]`:
     - Implements an idempotent migration pipeline in `doctree-core` supporting `1.0` validation/no-op (and a clean registry hook for `1.0 -> 1.1` / `1.0 -> 2.0` transforms), rewriting formatted files only when changes apply.
- **Verification & Proof Criteria:**
  - Integration tests verifying:
    - Editing an active item causes `v_unratified_items` and `v_suspect_links` to flag; running `doctree ratify` and `doctree approve-link` clears both flags completely.
    - `doctree check-ratification --base main` fails on an agent branch that tampered with `reviewed_hash` and passes on a human branch ratification.
    - `doctree gc-cache --all` removes temp caches and stale agent worktrees without touching tracked files.
    - `doctree migrate --to 1.0` is idempotent.
  - `cargo test -p doctree-cli` passes.

---

### WP-3.5: Full Prototype End-to-End Test Suite & User Documentation

- **Assigned Model:** `Gemini Helium (High)`
- **Goal & Scope:** Build a full-lifecycle end-to-end integration test proving Phases 1–3 work together seamlessly, and update `README.md` with clear install, CLI, MCP client configuration, and prototype testing walkthrough instructions.
- **References:** `SPEC-REQ-ARCH-001` §1–§10; `.shared/ai/core/common-instructions.md` (keep `README.md` aligned).
- **Inputs & Preconditions:** WP-3.3 and WP-3.4 complete.
- **Target Artifacts:**
  - `crates/doctree-mcp/tests/prototype_lifecycle_e2e.rs`
  - `README.md` (updated from starter template to `doctree` documentation)
- **Implementation Tasks:**
  1. Write `prototype_lifecycle_e2e.rs` exercising the full human + agent lifecycle on a fresh `TempGitRepo` seeded from `examples/vision/` (including `.cache/\n.worktrees/\n` in `.gitignore` so `git status --porcelain` stays clean):
     - Step 1: Index repo, start `doctree-mcp --root <repo>` over stdio.
     - Step 2: Agent reads `PV-7K2M9P4X` (`get_item`), searches (`search_items`), and previews impact (`impact_analysis`).
     - Step 3: Agent proposes a normative statement edit to `PV-7K2M9P4X` (`propose_item_edit`) inside isolated worktree `agent-demo`. Verify `main` is untouched and worktree diff is valid.
     - Step 4: Agent attempts to self-approve `review.reviewed_hash` (`propose_item_edit`) → assert **rejected**.
     - Step 5: Agent runs `validate_worktree` → reports valid schema + newly unratified item + newly suspect `PV-9R4T6W1N -> PV-7K2M9P4X` link.
     - Step 6: Simulate PR merge of agent branch into `main`; run `doctree check-ratification --base <pre-merge>` → passes because agent did not touch ratification fields.
     - Step 7: Re-index; `list_suspect_links` flags `PV-9R4T6W1N -> PV-7K2M9P4X`.
     - Step 8: Human runs `doctree ratify PV-7K2M9P4X --signer @lead-architect` and `doctree approve-link PV-9R4T6W1N verifies PV-7K2M9P4X --signer @qa-lead`, then `doctree render` and `doctree validate --strict --check-coverage`.
     - Step 9: Re-index; `list_suspect_links` is empty, `coverage_report` shows 0 unratified items, and `doctree render --check` exits `0`.
     - Step 10: Run `doctree gc-cache --all` and confirm worktrees and cache are cleaned cleanly.
  2. Rewrite `README.md` for `doctree` (removing `rust-base`/`protoproject` boilerplate) covering:
     - Overview & architecture summary
     - Build & install (`cargo build --workspace`, `doctree`, `doctree-mcp`)
     - Quickstart walkthrough on `examples/vision/`
     - MCP client configuration snippet (`doctree-mcp --root /abs/path/to/repo`)
     - Human governance workflow (`ratify`, `approve-link`, `check-ratification`, CI)
     - Development & testing commands (`cargo fmt`, `cargo clippy`, `cargo test --workspace`, `bash tests/post-create.sh`).
- **Verification & Proof Criteria:**
  - `cargo test --workspace` passes including `prototype_lifecycle_e2e`.
  - Markdownlint passes on `README.md`.

---

## 4. Milestone 3 Verification, Exit Gate & Prototype Handoff

### 4.1 Verification Checklist

- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with zero warnings.
- [ ] `cargo test --workspace` passes (all unit, CLI, Git, SQLite, MCP read/write, and full-lifecycle E2E tests).
- [ ] `.github/workflows/doctree-ci.yml` and `CODEOWNERS` are in place.
- [ ] All CI check commands succeed locally against `examples/vision/`.
- [ ] `README.md` is updated and passes markdownlint.
- [ ] Working tree is clean of `.cache/` and `.worktrees/` before final commit.

### 4.2 Gate Demonstration

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo run -p doctree-cli -- --root examples/vision fmt --check
cargo run -p doctree-cli -- --root examples/vision validate --strict --check-coverage
cargo run -p doctree-cli -- --root examples/vision render --check
```

**Expected Output:** All checks exit `0` with zero warnings and zero drift.

### 4.3 Prototype User-Testing Handoff Checklist

When presenting the completed prototype to the user, include:

1. **Try-it-now commands** for `examples/vision/`:
   - Formatting, validating, rendering Markdown/HTML (`examples/vision/generated/vision.html` can be opened directly in a browser).
   - Indexing, FTS5 search, coverage & suspect inspection.
   - Launching `doctree-mcp --root /workspaces/doctree/examples/vision` with an MCP client to test read + isolated write proposals.
   - Running `doctree ratify` and `doctree approve-link` on an edited item.
2. **Optional External GitHub Setup** (if pushing to GitHub and enabling live PR gating):
   - Replace `@repo-maintainers` in `CODEOWNERS` with real GitHub handles/teams.
   - Enable GitHub branch protection on `main` requiring status checks from `doctree-ci` and review from Code Owners.
3. **Summary of Discoveries & Phase 4 Readiness** pointing to `docs/plan/discovery-m1.md`, `discovery-m2.md`, `discovery-m3.md`, and `docs/plan/phase-4-backlog.md`.

---

## 5. End-of-Milestone Discovery & Post-Prototype Backlog Protocol (Mandatory)

Before committing Milestone 3 and handing off to the user for prototype testing, the Coordinator **MUST** execute:

1. **Create `docs/plan/discovery-m3.md`** (delegated to `Gemini Helium (High)`):
   - Document final `doctree-mcp` tool inventory (12 read + 7 write), worktree concurrency/cleanup characteristics, `check-ratification` edge cases, and any prototype limitations.
2. **Create `docs/plan/phase-4-backlog.md`** (delegated to `Gemini Helium (High)`, or escalated to `Gemini Neon (High)` if architectural lessons from M1–M3 warrant revising the Phase 4 design):
   - Capture concrete next-phase inputs for Phase 4 (multi-repo `[[workspace.sources]]` federation, `doctree-store-pg` for PostgreSQL 18/19 + `pgvector`, Neo4j / `tks` graph projection, Streamable HTTP MCP transport, automatic prefix-sharding migration tool `doctree reshard`).
   - Note that `.devcontainer/docker-compose.yml` already defines `postgres` and `neo4j` services ready to enable in `.devcontainer/devcontainer.json` `runServices` when Phase 4 begins.
3. Run markdownlint on `docs/plan/*.md` and `README.md`.
4. Commit Milestone 3 + `docs/plan/discovery-m3.md` + `docs/plan/phase-4-backlog.md` on `feat/doctree-prototype`.
5. **STOP and present the Prototype User-Testing Handoff (§4.3) to the user.**
