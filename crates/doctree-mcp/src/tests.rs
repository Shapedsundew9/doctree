//! Unit tests for `doctree-mcp` envelope truncation, tool registration, and impact analysis.

use std::fs;
use std::path::{Path, PathBuf};

use doctree_core::{compute_normative_hash, load_workspace};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::envelope::{UNTRUSTED_DATA_NOTICE, serialized_len, wrap_envelope};
use crate::server::DoctreeMcpServer;

const EXPECTED_READ_TOOLS: &[&str] = &[
    "coverage_report",
    "diff_refs",
    "get_item",
    "get_outline",
    "get_provenance",
    "get_subtree",
    "impact_analysis",
    "list_suspect_links",
    "prepare_source_document",
    "read_source_section",
    "render_preview",
    "search_items",
    "trace_downstream",
    "trace_upstream",
];

const FORBIDDEN_WRITE_TOOLS: &[&str] = &[
    "propose_batch",
    "propose_deprecate_or_split",
    "propose_document",
    "propose_item_edit",
    "propose_link",
    "propose_new_item",
    "propose_outline_reorder",
    "remove_link",
    "validate_worktree",
];

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create destination dir");
    for entry in fs::read_dir(src).expect("read source dir") {
        let entry = entry.expect("dir entry");
        let file_type = entry.file_type().expect("file type");
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            if entry.file_name() == ".cache" || entry.file_name() == ".worktrees" {
                continue;
            }
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).expect("copy file");
        }
    }
}

fn copy_vision_fixture() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    let dst = tmp.path().join("vision");
    copy_dir_recursive(&src, &dst);
    let canon = dst.canonicalize().expect("canonicalize fixture");
    (tmp, canon)
}

