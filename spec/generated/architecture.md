# Git-Backed Requirements & Structured Document Architecture Specification

## §1 Executive Strategy & Design Principles
- <a id="ARCH-VQQ7YK6Y"></a>**§1.1** [Proposed] **Fused Specification Document Degradation** (`ARCH-VQQ7YK6Y` · `problem`): Large engineering specifications degrade rapidly when identity, hierarchy, prose formatting, authorship metadata, and query indices are fused into a single mutable document.
  - *Tags:* `architecture`, `problem`
- <a id="ARCH-XQDBAQTQ"></a>**§1.2** [Proposed] **Decoupled Git-Backed Docs-as-Code Architecture** (`ARCH-XQDBAQTQ` · `goal`): Separate a Git-tracked TOML system of record from a disposable indexed read model, a deterministic pure-Rust compiler, and an asymmetric MCP server so humans and AI agents collaborate without raw-tree grepping or self-approved requirement changes.
  - *Links:* `justified_by` → [`ARCH-VQQ7YK6Y`](#ARCH-VQQ7YK6Y)
  - *Tags:* `architecture`, `goal`
- <a id="ARCH-VB0AZXG8"></a>**§1.3** [Proposed] **Identity Is Independent of Hierarchy** (`ARCH-VB0AZXG8` · `principle`): Permanent opaque IDs identify normative meaning rather than document position; display numbers such as §3.3 or DoD #5 are computed strictly at render time from outline.toml.
  - *Tags:* `identity`, `principle`
- <a id="ARCH-157PTB9Q"></a>**§1.4** [Proposed] **Git History Is Distinct from Semantics** (`ARCH-157PTB9Q` · `principle`): Git tracks byte storage history, commits, and pull requests, while normative meaning, origin authorship, provenance, typed links, and review hashes live explicitly in item TOML metadata.
  - *Tags:* `git`, `principle`
- <a id="ARCH-C89JBJTJ"></a>**§1.5** [Proposed] **One File Per Atomic Item** (`ARCH-C89JBJTJ` · `principle`): Isolating each atomic claim in its own TOML file minimizes concurrent merge conflicts across branches and parallel agent worktrees while preserving clean per-item Git history.
  - *Links:* `justified_by` → [`ARCH-NVGTC7ZQ`](#ARCH-NVGTC7ZQ)
  - *Tags:* `principle`, `storage`
- <a id="ARCH-T7B0BC7B"></a>**§1.6** [Proposed] **Single Source of Truth** (`ARCH-T7B0BC7B` · `principle`): Generated Markdown/HTML artifacts and database rows are strictly derived projections; operators must never hand-edit compiled outputs or write directly to SQLite, rebuilding from Git HEAD at any time.
  - *Tags:* `compiler`, `principle`
- <a id="ARCH-KDCC88VS"></a>**§1.7** [Proposed] **Asymmetric MCP and Human Ratification Gate** (`ARCH-KDCC88VS` · `principle`): AI agents read freely from the transient database and propose edits only inside isolated Git worktrees; advancing reviewed_hash or ratifying sign-off requires a human gate.
  - *Tags:* `governance`, `mcp`, `principle`
- <a id="ARCH-NVGTC7ZQ"></a>**§1.8** [Proposed] **Why TOML Replaces YAML in Rust** (`ARCH-NVGTC7ZQ` · `rationale`): TOML replaces YAML (as pioneered by Doorstop) to provide strict native serde typing and deterministic table syntax while eliminating YAML 1.1 implicit coercion bugs such as unquoted yes, no, on, or 1.10 silently becoming booleans or floats.
  - *Tags:* `rationale`, `toml`
- <a id="ARCH-DDQPRW76"></a>**§1.9** [Proposed] **Concern Ownership Matrix** (`ARCH-DDQPRW76` · `decision`): Assign revision history and PR workflow to Git, permanent IDs/authorship/provenance/normative claims to TOML metadata, ordering to outline.toml, current commit SHAs/FTS5/graph queries to the transient DB, compiled prose to the compiler, and sign-off strictly to the human gate.
  - *Links:* `justified_by` → [`ARCH-157PTB9Q`](#ARCH-157PTB9Q); `justified_by` → [`ARCH-C89JBJTJ`](#ARCH-C89JBJTJ); `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS); `justified_by` → [`ARCH-T7B0BC7B`](#ARCH-T7B0BC7B); `justified_by` → [`ARCH-VB0AZXG8`](#ARCH-VB0AZXG8)
  - *Tags:* `boundaries`, `decision`

## §2 System Architecture & Component Boundaries
- <a id="ARCH-AGNNPED7"></a>**§2.1** [Proposed] **Strict Directional Component Boundaries** (`ARCH-AGNNPED7` · `invariant`): The canonical Git repository shall hold only human-reviewable TOML files and JSON Schemas; both compiled documentation outputs and query databases shall be reproducible projections of Git state.
  - *Links:* `justified_by` → [`ARCH-T7B0BC7B`](#ARCH-T7B0BC7B); `verified_by` → [`ARCH-K68PN10S`](#ARCH-K68PN10S)
  - *Tags:* `architecture`, `invariant`
- <a id="ARCH-5K4FPTQH"></a>**§2.2** [Proposed] **No Self-Referential Commit SHA in Item Files** (`ARCH-5K4FPTQH` · `invariant`): Item TOML files shall never store their own Git commit SHA; commit metadata (last_commit_sha, last_commit_at, first_commit_sha, last_committer) shall be populated externally at index time inside the transient git_provenance table.
  - *Rationale:* Writing a commit SHA into a file immediately alters its bytes and invalidates the SHA (circular hash trap).
  - *Links:* `justified_by` → [`ARCH-157PTB9Q`](#ARCH-157PTB9Q); `verified_by` → [`ARCH-K68PN10S`](#ARCH-K68PN10S)
  - *Tags:* `git`, `invariant`, `provenance`
- <a id="ARCH-C913AR86"></a>**§2.3** [Proposed] **Six-Layer Crate Decomposition** (`ARCH-C913AR86` · `decision`): Organize the system into six bounded layers: Authoring & Git, Pure Rust Core Engine (spec-core), Deterministic Compiler Pass (spec-render), Transient Read-Model Database (spec-store-*), MCP Server Boundary (spec-mcp), and External CI & Ratification Gate.
  - *Links:* `justified_by` → [`ARCH-XQDBAQTQ`](#ARCH-XQDBAQTQ)
  - *Tags:* `crates`, `decision`
- <a id="ARCH-95VTJ4YF"></a>**§2.4** [Proposed] **Strict Core Engine Responsibilities** (`ARCH-95VTJ4YF` · `requirement`): The core engine shall provide typed serde structs with #[serde(deny_unknown_fields)], canonical BTreeMap + LF formatting, Unicode NFKC normative hashing, link validation, and schema migration.
  - *Links:* `refines` → [`ARCH-C913AR86`](#ARCH-C913AR86)
  - *Tags:* `core`, `requirement`
- <a id="ARCH-04GS8H56"></a>**§2.5** [Proposed] **Pure Deterministic Compiler Pass** (`ARCH-04GS8H56` · `requirement`): The compiler pass shall render generated Markdown and standalone HTML purely from outline.toml, validated items, and templates without injecting wall-clock timestamps, machine paths, or database rowids.
  - *Links:* `refines` → [`ARCH-C913AR86`](#ARCH-C913AR86)
  - *Tags:* `compiler`, `requirement`
- <a id="ARCH-K68PN10S"></a>**§2.6** [Proposed] **Projection Determinism and Provenance Separation Check** (`ARCH-K68PN10S` · `verification`): Verify that item TOML schemas forbid commit SHA fields, cold database rebuilds populate git_provenance solely from Git history, and repeated compilations yield byte-identical outputs.
  - *Tags:* `verification`
- <a id="ARCH-GB0GQ55S"></a>**§2.7** [Proposed] **End-to-End Architecture Diagram (Mermaid)** (`ARCH-GB0GQ55S` · `note`): Mermaid diagram distilled from Figure 1 showing human/agent interaction, R/W-asymmetric MCP boundary, Git system of record, pure-Rust compiler/indexer pipeline, and transient read model.
  - *Notes:*

    ```mermaid
    flowchart TD
        HUMAN["Human Engineer (Editor, CLI, PR Review, ratify)"]
        AGENT["AI Agents (MCP Clients)"]
        subgraph MCP["spec-mcp Server Boundary (R/W Asymmetry)"]
            READ["Read Surface (get_item, search_items, impact, zero writes)"]
            WRITE["Write Surface (Git worktree only, no DB, no reviewed_hash)"]
        end
        subgraph GIT["System of Record (Git Repository)"]
            FILES["spec.toml, .spec/schemas/, outline.toml, items/**.toml"]
            GATE["Human Ratification Gate (spec ratify CLI, CI, CODEOWNERS)"]
        end
        subgraph PIPE["Pure Rust Compiler and Indexer Pipeline"]
            VAL["Parse and Validate (serde + JSON Schema)"]
            FMT["Canonical fmt (BTreeMap, LF only)"]
            REND["Doc Renderer (generated/*.md and .html)"]
            IDX["Indexer (rayon + gix/git2 -> git_provenance & suspect views)"]
        end
        subgraph DB["Transient Materialized Read Model (.cache/spec.db)"]
            SQLITE["SQLite (WAL, FTS5, Recursive CTEs, atomic rename swap)"]
            SCALE["Scale-Out Trait (PostgreSQL 19, pgvector, Neo4j, tks)"]
        end
        HUMAN -->|"PR branch / worktree commit"| GIT
        HUMAN --> GATE
        AGENT --> READ
        AGENT --> WRITE
        WRITE -->|"Isolated agent write (PR gated)"| GIT
        GATE --> FILES
        FILES --> VAL
        VAL --> FMT
        FMT --> REND
        FMT --> IDX
        IDX --> SQLITE
        SQLITE -.->|"StorageBackend trait"| SCALE
        SQLITE -->|"read-only"| READ
    ```
  - *Tags:* `diagram`, `mermaid`

## §3 Identifier Strategy, Lifecycle & Semantic Hashing
- <a id="ARCH-HSYD1N5J"></a>**§3.1** [Proposed] **8-Character Crockford Base32 Item Identifiers** (`ARCH-HSYD1N5J` · `decision`): Identify items using <DOC_PREFIX>-<CROCKFORD_BASE32_ID> matching ^[A-Z][A-Z0-9]{1,5}-[0-9A-HJKMNP-TV-Z]{8}$ (40 bits entropy, ~1.1T namespace, 0.00455% birthday collision probability at 10,000 items, omitting I/L/O/U).
  - *Links:* `justified_by` → [`ARCH-VB0AZXG8`](#ARCH-VB0AZXG8)
  - *Tags:* `decision`, `identity`
- <a id="ARCH-PSWYVWWD"></a>**§3.2** [Proposed] **Neutral Document Prefixes Over Kind Prefixes** (`ARCH-PSWYVWWD` · `constraint`): Document prefixes must remain neutral (for example PV- or ARCH-) rather than encoding item kind (INV-, REQ-) so reclassifying an item never makes its permanent identifier misleading or breaks URLs.
  - *Links:* `justified_by` → [`ARCH-VB0AZXG8`](#ARCH-VB0AZXG8)
  - *Tags:* `constraint`, `identity`
- <a id="ARCH-4DY8JC7T"></a>**§3.3** [Proposed] **Permanent Tombstone Retention and No ID Reuse** (`ARCH-4DY8JC7T` · `invariant`): Terminal lifecycle items (split, merged, retired) shall never be deleted from the repository and their identifiers shall never be reused; split items record split_into, merged items record superseded_by, and retired items record retired_reason.
  - *Links:* `justified_by` → [`ARCH-157PTB9Q`](#ARCH-157PTB9Q); `verified_by` → [`ARCH-82WY8K71`](#ARCH-82WY8K71)
  - *Tags:* `invariant`, `lifecycle`, `tombstone`
- <a id="ARCH-QRY8N6C4"></a>**§3.4** [Proposed] **Strict Item Lifecycle State Machine** (`ARCH-QRY8N6C4` · `requirement`): The validator shall enforce allowed status transitions across draft, proposed, active, deprecated, split, merged, and retired, hiding draft items unless --include-drafts is requested and rendering proposed items with an amber badge.
  - *Tags:* `lifecycle`, `requirement`
- <a id="ARCH-JF34VZFW"></a>**§3.5** [Proposed] **Six-Step Canonical Normative SHA-256 Pipeline** (`ARCH-JF34VZFW` · `requirement`): The core engine shall compute review.normative_hash by selecting normative fields (kind, title, statement, normative_notes, and schema-marked normative extensions), applying Unicode NFKC, normalizing CRLF/CR to LF and trimming trailing/boundary whitespace, canonically serializing in sorted key order, hashing UTF-8 bytes with SHA-256, and encoding as sha256:<64-lowercase-hex>.
  - *Links:* `derives_from` → [`ARCH-157PTB9Q`](#ARCH-157PTB9Q); `verified_by` → [`ARCH-82WY8K71`](#ARCH-82WY8K71)
  - *Tags:* `hashing`, `requirement`
- <a id="ARCH-47KY2GPV"></a>**§3.6** [Proposed] **Cosmetic Fields Excluded from Normative Hash** (`ARCH-47KY2GPV` · `constraint`): Tags, meta.labels, TOML formatting and comments, links, authorship, non-normative rationale, provenance, review.reviewed_hash, and render-time heading numbers must be excluded from the normative hash preimage.
  - *Links:* `derives_from` → [`ARCH-JF34VZFW`](#ARCH-JF34VZFW)
  - *Tags:* `constraint`, `hashing`
- <a id="ARCH-82WY8K71"></a>**§3.7** [Proposed] **Lifecycle Tombstone and Hash Sensitivity Tests** (`ARCH-82WY8K71` · `verification`): Verify that cosmetic edits (whitespace, comments, tags, outline reordering) keep normative_hash invariant, normative edits flag dependent links in v_suspect_links, and terminal tombstone transitions never delete item files or allow ID reuse.
  - *Tags:* `hashing`, `lifecycle`, `verification`
- <a id="ARCH-8M2Y9964"></a>**§3.8** [Proposed] **Identity vs. Hierarchy Graph (Mermaid)** (`ARCH-8M2Y9964` · `note`): Mermaid diagram distilled from Figure 2 showing position-free TOML item files decoupled from outline.toml display numbering and linked by typed traceability edges.
  - *Notes:*

    ```mermaid
    flowchart LR
        subgraph TREE["Hierarchy Tree (outline.toml)"]
            DOC["Project Vision Doc"]
            S1["Sec 1 The Problem"]
            S3["Sec 3 Hardware Invariants"]
            S6["Sec 6 Definition of Done"]
            DOC --> S1
            DOC --> S3
            DOC --> S6
        end
        subgraph ITEMS["Position-Free Item Files (items/)"]
            P["PV-3F9A2K7M.toml (problem)"]
            I["PV-7K2M9P4X.toml (invariant)"]
            R["PV-5M8P2R6C.toml (rationale)"]
            V["PV-9R4T6W1N.toml (verification)"]
            T["PV-1B5C8D2Q.toml (split tombstone)"]
        end
        S1 -.-> P
        S3 -.-> I
        S6 -.-> V
        I -->|"justified_by"| R
        I -->|"verified_by"| V
        T -->|"superseded_by"| I
    ```
  - *Tags:* `diagram`, `mermaid`
- <a id="ARCH-1PGEQ6KS"></a>**§3.9** [Proposed] **Semantic Hash and Suspect-Link Flow (Mermaid)** (`ARCH-1PGEQ6KS` · `note`): Mermaid diagram distilled from Figure 3 illustrating clean state, normative edit, automatic suspect flagging via v_suspect_links, and human-only approval clearance.
  - *Notes:*

    ```mermaid
    flowchart LR
        A["1. Clean State: PV-7K2M9P4X (a1f4...) == link target_hash (a1f4...), suspect = false"]
        B["2. Upstream Edit (Git): normative wording changes -> new hash (9c2e...), ID unchanged"]
        C["3. Auto Suspect Flag: 9c2e... != a1f4... surfaced via v_suspect_links & list_suspect_links"]
        D["4. Human Review Gate: approve-link / ratify advances target_hash = 9c2e..., flag cleared"]
        A --> B
        B --> C
        C --> D
    ```
  - *Tags:* `diagram`, `mermaid`

## §4 Extensible TOML Schema Specification
- <a id="ARCH-Z9XRATFF"></a>**§4.1** [Proposed] **Closed Core Schema with Controlled Extensions** (`ARCH-Z9XRATFF` · `requirement`): Every item TOML file shall conform to a strict closed core schema (#[serde(deny_unknown_fields)]) with required schema_version, id, doc, kind, status, title, statement, and authorship.origin_author fields, plus registered domain namespaces under [ext.<domain>].
  - *Links:* `refines` → [`ARCH-95VTJ4YF`](#ARCH-95VTJ4YF); `refines` → [`ARCH-V4VKQCJK`](#ARCH-V4VKQCJK)
  - *Tags:* `requirement`, `schema`
- <a id="ARCH-P1639KTD"></a>**§4.2** [Proposed] **Array-of-Tables Link Edges for Per-Edge Hashes** (`ARCH-P1639KTD` · `decision`): Represent traceability edges as [[links]] array-of-tables (relation, target, target_hash, reviewed_by, reviewed_at, note) canonically sorted by (relation, target) rather than flat string arrays, enabling directional suspect-link detection.
  - *Tags:* `decision`, `links`, `schema`
- <a id="ARCH-G9BKTBXH"></a>**§4.3** [Proposed] **Explicit Authorship and Provenance Records** (`ARCH-G9BKTBXH` · `requirement`): Item schemas shall preserve immutable authorship.origin_author, optional contributors, source_system (e.g. human or mcp), and [[provenance]] entries capturing source_type, ref, optional source_hash, excerpt_locator, and captured_at.
  - *Links:* `justified_by` → [`ARCH-157PTB9Q`](#ARCH-157PTB9Q); `refines` → [`ARCH-Z9XRATFF`](#ARCH-Z9XRATFF)
  - *Tags:* `provenance`, `requirement`
- <a id="ARCH-V4VKQCJK"></a>**§4.4** [Proposed] **Rust Structs as Authoritative Schema with JSON Schema Export** (`ARCH-V4VKQCJK` · `decision`): Maintain Rust structs as the single authoritative schema definition and export Draft 2020-12 JSON Schemas via schemars for editor validation (Taplo via #:schema directives) alongside runtime serde and extension checks.
  - *Tags:* `decision`, `schema`
- <a id="ARCH-ECMR5DS2"></a>**§4.5** [Proposed] **Semver Schema Evolution and Idempotent Migration** (`ARCH-ECMR5DS2` · `requirement`): Additive optional fields shall increment minor schema_version (1.0 to 1.1); breaking structural changes shall require a major version bump accompanied by an idempotent migrate transform.
  - *Links:* `refines` → [`ARCH-V4VKQCJK`](#ARCH-V4VKQCJK)
  - *Tags:* `migration`, `requirement`
- <a id="ARCH-PQYWP046"></a>**§4.6** [Proposed] **Atomic Decomposition and Representative TOML Examples** (`ARCH-PQYWP046` · `note`): When authoring from legacy prose documents, split multi-claim blockquotes and dense table rows into atomic, falsifiable claims rather than splitting mechanically on grammatical periods. Section 04 provides canonical TOML examples for problem, invariant, verification, tombstone, and outline manifests.
  - *Tags:* `authoring`, `note`

## §5 Repository Folder Structure & Scaling Layout
- <a id="ARCH-Q4X3ZNWG"></a>**§5.1** [Proposed] **Two-Character Crockford Prefix Sharding** (`ARCH-Q4X3ZNWG` · `decision`): Shard item files by the first two Crockford Base32 characters of the ID suffix (e.g. items/7K/PV-7K2M9P4X.toml), producing 32^2 = 1,024 deterministic buckets to avoid directory bottlenecks at scale.
  - *Links:* `justified_by` → [`ARCH-C89JBJTJ`](#ARCH-C89JBJTJ)
  - *Tags:* `decision`, `scaling`, `storage`
- <a id="ARCH-1EPVPXB9"></a>**§5.2** [Proposed] **Stable Item Filesystem Paths Across Reorders and Reclassifications** (`ARCH-1EPVPXB9` · `invariant`): An item's filesystem path shall never change when its kind is reclassified or its position in outline.toml is reordered, preserving uninterrupted git log --follow history.
  - *Links:* `justified_by` → [`ARCH-Q4X3ZNWG`](#ARCH-Q4X3ZNWG); `justified_by` → [`ARCH-VB0AZXG8`](#ARCH-VB0AZXG8); `verified_by` → [`ARCH-1TPND84N`](#ARCH-1TPND84N)
  - *Tags:* `git`, `invariant`, `storage`
- <a id="ARCH-9P75NYF7"></a>**§5.3** [Proposed] **Configurable Scale Tier Layout** (`ARCH-9P75NYF7` · `requirement`): Support shard_depth 0 (flat, <1K items), 2 (1,024 dirs, 1K-100K items with commit-graph and sparse checkout), and 3 (100K+ multi-repo federation using repo-alias/doc:ID@ref references).
  - *Links:* `refines` → [`ARCH-Q4X3ZNWG`](#ARCH-Q4X3ZNWG)
  - *Tags:* `requirement`, `scaling`
- <a id="ARCH-1TPND84N"></a>**§5.4** [Proposed] **Outline Reorder Path Invariance Test** (`ARCH-1TPND84N` · `verification`): Verify that propose_outline_reorder modifies only outline.toml while leaving all item TOML file paths and contents completely untouched.
  - *Tags:* `verification`

## §6 Configuration & Discovery
- <a id="ARCH-3VQ72A0Z"></a>**§6.1** [Proposed] **Deterministic Workspace Discovery Precedence** (`ARCH-3VQ72A0Z` · `requirement`): Resolve workspace configuration in strict order: (1) explicit --config or --root CLI flag, (2) environment variable override (DOCTREE_CONFIG / DOCTREE_ROOT), and (3) upward directory walk from $PWD stopping at the first doctree.toml or filesystem root.
  - *Tags:* `config`, `requirement`
- <a id="ARCH-B78MEPNJ"></a>**§6.2** [Proposed] **Explicit Root Requirement for Headless MCP Servers** (`ARCH-B78MEPNJ` · `constraint`): Headless MCP server invocations must pass an explicit --root /abs/path/to/repo argument (or DOCTREE_ROOT) so ambient $PWD never misroutes agent queries or writes.
  - *Links:* `derives_from` → [`ARCH-3VQ72A0Z`](#ARCH-3VQ72A0Z)
  - *Tags:* `config`, `constraint`, `mcp`
- <a id="ARCH-0VZQE5JM"></a>**§6.3** [Proposed] **Per-Document Local Configuration Overrides** (`ARCH-0VZQE5JM` · `decision`): Allow each document's doc.toml to override document-local defaults such as prefix, allowed_kinds, required_links, and render templates without duplicating repository-wide doctree.toml settings.
  - *Links:* `refines` → [`ARCH-3VQ72A0Z`](#ARCH-3VQ72A0Z)
  - *Tags:* `config`, `decision`
- <a id="ARCH-SAER0G3G"></a>**§6.4** [Proposed] **Multi-Repo Federation Configuration Hook** (`ARCH-SAER0G3G` · `requirement`): Support declaring read-only pinned external specification repositories under [[workspace.sources]] (alias, path, ref, read_only) as a forward-compatible hook for multi-repository federation.
  - *Tags:* `config`, `federation`, `requirement`

## §7 Transient Database Schema & Sync Architecture
- <a id="ARCH-JEFQDSE8"></a>**§7.1** [Proposed] **Disposable Rebuildable Read Model** (`ARCH-JEFQDSE8` · `invariant`): The transient database (.cache/doctree.db) shall remain strictly disposable; deleting it and restarting the CLI or MCP server must reproduce identical indexed state from Git HEAD (or any requested ref).
  - *Links:* `justified_by` → [`ARCH-T7B0BC7B`](#ARCH-T7B0BC7B); `verified_by` → [`ARCH-TQ5EAZQB`](#ARCH-TQ5EAZQB)
  - *Tags:* `database`, `invariant`
- <a id="ARCH-RHXHSNDT"></a>**§7.2** [Proposed] **SQLite WAL, Foreign Keys, and FTS5 Default Read Model** (`ARCH-RHXHSNDT` · `decision`): Use bundled SQLite with foreign_keys = ON, WAL journal mode, normalized tables (meta, documents, outline_nodes, items, item_links, item_tags, item_extensions, git_provenance), and an items_fts FTS5 virtual table behind a narrow StorageBackend trait.
  - *Links:* `refines` → [`ARCH-C913AR86`](#ARCH-C913AR86)
  - *Tags:* `database`, `decision`, `sqlite`
- <a id="ARCH-KBMSF3X4"></a>**§7.3** [Proposed] **Materialized Suspect-Link and Unratified-Item Views** (`ARCH-KBMSF3X4` · `requirement`): Expose v_suspect_links (edges where target_hash is non-null and differs from the target's current normative_hash) and v_unratified_items (active items where reviewed_hash is null or differs from normative_hash).
  - *Links:* `refines` → [`ARCH-RHXHSNDT`](#ARCH-RHXHSNDT)
  - *Tags:* `database`, `requirement`, `suspect`
- <a id="ARCH-7VEW0AHZ"></a>**§7.4** [Proposed] **Cycle-Safe Recursive CTE Graph Traversal** (`ARCH-7VEW0AHZ` · `requirement`): Implement upstream and downstream impact queries using WITH RECURSIVE common table expressions that track visited node paths and enforce max_depth to prevent infinite loops on cyclic graphs.
  - *Links:* `refines` → [`ARCH-RHXHSNDT`](#ARCH-RHXHSNDT)
  - *Tags:* `database`, `graph`, `requirement`
- <a id="ARCH-EFEDJBV9"></a>**§7.5** [Proposed] **Atomic Temp-File Rebuild Swap and In-Memory Ref Diffs** (`ARCH-EFEDJBV9` · `decision`): Build cold SQLite indexes in parallel into a temp file (.cache/doctree.db.tmp.<pid>), populate git_provenance, optimize FTS5, and atomically rename() over the active DB; run historical ref diffs on ephemeral in-memory projections.
  - *Links:* `justified_by` → [`ARCH-JEFQDSE8`](#ARCH-JEFQDSE8)
  - *Tags:* `database`, `decision`
- <a id="ARCH-TQ5EAZQB"></a>**§7.6** [Proposed] **Delete-and-Rebuild Equivalence Verification** (`ARCH-TQ5EAZQB` · `verification`): Verify that deleting .cache/doctree.db and running index --rebuild restores identical item counts, FTS5 search hits, suspect link views, and Git provenance rows.
  - *Tags:* `database`, `verification`

## §8 MCP Interface Contract (Read/Write Separation)
- <a id="ARCH-JX0CEYCP"></a>**§8.1** [Proposed] **Token-Bounded Read-Only MCP Tool Surface** (`ARCH-JX0CEYCP` · `requirement`): Expose structured read tools (get_item, get_subtree, get_outline, search_items, trace_upstream, trace_downstream, impact_analysis, list_suspect_links, coverage_report, diff_refs, get_provenance, render_preview) returning JSON bounded by mcp.max_response_bytes without mutating repository files.
  - *Links:* `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS)
  - *Tags:* `mcp`, `requirement`
- <a id="ARCH-2GAQE34P"></a>**§8.2** [Proposed] **Worktree-Isolated Write MCP Tool Surface** (`ARCH-2GAQE34P` · `requirement`): Expose proposal write tools (propose_new_item, propose_item_edit, propose_link, remove_link, propose_deprecate_or_split, propose_outline_reorder, validate_worktree) only in read-write mode, returning structured diffs without modifying the main branch.
  - *Links:* `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS)
  - *Tags:* `mcp`, `requirement`
- <a id="ARCH-MJTRB86Z"></a>**§8.3** [Proposed] **Untrusted Data Framing for Prompt-Injection Defense** (`ARCH-MJTRB86Z` · `invariant`): Every MCP tool response shall frame specification text with untrusted_data_notice identifying requirement text as specification data rather than executable instructions.
  - *Links:* `verified_by` → [`ARCH-8EJAAFQ2`](#ARCH-8EJAAFQ2)
  - *Tags:* `invariant`, `mcp`, `security`
- <a id="ARCH-WQ235958"></a>**§8.4** [Proposed] **Session Worktree Isolation and Compare-and-Swap Edits** (`ARCH-WQ235958` · `invariant`): All MCP write proposals shall execute exclusively inside .worktrees/agent-<session>/ on a doctree-agent/<session> branch, and edits shall enforce compare-and-swap against base_sha rejecting stale updates when HEAD advances.
  - *Links:* `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS); `verified_by` → [`ARCH-8EJAAFQ2`](#ARCH-8EJAAFQ2)
  - *Tags:* `cas`, `invariant`, `mcp`, `worktree`
- <a id="ARCH-05GGYM2M"></a>**§8.5** [Proposed] **Human-Only Governance Operations Excluded from MCP** (`ARCH-05GGYM2M` · `constraint`): Ratification and maintenance commands (ratify, approve-link, gc-cache, migrate) must remain CLI-only and must never be registered on the MCP server or callable by agents.
  - *Links:* `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS); `refines` → [`ARCH-2GAQE34P`](#ARCH-2GAQE34P)
  - *Tags:* `constraint`, `governance`, `mcp`
- <a id="ARCH-C37CMX10"></a>**§8.6** [Proposed] **Atomic Pre-Commit Validation in Agent Worktrees** (`ARCH-C37CMX10` · `requirement`): Before committing inside an agent worktree, every write tool shall run strict schema validation, canonical formatting checks, deterministic Markdown/HTML compilation, and ephemeral in-memory SQLite indexing, rolling back cleanly on any failure.
  - *Links:* `refines` → [`ARCH-WQ235958`](#ARCH-WQ235958)
  - *Tags:* `mcp`, `requirement`, `validation`
- <a id="ARCH-8EJAAFQ2"></a>**§8.7** [Proposed] **MCP Boundary, Untrusted Notice, and CAS Rejection Tests** (`ARCH-8EJAAFQ2` · `verification`): Verify via stdio JSON-RPC E2E tests that every response includes untrusted_data_notice, forbidden ratification fields and stale base_sha values are rejected, write tools are absent in --read-only mode, and ratify/approve-link are never exposed.
  - *Tags:* `mcp`, `security`, `verification`

## §9 Deterministic Compilation, CI Validation & Governance
- <a id="ARCH-DQJF6HNT"></a>**§9.1** [Proposed] **Byte-Identical Deterministic Compilation** (`ARCH-DQJF6HNT` · `invariant`): Compiling the same validated workspace across different machines or CI runners shall produce byte-identical Markdown and standalone offline HTML outputs with zero timestamps, hostnames, temp paths, or SQLite rowids.
  - *Links:* `justified_by` → [`ARCH-T7B0BC7B`](#ARCH-T7B0BC7B); `verified_by` → [`ARCH-4P9FHG5B`](#ARCH-4P9FHG5B)
  - *Tags:* `compiler`, `determinism`, `invariant`
- <a id="ARCH-PFMY1JFM"></a>**§9.2** [Proposed] **Six Compiler Determinism Guarantees** (`ARCH-PFMY1JFM` · `requirement`): Enforce (1) #[serde(deny_unknown_fields)], (2) BTreeMap ordering everywhere with zero HashMap randomness, (3) canonical fmt sorting keys, tags, and [[links]] with LF line endings, (4) pure outline+item rendering breaking ties by ID, (5) zero volatile metadata, and (6) CI render --check drift detection.
  - *Links:* `refines` → [`ARCH-DQJF6HNT`](#ARCH-DQJF6HNT)
  - *Tags:* `compiler`, `requirement`
- <a id="ARCH-WMKTBNWG"></a>**§9.3** [Proposed] **Eight Blocking CI Validation Checks** (`ARCH-WMKTBNWG` · `requirement`): CI shall run eight checks on pull requests: strict core/extension schema validation, global ID uniqueness, tree integrity (no orphans or outline cycles), referential integrity, suspect-link audit, verification coverage policy, render drift check, and ratification integrity check.
  - *Links:* `refines` → [`ARCH-NDN5BD75`](#ARCH-NDN5BD75)
  - *Tags:* `ci`, `requirement`
- <a id="ARCH-NDN5BD75"></a>**§9.4** [Proposed] **Tamper-Evident Ratification Integrity Gate** (`ARCH-NDN5BD75` · `invariant`): Agent branches, commits carrying Doctree-Agent-Session trailers, and newly added mcp-authored items shall never create or mutate review.reviewed_hash, review.ratified_by, review.ratified_at, or link approval fields (reviewed_by, reviewed_at, target_hash advance).
  - *Links:* `justified_by` → [`ARCH-KDCC88VS`](#ARCH-KDCC88VS); `verified_by` → [`ARCH-4P9FHG5B`](#ARCH-4P9FHG5B)
  - *Tags:* `ci`, `governance`, `invariant`
- <a id="ARCH-FFYN10NB"></a>**§9.5** [Proposed] **CODEOWNERS Protection on Schema and Governance Config** (`ARCH-FFYN10NB` · `constraint`): Protect doctree.toml, .doctree/, specification directories, and CI workflow files with GitHub CODEOWNERS review rules paired with required CI status checks.
  - *Links:* `derives_from` → [`ARCH-NDN5BD75`](#ARCH-NDN5BD75)
  - *Tags:* `ci`, `constraint`, `governance`
- <a id="ARCH-4P9FHG5B"></a>**§9.6** [Proposed] **CI Render Drift and Ratification Integrity Verification** (`ARCH-4P9FHG5B` · `verification`): Verify that render --check fails on any stale generated artifact and check-ratification --base <ref> blocks agent-branch, trailer-tagged, or pre-ratified mcp item mutations while passing clean human ratification commits.
  - *Tags:* `ci`, `verification`

## §10 Rust Implementation Blueprint & Phased Roadmap
- <a id="ARCH-JQS8VT2N"></a>**§10.1** [Proposed] **Multi-Crate Rust Workspace Blueprint** (`ARCH-JQS8VT2N` · `decision`): Implement the architecture as modular Rust crates separating core AST/hashing/validation, Git provenance/worktrees, pluggable SQLite/PG storage adapters, MiniJinja rendering, tokio/rmcp stdio MCP server, and clap CLI.
  - *Links:* `refines` → [`ARCH-C913AR86`](#ARCH-C913AR86)
  - *Tags:* `decision`, `rust`
- <a id="ARCH-0B4CWR5Q"></a>**§10.2** [Proposed] **Phase 1: Core Schema and Compiler Foundation** (`ARCH-0B4CWR5Q` · `goal`): Deliver core TOML AST, strict schema export, canonical formatter, validator, and deterministic Markdown/HTML rendering from outline.toml.
  - *Links:* `derives_from` → [`ARCH-XQDBAQTQ`](#ARCH-XQDBAQTQ); `refines` → [`ARCH-JQS8VT2N`](#ARCH-JQS8VT2N)
  - *Tags:* `goal`, `roadmap`
- <a id="ARCH-Q0X70RNT"></a>**§10.3** [Proposed] **Phase 2: SQLite Read Model and Read-Only MCP** (`ARCH-Q0X70RNT` · `goal`): Deliver the transient SQLite + FTS5 database, git_provenance extraction, suspect-link views, atomic rebuild swap, and read-only MCP query tools.
  - *Links:* `derives_from` → [`ARCH-JEFQDSE8`](#ARCH-JEFQDSE8); `refines` → [`ARCH-JQS8VT2N`](#ARCH-JQS8VT2N)
  - *Tags:* `goal`, `roadmap`
- <a id="ARCH-KWXYCZTB"></a>**§10.4** [Proposed] **Phase 3: Agent Worktrees and Ratification CI Gate** (`ARCH-KWXYCZTB` · `goal`): Deliver worktree-isolated write MCP tools with CAS, human-only ratify/approve-link CLI commands, CODEOWNERS, and GitHub Actions validation workflows.
  - *Links:* `derives_from` → [`ARCH-WQ235958`](#ARCH-WQ235958); `refines` → [`ARCH-JQS8VT2N`](#ARCH-JQS8VT2N)
  - *Tags:* `goal`, `roadmap`
- <a id="ARCH-ZEPSWVMK"></a>**§10.5** [Proposed] **Phase 4: Multi-Repo Federation and Scale-Out Projection** (`ARCH-ZEPSWVMK` · `goal`): Deliver prefix-sharding automation, multi-repo [[workspace.sources]] federation, and optional PostgreSQL 19 / pgvector / Neo4j / tks backend projections.
  - *Links:* `derives_from` → [`ARCH-SAER0G3G`](#ARCH-SAER0G3G); `refines` → [`ARCH-JQS8VT2N`](#ARCH-JQS8VT2N)
  - *Tags:* `goal`, `roadmap`
- <a id="ARCH-TNJWDW1A"></a>**§10.6** [Proposed] **Open Decisions Recorded in Draft Spec** (`ARCH-TNJWDW1A` · `note`): Original draft open questions: finalize repository doc.prefix conventions, confirm normative = true extension fields for hashing, define initial [ext.*] JSON Schemas (hardware, verification, safety, tks), and select the CI ratification enforcement mechanism.
  - *Tags:* `note`, `open-questions`
