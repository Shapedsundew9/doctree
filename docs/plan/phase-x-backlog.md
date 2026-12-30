# Phase X Backlog & Post-Prototype Roadmap

This document captures concrete next-phase engineering inputs emerging from the completed Phases 1–3 prototype (`docs/plan/discovery-m1.md` through `discovery-m3.md`).

> [!NOTE]
> The dev container compose file (`.devcontainer/docker-compose.yml`) already defines `postgres` (`postgres:18` on port `5432`) and `neo4j` (`neo4j:community` with APOC on ports `7474`/`7687`). When Phase X work begins, add `"postgres"` and/or `"neo4j"` to `runServices` in `.devcontainer/devcontainer.json` and rebuild/reopen the dev container.

---

## 1. Multi-Repo Federation (`[[workspace.sources]]`)

- **Goal:** Resolve cross-repository item references and traceability links across federated Git repositories using the `[[workspace.sources]]` configuration hook already parsed in `doctree-core::config`.
- **Scope:**
  - Pin source revisions (branch, tag, or commit SHA) and validate repository prefix uniqueness across federated documents.
  - Extend `LoadedWorkspace` and `doctree-git` ref loading to ingest read-only remote/cached checkouts without mutating peer repos.
  - Update `trace_upstream`, `trace_downstream`, `list_suspect_links`, and `coverage_report` to traverse cross-repo edges and attribute provenance per source repo.
  - Define conflict diagnostics for duplicate prefixes, unreachable refs, and stale cross-repo `target_hash` values.

---

## 2. PostgreSQL Backend (`doctree-store-pg` + `pgvector`)

- **Goal:** Implement `doctree_store::StorageBackend` for PostgreSQL 18/19 with `pgvector` semantic search while keeping `doctree-mcp` unchanged (preserving the `doctree-store` trait boundary).
- **Scope:**
  - Add `crates/doctree-store-pg` depending on `doctree-store` (zero SQLite dependency).
  - Support schema migrations matching `doctree-store-sqlite`'s tables and views (`v_suspect_links`, `v_unratified_items`).
  - Add incremental sync driven by `indexed_head_sha` and `working_tree_digest` so multi-user CI/server deployments share one derived index.
  - Layer optional `pgvector` embeddings and hybrid lexical (tsvector/BM25) + vector retrieval in `search_items`.
  - Wire `DatabaseBackend::Postgres` selection in `doctree-cli` and `doctree-mcp`.
  - Enable `"postgres"` in `.devcontainer/devcontainer.json` `runServices` for live integration testing.

---

## 3. Neo4j / `tks` Graph Projection

- **Goal:** Project the traceability graph (items, outline hierarchy, typed links, suspect flags, and Git provenance) into Neo4j (or `tks` graph store) for deep multi-hop queries and external visualization.
- **Scope:**
  - Implement an idempotent batch sync projector consuming `LoadedWorkspace` + `FileProvenance` (keeping Git as the sole source of truth).
  - Expose graph rebuild/sync CLI command and optional read-model query adapters for deep impact traversals.
  - Enable `"neo4j"` in `.devcontainer/devcontainer.json` `runServices` for Cypher/APOC integration tests.

---

## 4. Streamable HTTP MCP Transport

- **Goal:** Add Streamable HTTP transport alongside stdio JSON-RPC in `doctree-mcp` for remote/shared agent deployments and multi-client sessions.
- **Scope:**
  - Upgrade `rmcp` feature flags in root `Cargo.toml` to enable Streamable HTTP server transport.
  - Add CLI flags for bind address, transport selection (`stdio` vs `http`), and read-only enforcement.
  - Add authentication/origin checks and rate-limiting / concurrency boundaries for shared worktree repositories.
  - Document client configuration examples alongside stdio in `README.md`.

---

## 5. Automatic Prefix-Sharding Migration Tool (`doctree reshard`)

- **Goal:** Provide a safe CLI command (`doctree reshard --depth <N> [--dry-run]`) to change `storage.shard_depth` on existing workspaces without breaking links, outlines, or Git history.
- **Scope:**
  - Move item TOML files using `git mv` (preserving rename history for provenance and `check-ratification --find-renames`).
  - Rewrite relative `#:schema` directives inside each moved item file.
  - Update `storage.shard_depth` in `doctree.toml` and verify canonical formatting, validation, and rendering.
  - Verify `doctree-git`'s `collect_provenance` follows renames cleanly across sharded directories.

---

## 6. Build, Dependency & Developer Experience Hygiene

- **Align `rust-version` to `1.95`:** Update root `Cargo.toml` from `rust-version = "1.85"` to `"1.95"` (matching `gix 0.91.0`'s MSRV, which also covers `rusqlite 0.44.0`'s `1.89.0` and `rmcp 3.17.1`'s `1.88`). Consider enforcing MSRV checks in CI.
- **Optional `jsonschema` feature trim:** Evaluate `jsonschema = { version = "0.68", default-features = false }` in root `Cargo.toml` to drop unused transitive HTTP/TLS crates (`reqwest`, `tokio-rustls`, `aws-lc-sys`) and reduce build times and dependency footprint.
- **Optimize `sync_db` read-only fast path:** Open `.cache/doctree.db` read-only when checking `meta` in `doctree-store-sqlite::sync_db` so `SyncMode::UpToDate` avoids acquiring a RW WAL handle.
- **Rebuild dev container image:** Pick up the `.devcontainer/Dockerfile` group-write fix on `/usr/local/cargo/registry` so `CARGO_HOME="$HOME/.cargo"` overrides are no longer required.
- **Optional session naming ergonomics:** Decide whether `WorktreeManager` should avoid double-prefixing when a caller passes `session_id = "agent-demo"` (or document `session_id` as strictly unprefixed, e.g., `"demo"` → `.worktrees/agent-demo/` + `doctree-agent/demo`).
- **Concrete schema migration steps:** Register real `1.0 -> 1.1` / `1.0 -> 2.0` transform steps in `doctree_core::migrate::MIGRATION_STEPS` when the schema evolves.
- **GitHub repository hardening:** Replace `@repo-maintainers` in `CODEOWNERS` with real handles/teams and configure branch protection requiring `doctree-ci` checks and Code Owner approval on `main`.
