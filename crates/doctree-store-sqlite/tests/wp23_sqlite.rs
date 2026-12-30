//! Comprehensive WP-2.3 tests for `doctree-store-sqlite`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;

use doctree_core::{ItemKind, ItemStatus, compute_normative_hash, load_workspace};
use doctree_git::test_support::TempGitRepo;
use doctree_store::{SearchQuery, StorageBackend};
use doctree_store_sqlite::{
    SCHEMA_VERSION, SqliteBackend, SyncMode, build_in_memory_at_ref,
    build_in_memory_from_workspace, open_or_sync, rebuild_db, sync_db,
};
use rusqlite::Connection;
use tempfile::TempDir;

fn vision_fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/vision")
        .canonicalize()
        .expect("canonicalize examples/vision")
}

fn dump_table_snapshot(db_path: &Path) -> BTreeMap<String, Vec<String>> {
    let conn = Connection::open(db_path).expect("open db for snapshot");
    let queries = [
        (
            "documents",
            "SELECT doc_id || '|' || prefix || '|' || title || '|' || path \
             FROM documents ORDER BY doc_id",
        ),
        (
            "items",
            "SELECT id || '|' || doc_id || '|' || kind || '|' || status || '|' || title || '|' || \
                    normative_hash || '|' || COALESCE(reviewed_hash, '') || '|' || path \
             FROM items ORDER BY id",
        ),
        (
            "item_links",
            "SELECT src_id || '|' || relation || '|' || dst_id || '|' || COALESCE(target_hash, '') \
             FROM item_links ORDER BY src_id, relation, dst_id",
        ),
        (
            "item_tags",
            "SELECT item_id || '|' || tag FROM item_tags ORDER BY item_id, tag",
        ),
        (
            "item_extensions",
            "SELECT item_id || '|' || namespace || '|' || payload \
             FROM item_extensions ORDER BY item_id, namespace",
        ),
        (
            "outline_nodes",
            "SELECT node_id || '|' || doc_id || '|' || COALESCE(parent_id, '') || '|' || \
                    COALESCE(item_id, '') || '|' || COALESCE(display_num, '') || '|' || \
                    depth || '|' || sort_order || '|' || node_type \
             FROM outline_nodes ORDER BY doc_id, sort_order, node_id",
        ),
        (
            "v_suspect_links",
            "SELECT src_id || '|' || relation || '|' || dst_id || '|' || target_hash || '|' || \
                    current_target_hash \
             FROM v_suspect_links ORDER BY src_id, relation, dst_id",
        ),
        (
            "v_unratified_items",
            "SELECT id || '|' || doc_id || '|' || kind || '|' || status || '|' || \
                    normative_hash || '|' || COALESCE(reviewed_hash, '') \
             FROM v_unratified_items ORDER BY id",
        ),
    ];

    let mut snapshot = BTreeMap::new();
    for (name, sql) in queries {
        let mut stmt = conn.prepare(sql).expect("prepare snapshot query");
        let rows: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .expect("query snapshot")
            .map(|r| r.expect("read snapshot row"))
            .collect();
        snapshot.insert(name.to_owned(), rows);
    }
    snapshot
}

fn assert_sqlite_healthy(db_path: &Path) {
    let conn = Connection::open(db_path).expect("open db for integrity check");
    let integrity: String = conn
        .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
        .expect("run integrity_check");
    assert_eq!(integrity, "ok", "PRAGMA integrity_check must return 'ok'");

    let mut fk_stmt = conn
        .prepare("PRAGMA foreign_key_check;")
        .expect("prepare foreign_key_check");
    let fk_violations: Vec<String> = fk_stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("run foreign_key_check")
        .map(|r| r.expect("read fk row"))
        .collect();
    assert!(
        fk_violations.is_empty(),
        "expected zero foreign key violations, got: {fk_violations:?}"
    );
}