#[test]
fn envelope_passes_small_payload_untruncated() {
    let payload = json!({
        "id": "PV-7K2M9P4X",
        "title": "Bounded Resource Homeostasis",
    });

    let env = wrap_envelope(&payload, 4096, None).expect("wrap envelope");
    let raw = serde_json::to_string(&env).expect("serialize");
    let reparsed: Value = serde_json::from_str(&raw).expect("valid JSON");

    assert_eq!(reparsed["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    assert_eq!(reparsed["truncated"], false);
    assert_eq!(reparsed["data"], payload);
    assert_eq!(reparsed["bytes_returned"].as_u64(), Some(raw.len() as u64));
    assert!(reparsed.get("next_offset").is_none());
}

#[test]
fn envelope_shrinks_paginated_list_payload_cleanly() {
    let items: Vec<Value> = (0..40)
        .map(|i| {
            json!({
                "id": format!("PV-{i:08}"),
                "title": format!("Item number {i}"),
                "statement": "This is a deterministic specification claim for truncation testing.",
            })
        })
        .collect();
    let payload = json!({
        "offset": 5,
        "limit": 40,
        "total": 100,
        "next_offset": 45,
        "items": items,
    });

    let cap = 700;
    let env = wrap_envelope(&payload, cap, Some(5)).expect("wrap truncated envelope");
    let raw = serde_json::to_string(&env).expect("serialize");
    let reparsed: Value = serde_json::from_str(&raw).expect("valid JSON");

    assert_eq!(reparsed["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    assert_eq!(reparsed["truncated"], true);
    let bytes_returned = reparsed["bytes_returned"].as_u64().expect("bytes_returned");
    assert_eq!(bytes_returned, raw.len() as u64);
    assert!(raw.len() <= cap, "expected {} <= {cap}", raw.len());

    let kept = reparsed["data"]["items"].as_array().expect("items array");
    assert!(!kept.is_empty(), "should retain at least one item");
    assert!(kept.len() < 40, "should shrink item list");
    assert_eq!(
        reparsed["next_offset"].as_u64(),
        Some(5 + kept.len() as u64)
    );
    assert_eq!(
        reparsed["data"]["next_offset"].as_u64(),
        Some(5 + kept.len() as u64)
    );
}

#[test]
fn envelope_truncates_utf8_text_on_char_boundary() {
    let long_md = "Bounded — homeostasis ✓ ".repeat(80);
    let payload = json!({
        "doc": "vision",
        "markdown": long_md,
    });

    let cap = 350;
    let env = wrap_envelope(&payload, cap, None).expect("wrap text envelope");
    let raw = serde_json::to_string(&env).expect("serialize");
    let reparsed: Value = serde_json::from_str(&raw).expect("valid JSON");

    assert_eq!(reparsed["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    assert_eq!(reparsed["truncated"], true);
    assert!(raw.len() <= cap, "expected {} <= {cap}", raw.len());
    assert_eq!(reparsed["bytes_returned"].as_u64(), Some(raw.len() as u64));
    let md = reparsed["data"]["markdown"]
        .as_str()
        .expect("markdown string");
    assert!(md.len() < long_md.len());
    assert!(long_md.starts_with(md));
}

#[test]
fn envelope_shrinks_multi_array_payload_within_cap() {
    let mk_list = |prefix: &str| -> Vec<Value> {
        (0..15)
            .map(|i| json!({"id": format!("{prefix}-{i:04}"), "note": "sample change entry"}))
            .collect()
    };
    let payload = json!({
        "base_ref": "v1.0",
        "head_ref": "HEAD",
        "added": mk_list("ADD"),
        "modified_normative": mk_list("MOD"),
        "links_added": mk_list("LNK"),
    });

    let cap = 500;
    let env = wrap_envelope(&payload, cap, None).expect("wrap diff envelope");
    let actual_len = serialized_len(&env).expect("len");
    assert!(actual_len <= cap, "expected {actual_len} <= {cap}");
    assert_eq!(env["truncated"], true);
    assert_eq!(env["bytes_returned"].as_u64(), Some(actual_len as u64));
}

#[test]
fn read_only_registers_14_tools_and_read_write_registers_23_tools() {
    let (_tmp, root) = copy_vision_fixture();

    // Read-only mode: 14 read tools, 0 write tools.
    let read_only_server = DoctreeMcpServer::new(&root, true).expect("create read-only server");
    let read_only_tools = read_only_server.list_tool_names();
    let expected_read: Vec<String> = EXPECTED_READ_TOOLS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(read_only_tools, expected_read);
    for write_tool in FORBIDDEN_WRITE_TOOLS {
        assert!(
            !read_only_tools.iter().any(|t| t == write_tool),
            "unexpected write tool '{write_tool}' registered in read-only mode"
        );
    }

    // Read-write mode: 14 read tools + 9 write tools = 23 tools.
    let read_write_server = DoctreeMcpServer::new(&root, false).expect("create read-write server");
    let read_write_tools = read_write_server.list_tool_names();
    let mut expected_all: Vec<String> = EXPECTED_READ_TOOLS
        .iter()
        .chain(FORBIDDEN_WRITE_TOOLS.iter())
        .map(|s| (*s).to_owned())
        .collect();
    expected_all.sort();
    assert_eq!(read_write_tools.len(), 23);
    assert_eq!(read_write_tools, expected_all);
}

#[test]
fn rejects_relative_workspace_root() {
    let err = DoctreeMcpServer::new(Path::new("examples/vision"), true)
        .expect_err("relative root must fail");
    assert!(
        err.to_string().contains("absolute"),
        "unexpected error: {err}"
    );
}

#[test]
fn impact_analysis_predicts_suspect_edges_and_hash_delta_without_writing() {
    let (_tmp, root) = copy_vision_fixture();
    let item_path = root.join("docs/vision/items/7K/PV-7K2M9P4X.toml");
    let before_bytes = fs::read(&item_path).expect("read original item");

    let server = DoctreeMcpServer::new(&root, true).expect("create server");
    let ws = load_workspace(&root).expect("load workspace");
    let original_item = ws
        .loaded_items_by_id()
        .get("PV-7K2M9P4X")
        .copied()
        .expect("PV-7K2M9P4X exists");

    let proposed_stmt = "The core must stay within a strict 128 MiB ceiling and drop stale entries deterministically.";
    let mut candidate = original_item.item.clone();
    candidate.statement = proposed_stmt.to_owned();
    let expected_hash = compute_normative_hash(&candidate, &ws.config);
    assert_ne!(expected_hash, original_item.normative_hash);

    // Run impact analysis with proposed_statement.
    let result = server
        .compute_impact_analysis("PV-7K2M9P4X", Some(proposed_stmt), 3)
        .expect("impact analysis");

    assert_eq!(result.item.id, "PV-7K2M9P4X");
    assert_eq!(result.item.normative_hash, original_item.normative_hash);
    assert_eq!(
        result.item.proposed_normative_hash.as_deref(),
        Some(expected_hash.as_str())
    );
    assert!(result.item.normative_hash_changed);
    assert!(result.item.is_unratified);

    assert!(
        !result.newly_suspect_links.is_empty(),
        "expected PV-9R4T6W1N --verifies--> PV-7K2M9P4X to become newly suspect"
    );
    assert!(
        result.newly_suspect_links.iter().any(|e| {
            e.src_id == "PV-9R4T6W1N"
                && e.relation == "verifies"
                && e.dst_id == "PV-7K2M9P4X"
                && e.suspect
                && e.newly_suspect
                && e.reason.is_some()
        }),
        "missing expected suspect edge in {:?}",
        result.newly_suspect_links
    );
    assert!(
        !result.affected_sections.is_empty(),
        "expected affected outline sections"
    );

    // Verify no file was modified on disk.
    let after_bytes = fs::read(&item_path).expect("re-read item");
    assert_eq!(before_bytes, after_bytes);

    // Re-running with the unchanged statement produces no hash delta or newly suspect links.
    let unchanged = server
        .compute_impact_analysis("PV-7K2M9P4X", Some(&original_item.item.statement), 3)
        .expect("unchanged impact analysis");
    assert!(!unchanged.item.normative_hash_changed);
    assert_eq!(unchanged.newly_suspect_links, []);
}

#[test]
fn ensure_fresh_rebuilds_when_sqlite_cache_is_deleted() {
    let (_tmp, root) = copy_vision_fixture();
    let server = DoctreeMcpServer::new(&root, true).expect("create server");
    assert!(server.sqlite_path().exists());

    fs::remove_file(server.sqlite_path()).expect("delete cache db");
    assert!(!server.sqlite_path().exists());

    server.ensure_fresh().expect("transparent rebuild");
    assert!(server.sqlite_path().exists());

    let item =
        doctree_store::StorageBackend::get_item(server.store().as_ref(), "PV-7K2M9P4X", true)
            .expect("query rebuilt store")
            .expect("item exists");
    assert_eq!(item.id, "PV-7K2M9P4X");
}
