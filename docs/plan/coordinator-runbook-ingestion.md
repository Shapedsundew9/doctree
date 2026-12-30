# Coordinator Execution Runbook — Ingestion Pipeline (`Gemini Helium (Medium)`)

This runbook governs how a **`Gemini Helium (Medium)` Coordinator Agent** orchestrates **Milestone 4** and **Milestone 5** (Document Profiles, Mechanical Ingestion Engine, MCP Ingestion Surface, Layered AI Guidance, and Live Dogfooding Proof) with minimal human involvement and optimal model efficiency.

## 1. Roles & Model Allocation Policy

Every task is executed at the lowest model tier capable of doing it cleanly:

| Role | Model (`invoke_subagent` `Model`) | Responsibilities | Forbidden Actions |
| :--- | :--- | :--- | :--- |
| **Coordinator** | `Gemini Helium (Medium)` (self) | Read milestone plans & prior discoveries, enforce order & gates, dispatch workers via `invoke_subagent`, verify build/test outputs, manage Git commits, enforce escalation triggers, report status | Do **not** write substantial Rust crate implementations directly; do **not** bypass infrastructure prerequisites or skip gates |
| **Implementer Worker** | `Gemini Helium (High)` | Execute individual Work Packages (WPs), write Rust code/tests/skills/docs, fix compiler/clippy/test issues, author discovery notes, apply mechanical plan updates | Do **not** make unilateral architectural pivots or weaken security/ratification invariants |
| **Architect / Planner** | `Gemini Neon (High)` | Resolve architectural blockers, design/revise cross-crate contracts (`doctree-ingest`, `propose_batch`, `rmcp` prompt/resource handlers), update Milestone 5 when M4 discoveries exceed mechanical edits | Only invoke when an escalation trigger in §4 fires—never for routine coding |
| **Human User** | Human | Approve container rebuilds (only if unexpected OS tooling is needed), resolve severe spec contradictions, review & ratify the dogfooded `spec/architecture` workspace after Milestone 5 | Do **not** interrupt for routine implementation decisions already covered in M4/M5 plans |

## 2. Git Branching & Commit Policy

1. **Feature branch:** Before starting Milestone 4, check `git status` and create (or continue on) a dedicated feature branch from the current verified prototype branch (`feat/doctree-prototype`):

   ```bash
   git checkout -b feat/doctree-ingestion
   ```

   - **Important:** Do **not** revert or overwrite unrelated local user edits (for example, check if `CODEOWNERS` has local changes; leave them untouched unless explicitly required).
2. **One milestone = one verified commit (minimum):** Commit only after **all** work packages, exit gate demos, discovery capture, and next-milestone plan updates for that milestone pass cleanly:
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
   - `cargo test --workspace`
   - Markdownlint on any added/modified `.md` files (using the exact command in `.shared/ai/core/common-instructions.md`).
3. **Commit message convention:**
   - `feat(m4): document profiles, rich mermaid rendering, and doctree-ingest engine`
   - `feat(m5): mcp ingestion tools, layered ai guidance, and dogfooded architecture spec`
4. **Never commit transient artifacts:** Run `doctree gc-cache --all` (and verify `.cache/`, `.worktrees/`, and `target/` are untracked/ignored) before every commit.

## 3. Standard Milestone Execution Loop

Execute **Milestone 4** then **Milestone 5** strictly in order. For each Milestone `M`:

### Step 3.1 — Read Plan & Prior Discoveries

1. Read `docs/plan/README.md`, `docs/plan/discovery-m3.md`, and `docs/plan/milestone-<M>-*.md`.
2. For Milestone 5, also read `docs/plan/discovery-m4.md` to confirm all M4 API signatures and extractor findings are folded into Milestone 5.

### Step 3.2 — Infrastructure & Environment Preflight (Mandatory First Step)