#[test]
fn integrity_check_and_disposable_rebuild_identical() {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_fixture_root(), "");
    repo.commit_all("initial vision fixture");

    let db_path = repo.path().join(".cache/doctree.db");
    let (backend, summary) = open_or_sync(repo.path(), &db_path).expect("initial open_or_sync");
    assert_eq!(summary.mode, SyncMode::Rebuilt);
    assert_eq!(summary.items_total, 5);
    assert_eq!(summary.suspect_links, 0);
    assert_eq!(summary.unratified_items, 0);
    assert_sqlite_healthy(&db_path);

    // Ensure no temp files remain after atomic rename.
    let cache_entries: Vec<String> = fs::read_dir(repo.path().join(".cache"))
        .expect("read .cache")
        .map(|e| {
            e.expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        !cache_entries.iter().any(|n| n.contains(".tmp.")),
        "unexpected temp files left in .cache: {cache_entries:?}"
    );

    // Snapshot #1.
    let snapshot_1 = dump_table_snapshot(&db_path);
    let item_with_ext = backend
        .get_item("PV-7K2M9P4X", true)
        .expect("get_item with ext")
        .expect("PV-7K2M9P4X present");
    assert!(item_with_ext.ext.contains_key("hardware"));
    assert_eq!(item_with_ext.display_num.as_deref(), Some("§3.1"));
    assert_eq!(item_with_ext.node_id.as_deref(), Some("sec-invariants"));
    assert!(item_with_ext.last_commit_sha.is_some());

    let item_no_ext = backend
        .get_item("PV-7K2M9P4X", false)
        .expect("get_item without ext")
        .expect("PV-7K2M9P4X present");
    assert!(item_no_ext.ext.is_empty());

    let outline = backend.get_outline("vision").expect("get_outline");
    assert!(outline.iter().any(|n| n.node_id == "sec-dod"));
    assert!(outline.iter().any(|n| n.node_id == "sec-dod-matrix"));

    // PV-9R4T6W1N appears directly under sec-dod AND in child subsection sec-dod-matrix.
    let direct_only = backend
        .get_subtree("sec-dod", Some(0), 10, 0)
        .expect("get_subtree depth 0");
    assert_eq!(direct_only.total, 1);
    assert_eq!(direct_only.items[0].id, "PV-9R4T6W1N");

    let recursive_sub = backend
        .get_subtree("sec-dod", Some(1), 1, 0)
        .expect("get_subtree depth 1 page 1");
    assert_eq!(recursive_sub.total, 2);
    assert_eq!(recursive_sub.items.len(), 1);
    assert_eq!(recursive_sub.next_offset, Some(1));

    let coverage = backend.coverage_report(None).expect("coverage_report");
    assert_eq!(coverage.total_items, 5);
    assert_eq!(coverage.missing_verification, Vec::<String>::new());
    assert_eq!(coverage.orphan_items, Vec::<String>::new());
    assert_eq!(coverage.suspect_link_count, 0);
    assert_eq!(coverage.unratified_count, 0);

    let prov = backend
        .get_provenance("PV-7K2M9P4X")
        .expect("get_provenance")
        .expect("provenance exists");
    assert_eq!(prov.origin_author, "@lead-architect");
    assert_eq!(prov.contributors, vec!["@systems-eng"]);
    assert_eq!(prov.external_sources.len(), 1);
    assert!(prov.first_commit_sha.is_some());
    assert_eq!(prov.first_commit_sha, prov.last_commit_sha);

    drop(backend);

    // Delete DB completely and rebuild via open_or_sync.
    fs::remove_file(&db_path).expect("delete doctree.db");
    assert!(!db_path.exists());

    let (_backend2, summary2) = open_or_sync(repo.path(), &db_path).expect("rebuild after delete");
    assert_eq!(summary2.mode, SyncMode::Rebuilt);
    assert_sqlite_healthy(&db_path);

    let snapshot_2 = dump_table_snapshot(&db_path);
    assert_eq!(
        snapshot_1, snapshot_2,
        "deleted & rebuilt DB must produce identical table/view snapshots"
    );
}

