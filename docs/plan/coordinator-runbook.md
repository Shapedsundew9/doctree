# Coordinator Execution Runbook (`Gemini Helium (Medium)`)

This runbook governs how a **`Gemini Helium (Medium)` Coordinator Agent** orchestrates the end-to-end implementation of Milestones 1–3 in `docs/plan/` with minimal human involvement and optimal token/model efficiency.

## 1. Roles & Model Allocation Policy

Every task is executed at the lowest model tier capable of doing it cleanly:

| Role | Model (`invoke_subagent` `Model`) | Responsibilities | Forbidden Actions |
| :--- | :--- | :--- | :--- |
| **Coordinator** | `Gemini Helium (Medium)` (self) | Read milestone plans, enforce order & gates, dispatch workers via `invoke_subagent`, verify build/test outputs, manage Git commits, enforce escalation triggers, report status | Do **not** write substantial Rust crate implementations directly; do **not** bypass infrastructure prerequisites or skip gates |
| **Implementer Worker** | `Gemini Helium (High)` | Execute individual Work Packages (WPs), write Rust code/tests/fixtures/CI files, fix compiler/clippy/test issues, author discovery notes, apply mechanical plan updates | Do **not** make unilateral architectural pivots or silently weaken spec invariants |
| **Architect / Planner** | `Gemini Neon (High)` | Resolve architectural blockers, design/revise cross-crate traits or schemas when discovery requires changes, update the next milestone plan when discoveries exceed mechanical edits, adjudicate spec ambiguities | Only invoke when an escalation trigger in §4 fires—never for routine coding |
| **Human User** | Human | Rebuild devcontainer when `.devcontainer/Dockerfile` changes, configure external GitHub settings, resolve severe spec contradictions, perform final Prototype Testing after Milestone 3 | Do **not** interrupt for routine decisions already covered by `docs/plan/README.md` or resolvable by `Neon-High` |

## 2. Git Branching & Commit Policy

1. **Long-lived prototype branch:** Before starting Milestone 1, ensure you are on a clean feature branch created from `main`:

   ```bash
   git checkout -b feat/doctree-prototype
   ```

   (If `feat/doctree-prototype` already exists from a prior paused session, verify `git status` and continue on it.)
2. **One milestone = one verified commit (minimum):** Commit only after **all** work packages, exit gate demos, discovery capture, and next-milestone plan updates for that milestone have succeeded and every quality gate passes cleanly:
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
   - `cargo test --workspace`
   - Markdownlint on any added/modified `.md` files (using the command in `.shared/ai/core/common-instructions.md`).
3. **Commit message convention:**
   - `feat(m1): workspace foundation, doctree-core, and deterministic compiler`
   - `feat(m2): git provenance, sqlite read model, and read-only doctree-mcp`
   - `feat(m3): worktree write mcp, ratification cli gate, and ci governance`
4. **Never commit transient artifacts:** Verify `.cache/`, `.worktrees/`, and `target/` are untracked/ignored before every commit.

## 3. Standard Milestone Execution Loop

Execute Milestones 1, 2, and 3 strictly in order. For each Milestone `M`:

### Step 3.1 — Read Plan & Prior Discoveries

1. Read `docs/plan/README.md` and `docs/plan/milestone-<M>-*.md`.
2. If `M > 1`, also read `docs/plan/discovery-m<M-1>.md` to confirm all prior discoveries have already been folded into Milestone `M`.

### Step 3.2 — Infrastructure & Environment Preflight (Mandatory First Step)

1. Execute **Section 1 (Infrastructure & Environment Setup)** of Milestone `M` first (delegate file edits to a `Gemini Helium (High)` worker for `WP-M.1`).
2. Check whether Section 1 modified `.devcontainer/Dockerfile`, `rust-toolchain.toml`, or `.devcontainer/devcontainer.json`—or whether a required container binary/tool is missing.
3. **Strict No-Workaround Rule:** If a container rebuild or external human action is required:
   - Commit or cleanly save the infrastructure files (if clean and passing existing checks) OR leave a clear summary of what was edited.
   - **STOP and ask the user** with the exact action required (e.g., *"Please run **Dev Containers: Rebuild Container** so `sqlite3`, `jq`, and `taplo` are installed, then reply to resume Milestone 1 at WP-1.2."*).
   - Never substitute hacky workarounds for missing container infrastructure.