1. Execute Section 1 of Milestone `M` first (`WP-4.1` for Milestone 4; `WP-5.2`'s `Cargo.toml` wiring for Milestone 5).
2. Confirm `cargo check --workspace` passes cleanly before dispatching parallel or downstream WPs.
3. **Strict No-Workaround Rule:** If an unexpected container dependency or crate access blocker occurs, STOP and report the exact blocker rather than hacking around it.

### Step 3.3 — Execute Work Packages

1. Follow each milestone's **Work Package Dependency Flow**:
   - **Milestone 4:** `WP-4.1` → (`WP-4.2` ∥ `WP-4.3`) → `WP-4.4` → Exit Gate.
   - **Milestone 5:** `WP-5.2` → `WP-5.1` → `WP-5.3` → `WP-5.4` → Exit Gate.
2. Dispatch each ready Work Package to a **`Gemini Helium (High)`** worker via `invoke_subagent`:
   - `TypeName: "self"`
   - `Model: "Gemini Helium (High)"`
   - `Role`: descriptive 2–4 word role (e.g., `"Ingest Engine Implementer"`, `"MCP Guidance Implementer"`, `"Dogfooding Ingestion Runner"`).
   - `Workspace`: `"inherit"` (only run `WP-4.2` and `WP-4.3` in parallel because their crates are strictly disjoint after `WP-4.1` commits root `Cargo.toml` changes).
3. Use the **Worker Prompt Template** (§5.1).
4. For **`WP-5.4`'s live dogfooding ingestion step**: ensure the worker actually drives the compiled `doctree-mcp` server (`prepare_source_document` → `read_source_section` → `propose_document` → `propose_batch` → `validate_worktree`) rather than hand-authoring TOML files directly, so the end-to-end MCP ingestion pipeline is genuinely exercised and proven!

### Step 3.4 — Run Milestone Exit Gate

1. Execute every command in the milestone's **Verification Checklist** and **Gate Demonstration**.
2. If any check fails:
   - Dispatch a `Gemini Helium (High)` worker to fix the specific failure.
   - If the same structural failure persists after **2** implementer attempts, escalate to `Gemini Neon (High)` (§4).

### Step 3.5 — End-of-Milestone Discovery Capture & Reconciliation

1. Have a `Gemini Helium (High)` worker write `docs/plan/discovery-m<M>.md` capturing exact crate/module paths, public types, extractor metrics on the 139 KB HTML spec, and any nuances affecting downstream work.
2. After Milestone 4, classify discovery impact using §4:
   - **Mechanical / minor impact:** have `Gemini Helium (High)` reconcile `docs/plan/milestone-5-mcp-ingestion-dogfooding.md`.
   - **Architectural / contract impact:** escalate to **`Gemini Neon (High)`** (§5.2) to reconcile `milestone-5-mcp-ingestion-dogfooding.md`.
3. Run markdownlint on all added/modified `.md` files.

### Step 3.6 — Commit & Advance

1. Run final workspace verification (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`).
2. Commit Milestone 4 cleanly and proceed immediately to Milestone 5 (do **not** pause between M4 and M5 unless an escalation trigger in §4 fires).
3. After Milestone 5 passes its exit gate and is committed, present the **Human Ingestion Testing & Ratification Handoff** (from Milestone 5 §4.3) and stop.

## 4. Escalation Rubric

### Escalate to `Gemini Neon (High)` (`invoke_subagent` with `Model: "Gemini Neon (High)"`) when

- **E1 — Architectural / Contract Discovery:** Implementation reveals a schema, profile validation, `propose_batch` transaction, or `rmcp` prompt/resource handler mismatch that requires changing cross-crate contracts.
- **E2 — Dependency / Crate API Blocker:** `scraper`, `pulldown-cmark`, or `rmcp 3.17.1` behaves materially differently than planned.
- **E3 — Repeated Failure:** A `Gemini Helium (High)` implementer fails to resolve the same test/design/borrow-checker/validation issue after **2** focused attempts.
- **E4 — Security / Invariant Ambiguity:** Any question touching workspace path confinement in `prepare_source_document`/`read_source_section`, `ForbiddenFieldGuard`, `propose_document` config safety, HTML/Mermaid XSS escaping, or `check-ratification` integrity.

### Escalate to the Human User (STOP and reply) when

- **H1 — Environment / External Blocker:** A devcontainer rebuild or external repo setting is required.
- **H2 — Severe Design Contradiction:** `Gemini Neon (High)` determines an irreconcilable design contradiction requires human judgment.
- **H3 — Ingestion Pipeline & Dogfooded Spec Ready:** Milestone 5 exit gate passed and the dogfooded `spec/architecture` workspace is ready for human review and ratification.

## 5. `invoke_subagent` Prompt Templates

### 5.1 Implementer Worker Prompt (`Gemini Helium (High)`)

```text
You are executing Work Package <WP-ID>: <WP-TITLE> from docs/plan/<milestone-file>.md.

Required reading before writing code:
1. docs/instructions/repo-common.md and .shared/ai/core/common-instructions.md
2. docs/plan/README.md and docs/plan/discovery-m3.md
3. docs/plan/<milestone-file>.md (focus on Section 1, <WP-ID>, and Exit Gate)
4. If executing Milestone 5: docs/plan/discovery-m4.md

Scope & Rules:
- Implement ONLY <WP-ID>. Do not modify unrelated crates, weaken ratification/path-confinement invariants, or overwrite unrelated local edits (such as CODEOWNERS).
- Follow Rust edition 2024 conventions, zero clippy warnings (`-D warnings`), `cargo fmt`, and markdownlint on any edited `.md` files.
- Do NOT work around missing tools or contract ambiguities—if blocked on architecture or security invariants, STOP and report clearly so the coordinator can escalate to Neon-High.
- Run all Verification & Proof Criteria commands for <WP-ID> before replying.

Return a concise report containing:
1. Files created/modified
2. Verification commands run and their results
3. Implementation Discoveries (exact public APIs, metrics, or crate quirks affecting downstream WPs)
4. Any blockers or escalation recommendations
```

### 5.2 Architect / Plan-Update Escalation Prompt (`Gemini Neon (High)`)

```text
You are the Architect / Planner escalation for doctree (Ingestion Pipeline — Milestones 4 & 5).

Escalation reason: <E1/E2/E3/E4 + concise summary>

Context to read:
1. docs/plan/README.md and docs/plan/discovery-m3.md
2. docs/plan/milestone-4-profiles-ingest-engine.md
3. docs/plan/milestone-5-mcp-ingestion-dogfooding.md
4. If present: docs/plan/discovery-m4.md (and relevant source files)

Task:
- Analyze the architectural / contract / security issue cleanly.
- Make an idiomatic Rust design decision preserving all SPEC-REQ-ARCH-001 and ratification/confinement invariants.
- Update the affected plan document(s) so Gemini Helium (High) implementers can proceed unambiguously.
- Run markdownlint on any edited markdown files.

Return a concise summary of decisions made, plan files updated, and whether execution can proceed immediately.
```

## 6. Coordinator Kickoff Prompt (Copy-Paste to Start)

To start autonomous execution of Milestones 4 & 5, open a fresh session with **`Gemini Helium (Medium)`** and paste:

```text
Read docs/plan/README.md, docs/plan/discovery-m3.md, and docs/plan/coordinator-runbook-ingestion.md, then execute Milestones 4 and 5 in order following the coordinator runbook strictly. Use Gemini Helium (High) subagents for implementation work packages and escalate only to Gemini Neon (High) per the Escalation Rubric in coordinator-runbook-ingestion.md. Pause and ask me only if an environment rebuild / external action is required, if Neon-High flags a severe design contradiction, or once Milestone 5 is complete with the dogfooded spec/architecture workspace ready for my review and ratification.
```