#[test]
fn incremental_sync_edit_add_remove_and_config_fallback() {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_fixture_root(), "");
    repo.commit_all("initial");

    let db_path = repo.path().join(".cache/doctree.db");
    let first = rebuild_db(repo.path(), &db_path).expect("initial rebuild");
    assert_eq!(first.mode, SyncMode::Rebuilt);

    // 1. No-op sync.
    let noop = sync_db(repo.path(), &db_path).expect("noop sync");
    assert_eq!(noop.mode, SyncMode::UpToDate);
    assert_eq!(noop.items_added, 0);
    assert_eq!(noop.items_updated, 0);
    assert_eq!(noop.items_removed, 0);

    // 2. Cosmetic edit (add tag) to existing item triggers incremental update.
    let pv_path = "docs/vision/items/3F/PV-3F9A2K7M.toml";
    let orig_pv = fs::read_to_string(repo.path().join(pv_path)).expect("read PV-3F9A2K7M");
    let edited_pv = orig_pv.replace(
        "tags = [\"catastrophic-forgetting\", \"continual-learning\", \"offline-training\"]",
        "tags = [\"catastrophic-forgetting\", \"continual-learning\", \"offline-training\", \"incremental-tag\"]",
    );
    repo.write_file(pv_path, &edited_pv);

    let inc_edit = sync_db(repo.path(), &db_path).expect("incremental edit sync");
    assert_eq!(
        (
            inc_edit.mode,
            inc_edit.items_added,
            inc_edit.items_updated,
            inc_edit.items_removed
        ),
        (SyncMode::Incremental, 0, 1, 0)
    );

    let backend = SqliteBackend::open(&db_path).expect("open db");
    let hits = backend
        .search_items(&SearchQuery {
            query: "incremental-tag".to_owned(),
            doc: None,
            kind: None,
            status: None,
            tags: vec!["incremental-tag".to_owned()],
            limit: 10,
            offset: 0,
        })
        .expect("search edited tag");
    assert_eq!(hits.total, 1);
    assert_eq!(hits.hits[0].id, "PV-3F9A2K7M");
    drop(backend);

    // 3. Add a new item file (not yet placed in outline -> appears as orphan in coverage).
    verify_incremental_add_remove(&repo, &db_path);

    // 4. Modify doctree.toml -> must fall back to atomic full rebuild.
    let cfg_path = repo.path().join("doctree.toml");
    let orig_cfg = fs::read_to_string(&cfg_path).expect("read doctree.toml");
    let edited_cfg = orig_cfg.replace(
        "name = \"project-vision-specs\"",
        "name = \"project-vision-specs-v2\"",
    );
    repo.write_file("doctree.toml", &edited_cfg);

    let rebuilt = sync_db(repo.path(), &db_path).expect("config change triggers rebuild");
    assert_eq!(rebuilt.mode, SyncMode::Rebuilt);
    assert_sqlite_healthy(&db_path);

    // 5. Tamper with meta.schema_version -> must also fall back to atomic full rebuild.
    {
        let conn = Connection::open(&db_path).expect("open db to tamper schema_version");
        conn.execute(
            "UPDATE meta SET value = '999' WHERE key = 'schema_version'",
            [],
        )
        .expect("update schema_version");
    }
    let schema_rebuilt = sync_db(repo.path(), &db_path).expect("schema mismatch triggers rebuild");
    assert_eq!(schema_rebuilt.mode, SyncMode::Rebuilt);
    let backend = SqliteBackend::open(&db_path).expect("reopen db");
    assert_eq!(
        backend.meta_info().expect("meta_info").schema_version,
        SCHEMA_VERSION
    );
}