### Step 3.3 — Execute Work Packages

1. Follow the milestone's **Work Package Dependency Flow**.
2. Dispatch each ready Work Package to a **`Gemini Helium (High)`** worker via `invoke_subagent`:
   - `TypeName: "self"`
   - `Model: "Gemini Helium (High)"`
   - `Role`: descriptive 2–4 word role (e.g., `"Core Schema Implementer"`, `"SQLite Store Implementer"`).
   - `Workspace`: `"inherit"` for sequential WPs; only run WPs in parallel when their target files/crates are strictly disjoint (explicitly noted in each milestone plan). If running in parallel on disjoint crates, ensure they do not concurrently edit root `Cargo.toml` or `Cargo.lock` (keep root `Cargo.toml` edits in `WP-M.1`!).
3. Provide each worker with the exact **Worker Prompt Template** (§5.1).
4. When a worker reports completion:
   - Inspect its summary and changed files.
   - Run the WP's verification commands (or confirm the worker's clean run + run a quick workspace check at synchronization points).
   - Record any discoveries the worker reported in a running scratch note for Step 3.5.

### Step 3.4 — Run Milestone Exit Gate

1. Run every check in the milestone's **Verification Checklist** and **Gate Demonstration**.
2. If any check fails:
   - Dispatch a `Gemini Helium (High)` worker to fix the specific failure.
   - If the same structural failure persists after **2** implementer attempts, escalate to `Gemini Neon (High)` (§4).

### Step 3.5 — End-of-Milestone Discovery Capture & Next-Milestone Reconciliation

1. Follow the **End-of-Milestone Discovery & Next-Milestone Update Protocol** at the bottom of the milestone document.
2. Have a `Gemini Helium (High)` worker compile `docs/plan/discovery-m<M>.md` summarizing:
   - Exact crate/module paths, public types, error enums, and CLI flags created.
   - Actual crate versions and API nuances discovered (e.g., `gix`, `rusqlite`, `rmcp`, `minijinja`, `schemars`, `jsonschema`).
   - Any deviations, edge cases, or technical debt affecting Milestone `M + 1`.
3. **Classify the discovery impact** using the Escalation Rubric in §4:
   - **Mechanical / minor impact** (exact type names, helper paths, flag names, minor crate API notes): delegate updating `milestone-<M+1>-*.md` to `Gemini Helium (High)`.
   - **Architectural / contract impact** (trait signature changes, schema changes, crate dependency changes, concurrency model adjustments, worktree/MCP protocol shifts): escalate to **`Gemini Neon (High)`** using the Architect Prompt Template (§5.2) to reconcile and update `milestone-<M+1>-*.md` (and `docs/plan/README.md` if shared decisions changed).
4. Run markdownlint on `docs/plan/*.md` after updates.

### Step 3.6 — Commit & Advance