fn verify_incremental_add_remove(repo: &TempGitRepo, db_path: &Path) {
    let new_item_rel = "docs/vision/items/2H/PV-2H8K9M3N.toml";
    let new_item_toml = r#"#:schema ../../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-2H8K9M3N"
doc = "vision"
kind = "note"
status = "draft"
title = "Transient Sync Probe"
statement = "A synthetic draft item used to verify incremental sync insertion."
tags = ["sync-probe"]

[authorship]
origin_author = "@tester"
source_system = "human"
"#;
    repo.write_file(new_item_rel, new_item_toml);

    let inc_add = sync_db(repo.path(), db_path).expect("incremental add sync");
    assert_eq!(
        (
            inc_add.mode,
            inc_add.items_added,
            inc_add.items_updated,
            inc_add.items_removed,
            inc_add.items_total
        ),
        (SyncMode::Incremental, 1, 0, 0, 6)
    );

    let backend = SqliteBackend::open(db_path).expect("open db after add");
    assert!(
        backend
            .get_item("PV-2H8K9M3N", false)
            .expect("get added item")
            .is_some()
    );
    let cov = backend.coverage_report(None).expect("coverage after add");
    assert_eq!(cov.orphan_items, vec!["PV-2H8K9M3N"]);
    drop(backend);

    repo.remove_file(new_item_rel);
    let inc_rm = sync_db(repo.path(), db_path).expect("incremental remove sync");
    assert_eq!(
        (
            inc_rm.mode,
            inc_rm.items_added,
            inc_rm.items_updated,
            inc_rm.items_removed,
            inc_rm.items_total
        ),
        (SyncMode::Incremental, 0, 0, 1, 5)
    );

    let backend = SqliteBackend::open(db_path).expect("open db after remove");
    assert!(
        backend
            .get_item("PV-2H8K9M3N", false)
            .expect("get removed item")
            .is_none()
    );
    let rm_search = backend
        .search_items(&SearchQuery {
            query: "sync-probe".to_owned(),
            doc: None,
            kind: None,
            status: None,
            tags: Vec::new(),
            limit: 10,
            offset: 0,
        })
        .expect("search removed item");
    assert_eq!(rm_search.total, 0);
}

fn write_cycle_fixture(root: &Path) {
    fs::create_dir_all(root.join("docs/cycle/items")).expect("create items dir");
    fs::write(
        root.join("doctree.toml"),
        "[project]\nname = \"cycle-test\"\nschema_version = \"1.0\"\n\n\
         [documents.cycle]\npath = \"docs/cycle\"\nprefix = \"CY\"\n\n\
         [links.relations.depends_on]\nacyclic = false\npropagate_suspect = true\n",
    )
    .expect("write doctree.toml");
    fs::write(
        root.join("docs/cycle/outline.toml"),
        "schema_version = \"1.0\"\ndoc = \"cycle\"\ntitle = \"Cycle Test\"\n\n\
         [[nodes]]\nid = \"sec-all\"\nkind = \"section\"\ntitle = \"All\"\n\
         items = [\"CY-1111AAAA\", \"CY-2222BBBB\", \"CY-3333CCCC\"]\n",
    )
    .expect("write outline.toml");

    // Deliberate 3-cycle: A -> B -> C -> A, plus direct 2-cycle back-edge B -> A.
    let items = [
        (
            "CY-1111AAAA",
            "Node A",
            "Depends on B.",
            &["CY-2222BBBB"][..],
        ),
        (
            "CY-2222BBBB",
            "Node B",
            "Depends on C and A.",
            &["CY-1111AAAA", "CY-3333CCCC"][..],
        ),
        (
            "CY-3333CCCC",
            "Node C",
            "Depends on A.",
            &["CY-1111AAAA"][..],
        ),
    ];
    for (id, title, stmt, targets) in items {
        let mut body = format!(
            "schema_version = \"1.0\"\nid = \"{id}\"\ndoc = \"cycle\"\n\
             kind = \"requirement\"\nstatus = \"active\"\ntitle = \"{title}\"\n\
             statement = \"{stmt}\"\n\n[authorship]\norigin_author = \"@tester\"\n"
        );
        for target in targets {
            let _ = write!(
                body,
                "\n[[links]]\nrelation = \"depends_on\"\ntarget = \"{target}\"\n"
            );
        }
        let item_dir = root.join("docs/cycle/items").join(&id[3..5]);
        fs::create_dir_all(&item_dir).expect("create bucket");
        fs::write(item_dir.join(format!("{id}.toml")), body).expect("write item");
    }
}

#[test]
fn cycle_safe_recursive_ctes_terminate() {
    let dir = TempDir::new().expect("temp dir");
    let root = dir.path();
    write_cycle_fixture(root);

    let db_path = root.join(".cache/doctree.db");
    let (backend, _summary) = open_or_sync(root, &db_path).expect("build cycle db");

    // Downstream from A with huge max_depth must terminate cleanly without revisiting A.
    let down = backend
        .trace_downstream("CY-1111AAAA", Some("depends_on"), 50)
        .expect("trace_downstream cycle");
    let down_ids: Vec<&str> = down.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(down_ids, vec!["CY-2222BBBB", "CY-3333CCCC"]);
    assert_eq!(down[0].depth, 1);
    assert_eq!(down[1].depth, 2);

    // Upstream from A with huge max_depth must terminate cleanly without revisiting A.
    let up = backend
        .trace_upstream("CY-1111AAAA", Some("depends_on"), 50)
        .expect("trace_upstream cycle");
    let up_ids: Vec<&str> = up.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(up_ids, vec!["CY-2222BBBB", "CY-3333CCCC"]);
    assert_eq!(up[0].depth, 1);
    assert_eq!(up[1].depth, 1);

    // max_depth = 0 returns empty; unmatched relation filter returns empty.
    assert_eq!(
        backend
            .trace_downstream("CY-1111AAAA", None, 0)
            .expect("depth 0 downstream"),
        Vec::new()
    );
    assert_eq!(
        backend
            .trace_upstream("CY-1111AAAA", None, 0)
            .expect("depth 0 upstream"),
        Vec::new()
    );
    assert_eq!(
        backend
            .trace_downstream("CY-1111AAAA", Some("verifies"), 10)
            .expect("filtered downstream"),
        Vec::new()
    );
}

#[test]
fn fts5_search_escaping_and_filters() {
    let dir = TempDir::new().expect("temp dir");
    let db_path = dir.path().join(".cache/doctree.db");
    let (backend, _) = open_or_sync(&vision_fixture_root(), &db_path).expect("build vision db");

    // Hyphenated ID must never trigger FTS5 NOT/minus syntax error.
    let id_page = backend
        .search_items(&SearchQuery {
            query: "PV-7K2M9P4X".to_owned(),
            doc: None,
            kind: None,
            status: None,
            tags: Vec::new(),
            limit: 10,
            offset: 0,
        })
        .expect("search hyphenated ID");
    assert_eq!(id_page.total, 1);
    assert_eq!(id_page.hits[0].id, "PV-7K2M9P4X");
    assert!(id_page.hits[0].rank.is_some());

    // Special syntax chars, quotes, colons, and FTS5 operators must not error.
    for tricky in [
        "title:homeostasis",
        "\"unclosed quote",
        "AND OR NOT NEAR",
        "((fixed memory))",
        "homeostasis -unbounded",
        "---",
        "\"\"\"",
        "a\"b:c*()",
    ] {
        let res = backend.search_items(&SearchQuery {
            query: tricky.to_owned(),
            doc: None,
            kind: None,
            status: None,
            tags: Vec::new(),
            limit: 10,
            offset: 0,
        });
        assert!(
            res.is_ok(),
            "FTS5 query '{tricky}' failed unexpectedly: {:?}",
            res.err()
        );
    }

    // Multi-word ranked query with kind/doc/status/tags filters.
    let multi = backend
        .search_items(&SearchQuery {
            query: "memory envelope".to_owned(),
            doc: Some("vision".to_owned()),
            kind: Some(ItemKind::Invariant),
            status: Some(ItemStatus::Active),
            tags: vec!["homeostasis".to_owned()],
            limit: 10,
            offset: 0,
        })
        .expect("multi-word filtered search");
    assert_eq!(multi.total, 1);
    assert_eq!(multi.hits[0].id, "PV-7K2M9P4X");

    // Empty query lists filtered items deterministically with pagination.
    let empty_all = backend
        .search_items(&SearchQuery {
            query: String::new(),
            doc: Some("vision".to_owned()),
            kind: None,
            status: Some(ItemStatus::Active),
            tags: Vec::new(),
            limit: 2,
            offset: 0,
        })
        .expect("empty query search");
    assert_eq!(empty_all.total, 4);
    assert_eq!(empty_all.hits.len(), 2);
    assert_eq!(empty_all.next_offset, Some(2));
}