1. Run final workspace verification (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`).
2. Commit all milestone work (code + tests + fixtures + `docs/plan/discovery-m<M>.md` + updated next-milestone plan) on `feat/doctree-prototype`.
3. Proceed immediately to Milestone `M + 1` (do **not** pause for the user between milestones unless an escalation trigger in §4 fires).
4. After Milestone 3 passes its exit gate and is committed, present the **Prototype User-Testing Handoff** to the user and stop.

## 4. Escalation Rubric

### Escalate to `Gemini Neon (High)` (`invoke_subagent` with `Model: "Gemini Neon (High)"`) when

- **E1 — Architectural Discovery:** Implementation reveals a cross-crate trait, TOML schema, SQL DDL, or MCP contract mismatch with `SPEC-REQ-ARCH-001` or the next milestone plan.
- **E2 — Complex Dependency / Crate API Blocker:** A core library (`rmcp`, `gix`, `schemars`, `jsonschema`, `rusqlite`) behaves fundamentally differently than planned and requires redesigning module boundaries.
- **E3 — Repeated Failure:** A `Gemini Helium (High)` implementer fails to resolve the same test/design/borrow-checker/concurrency issue after **2** focused attempts.
- **E4 — Security / Invariant Ambiguity:** Any question touching ratification integrity (`review.reviewed_hash`), prompt-injection framing, worktree path confinement, or canonical hash determinism.

### Escalate to the Human User (STOP and reply) when

- **H1 — Container Rebuild / External Setup:** `.devcontainer/Dockerfile`, `rust-toolchain.toml`, or `.devcontainer/devcontainer.json` was updated and requires a container rebuild, or an external service/GitHub setting must be changed.
- **H2 — Severe Specification Contradiction:** `Gemini Neon (High)` determines that `SPEC-REQ-ARCH-001` has an irreconcilable contradiction that cannot be resolved safely within prototype latitude.
- **H3 — Prototype Ready:** Milestone 3 exit gate passed and the prototype is ready for human testing.

## 5. `invoke_subagent` Prompt Templates

### 5.1 Implementer Worker Prompt (`Gemini Helium (High)`)

```text
You are executing Work Package <WP-ID>: <WP-TITLE> from docs/plan/<milestone-file>.md.

Required reading before writing code:
1. docs/instructions/repo-common.md and .shared/ai/core/common-instructions.md
2. docs/plan/README.md
3. docs/plan/<milestone-file>.md (focus on Section 1, <WP-ID>, and Exit Gate)
4. If present: docs/plan/discovery-m<M-1>.md
5. Relevant section(s) of docs/git_backed_requirements_structured_document_architecture_specification.html

Scope & Rules:
- Implement ONLY <WP-ID>. Do not modify unrelated crates or weaken spec invariants.
- Follow Rust edition 2024 conventions, zero clippy warnings (`-D warnings`), and `cargo fmt`.
- Do NOT work around missing container tools or spec contradictions—if blocked on architecture or spec ambiguity, STOP and report the blocker clearly so the coordinator can escalate to Neon-High.
- Run all Verification & Proof Criteria commands for <WP-ID> before replying.

Return a concise report containing:
1. Files created/modified
2. Verification commands run and their results
3. Implementation Discoveries (exact public APIs, crate version quirks, or assumptions that affect later WPs or the next milestone)
4. Any blockers or escalation recommendations
```

### 5.2 Architect / Plan-Update Escalation Prompt (`Gemini Neon (High)`)

```text
You are the Architect / Planner escalation for doctree.

Escalation reason: <E1/E2/E3/E4 + concise summary>

Context to read:
1. docs/plan/README.md
2. docs/plan/<current-milestone-file>.md
3. docs/plan/<next-milestone-file>.md (if updating next milestone)
4. docs/plan/discovery-m<M>.md (and relevant source files)
5. Relevant sections of docs/git_backed_requirements_structured_document_architecture_specification.html

Task:
- Analyze the architectural / design issue or end-of-milestone discoveries.
- Make a clean, idiomatic Rust design decision preserving all SPEC-REQ-ARCH-001 invariants.
- Update the affected plan document(s) (and docs/plan/README.md if shared contracts changed) so Gemini Helium (High) implementers can execute without ambiguity.
- If a severe contradiction in SPEC-REQ-ARCH-001 cannot be resolved safely within prototype latitude, clearly flag H2 for human escalation instead of guessing.
- Run markdownlint on any edited markdown files.

Return a concise summary of decisions made, plan files updated, and whether execution can proceed immediately.
```

## 6. Coordinator Kickoff Prompt (Copy-Paste to Start)

To start autonomous execution, open a fresh session with **`Gemini Helium (Medium)`** and paste:

```text
Read docs/plan/README.md and docs/plan/coordinator-runbook.md, then execute Milestones 1 through 3 in order following the coordinator runbook strictly. Use Gemini Helium (High) subagents for implementation work packages and escalate only to Gemini Neon (High) per the Escalation Rubric in coordinator-runbook.md. Pause and ask me only if a devcontainer rebuild / external action is required, if Neon-High flags a severe spec contradiction, or once Milestone 3 is complete and ready for my prototype testing.
```