#[test]
fn suspect_links_and_unratified_views_fire_after_mutation() {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_fixture_root(), "");
    repo.commit_all("baseline");

    let db_path = repo.path().join(".cache/doctree.db");
    let (backend, summary) = open_or_sync(repo.path(), &db_path).expect("initial sync");
    assert_eq!(summary.suspect_links, 0);
    assert_eq!(summary.unratified_items, 0);
    drop(backend);

    // Mutate PV-7K2M9P4X statement WITHOUT advancing reviewed_hash or PV-9R4T6W1N's target_hash.
    let item_rel = "docs/vision/items/7K/PV-7K2M9P4X.toml";
    let orig = fs::read_to_string(repo.path().join(item_rel)).expect("read PV-7K2M9P4X");
    let mutated = orig.replace(
        "The core must operate indefinitely within a fixed memory and compute envelope—",
        "The core must operate indefinitely within a strictly bounded memory and compute envelope—",
    );
    assert_ne!(orig, mutated);
    repo.write_file(item_rel, &mutated);

    // Recompute expected normative hash via doctree-core.
    let ws = load_workspace(repo.path()).expect("reload workspace");
    let loaded_item = ws.item("PV-7K2M9P4X").expect("find mutated item");
    let expected_new_hash = compute_normative_hash(&loaded_item.item, &ws.config);
    assert_ne!(
        expected_new_hash,
        loaded_item
            .item
            .review
            .as_ref()
            .and_then(|r| r.reviewed_hash.as_deref())
            .unwrap_or("")
    );

    let sync_summary = sync_db(repo.path(), &db_path).expect("sync after mutation");
    assert_eq!(sync_summary.mode, SyncMode::Incremental);
    assert_eq!(sync_summary.suspect_links, 1);
    assert_eq!(sync_summary.unratified_items, 1);

    let backend = SqliteBackend::open(&db_path).expect("reopen db");
    let suspects = backend
        .list_suspect_links(Some("vision"), 10, 0)
        .expect("list_suspect_links");
    assert_eq!(suspects.len(), 1);
    assert_eq!(suspects[0].src_id, "PV-9R4T6W1N");
    assert_eq!(suspects[0].relation, "verifies");
    assert_eq!(suspects[0].dst_id, "PV-7K2M9P4X");
    assert_eq!(suspects[0].current_target_hash, expected_new_hash);

    let unratified = backend
        .list_unratified_items(Some("vision"), 10, 0)
        .expect("list_unratified_items");
    assert_eq!(unratified.len(), 1);
    assert_eq!(unratified[0].id, "PV-7K2M9P4X");
    assert_eq!(unratified[0].normative_hash, expected_new_hash);

    // trace_upstream on PV-7K2M9P4X must flag the incoming `verifies` edge as suspect!
    let upstream = backend
        .trace_upstream("PV-7K2M9P4X", Some("verifies"), 2)
        .expect("trace_upstream suspect");
    assert_eq!(upstream.len(), 1);
    assert_eq!(upstream[0].id, "PV-9R4T6W1N");
    assert!(upstream[0].is_suspect);

    // trace_downstream from PV-9R4T6W1N must also flag the outgoing `verifies` edge as suspect!
    let downstream = backend
        .trace_downstream("PV-9R4T6W1N", Some("verifies"), 2)
        .expect("trace_downstream suspect");
    assert_eq!(downstream.len(), 1);
    assert_eq!(downstream[0].id, "PV-7K2M9P4X");
    assert!(downstream[0].is_suspect);
}

#[test]
fn in_memory_at_ref_and_from_workspace() {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_fixture_root(), "");
    let v1_sha = repo.commit_all("v1 baseline");
    repo.tag("v1.0");

    // Mutate working tree (and commit v2) — v1.0 tag projection must still see v1!
    let item_rel = "docs/vision/items/3F/PV-3F9A2K7M.toml";
    let orig = fs::read_to_string(repo.path().join(item_rel)).expect("read PV-3F9A2K7M");
    let v2 = orig.replace("Train Once, Freeze Forever", "Train Once, Freeze Always");
    repo.write_file(item_rel, &v2);
    repo.commit_all("v2 title change");

    let mem_v1 = build_in_memory_at_ref(repo.path(), "v1.0").expect("build in-memory at v1.0");
    assert!(mem_v1.db_path().is_none());
    let item_v1 = mem_v1
        .get_item("PV-3F9A2K7M", false)
        .expect("get v1 item")
        .expect("present in v1");
    assert_eq!(item_v1.title, "Train Once, Freeze Forever");
    let prov_v1 = mem_v1
        .get_provenance("PV-3F9A2K7M")
        .expect("prov v1")
        .expect("prov present");
    assert_eq!(prov_v1.first_commit_sha.as_deref(), Some(v1_sha.as_str()));

    let mem_head = build_in_memory_at_ref(repo.path(), "HEAD").expect("build in-memory at HEAD");
    let item_head = mem_head
        .get_item("PV-3F9A2K7M", false)
        .expect("get head item")
        .expect("present in head");
    assert_eq!(item_head.title, "Train Once, Freeze Always");

    // Verify zero .cache directory was created on disk by in-memory projections.
    assert!(!repo.path().join(".cache").exists());

    // Also verify build_in_memory_from_workspace.
    let ws = load_workspace(repo.path()).expect("load workspace");
    let mem_ws =
        build_in_memory_from_workspace(&ws, None, &BTreeMap::new()).expect("in-memory from ws");
    assert_eq!(mem_ws.coverage_report(None).expect("cov").total_items, 5);
}

#[test]
fn concurrent_readers_survive_atomic_rename_swap() {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_fixture_root(), "");
    repo.commit_all("baseline");

    let db_path = repo.path().join(".cache/doctree.db");
    rebuild_db(repo.path(), &db_path).expect("initial rebuild");

    let shared_reader = Arc::new(SqliteBackend::open(&db_path).expect("open shared reader"));
    let barrier = Arc::new(Barrier::new(5));

    let mut handles = Vec::new();
    for _ in 0..4 {
        let reader = Arc::clone(&shared_reader);
        let db_path_c = db_path.clone();
        let barrier_c = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            barrier_c.wait();
            for i in 0..40 {
                // Alternate between existing pinned handle and newly opened handles during swap.
                if i % 2 == 0 {
                    let item = reader
                        .get_item("PV-7K2M9P4X", true)
                        .expect("pinned reader query failed")
                        .expect("item missing on pinned handle");
                    assert_eq!(item.id, "PV-7K2M9P4X");
                } else {
                    let fresh = SqliteBackend::open(&db_path_c).expect("fresh open during swap");
                    let cov = fresh
                        .coverage_report(None)
                        .expect("fresh reader coverage failed");
                    assert_eq!(cov.total_items, 5);
                }
            }
        }));
    }

    let root_c = repo.path().to_path_buf();
    let db_path_w = db_path.clone();
    let barrier_w = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        barrier_w.wait();
        for _ in 0..10 {
            let summary = rebuild_db(&root_c, &db_path_w).expect("concurrent rebuild failed");
            assert_eq!(summary.items_total, 5);
        }
    });

    writer.join().expect("writer thread panicked");
    for h in handles {
        h.join().expect("reader thread panicked");
    }

    // Reloading shared reader should cleanly swap to latest inode.
    shared_reader.reload().expect("reload after swaps");
    assert_eq!(
        shared_reader
            .coverage_report(None)
            .expect("coverage after reload")
            .total_items,
        5
    );
    assert_sqlite_healthy(&db_path);
}
