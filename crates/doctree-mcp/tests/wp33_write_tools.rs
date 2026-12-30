//! Integration tests for WP-3.3 write surface tools in `doctree-mcp`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use doctree_core::{ItemKind, ItemStatus, is_valid_id_any_length, load_workspace};
use doctree_git::test_support::TempGitRepo;
use doctree_mcp::tools::write::{
    LifecycleActionMode, ProposeDeprecateOrSplitParams, ProposeItemEditParams, ProposeLinkParams,
    ProposeNewItemParams, ProposeOutlineReorderParams, RemoveLinkParams, ValidateWorktreeParams,
};
use doctree_mcp::{DoctreeMcpServer, UNTRUSTED_DATA_NOTICE};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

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

const EXPECTED_WRITE_TOOLS: &[&str] = &[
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

fn build_vision_repo() -> (TempGitRepo, PathBuf, String) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let head_sha = repo.commit_all("chore: initial vision specification");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root, head_sha)
}

fn build_nested_vision_repo() -> (TempGitRepo, PathBuf, String) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "specs/vision");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let head_sha = repo.commit_all("chore: initial nested vision specification");
    let ws_root = repo
        .path()
        .join("specs/vision")
        .canonicalize()
        .expect("canonicalize nested workspace root");
    (repo, ws_root, head_sha)
}

fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn result_json(res: &CallToolResult) -> Value {
    res.structured_content
        .clone()
        .expect("expected structured_content in CallToolResult")
}

fn assert_ok_envelope(res: &CallToolResult) -> Value {
    assert_ne!(
        res.is_error,
        Some(true),
        "expected success, got error: {:?}",
        res.structured_content
    );
    let env = result_json(res);
    assert_eq!(env["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    env["data"].clone()
}

fn assert_err_result(res: &CallToolResult) -> Value {
    assert_eq!(
        res.is_error,
        Some(true),
        "expected error, got success: {:?}",
        res.structured_content
    );
    let payload = result_json(res);
    assert_eq!(payload["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    payload
}

#[tokio::test]
async fn tool_registration_gates_on_cli_flag_and_config_read_only() {
    let (repo, root, _head) = build_vision_repo();

    // CLI --read-only => 14 read tools, 0 write tools.
    let read_only_srv = DoctreeMcpServer::new(&root, true).expect("ro server");
    let read_only_names = read_only_srv.list_tool_names();
    assert_eq!(read_only_names.len(), 14);
    assert_eq!(
        read_only_names,
        EXPECTED_READ_TOOLS
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>()
    );

    // Default read-write => 23 tools (14 read + 9 write).
    let read_write_srv = DoctreeMcpServer::new(&root, false).expect("rw server");
    let read_write_names = read_write_srv.list_tool_names();
    let mut expected_all: Vec<String> = EXPECTED_READ_TOOLS
        .iter()
        .chain(EXPECTED_WRITE_TOOLS.iter())
        .map(|s| (*s).to_owned())
        .collect();
    expected_all.sort();
    assert_eq!(read_write_names.len(), 23);
    assert_eq!(read_write_names, expected_all);

    // Config mcp.read_only = true overrides CLI cli_read_only = false.
    let cfg_path = repo.path().join("doctree.toml");
    let cfg_raw = fs::read_to_string(&cfg_path).expect("read config");
    let ro_cfg = cfg_raw.replace("read_only = false", "read_only = true");
    assert_ne!(cfg_raw, ro_cfg);
    repo.write_file("doctree.toml", &ro_cfg);

    let cfg_ro_srv = DoctreeMcpServer::new(&root, false).expect("cfg ro server");
    assert!(cfg_ro_srv.read_only());
    assert_eq!(cfg_ro_srv.list_tool_names().len(), 14);

    // Defense-in-depth: direct invocation on read-only server returns ReadOnlyMode error.
    let err_res = cfg_ro_srv
        .validate_worktree(Parameters(ValidateWorktreeParams {
            session_id: "blocked".to_owned(),
        }))
        .await
        .expect("rpc ok");
    let payload = assert_err_result(&err_res);
    assert!(
        payload["error"]
            .as_str()
            .is_some_and(|m| m.contains("read-only")),
        "unexpected error: {payload}"
    );
}

#[tokio::test]
async fn forbidden_field_guard_rejects_ratification_and_link_approval_fields() {
    let (_repo, root, head_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    let forbidden_patches = [
        json!({ "review": { "reviewed_hash": "sha256:deadbeef" } }),
        json!({ "review": { "ratified_by": "@agent" } }),
        json!({ "review": { "ratified_at": "2026-12-30" } }),
        json!({ "review.reviewed_hash": "sha256:deadbeef" }),
        json!({ "review.ratified_by": "@agent" }),
        json!({ "review.ratified_at": "2026-12-30" }),
        json!({ "links": [{ "relation": "justified_by", "target": "PV-5M8P2R6C", "reviewed_by": "@agent" }] }),
        json!({ "links": [{ "relation": "justified_by", "target": "PV-5M8P2R6C", "reviewed_at": "2026-12-30" }] }),
        json!({ "links": [{ "relation": "justified_by", "target": "PV-5M8P2R6C", "target_hash": "sha256:deadbeef" }] }),
    ];

    for patch in forbidden_patches {
        let res = srv
            .propose_item_edit(Parameters(ProposeItemEditParams {
                session_id: "guard-test".to_owned(),
                id: "PV-7K2M9P4X".to_owned(),
                base_sha: head_sha.clone(),
                patch: patch.clone(),
                dry_run: Some(false),
            }))
            .await
            .expect("rpc ok");
        let payload = assert_err_result(&res);
        assert!(
            payload["error"]
                .as_str()
                .is_some_and(|m| m.contains("forbidden field")),
            "expected forbidden field error for {patch}, got {payload}"
        );
    }

    // Rejected calls must not create any worktree or advance main.
    assert!(!root.join(".worktrees/agent-guard-test").exists());
    assert_eq!(
        git_stdout(&root, &["rev-parse", "HEAD"]).trim(),
        head_sha.as_str()
    );
}

#[tokio::test]
async fn propose_new_item_mints_id_sets_mcp_source_commits_with_trailer_and_leaves_main_clean() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    let res = srv
        .propose_new_item(Parameters(ProposeNewItemParams {
            session_id: "new-item-1".to_owned(),
            doc: "vision".to_owned(),
            kind: ItemKind::Requirement,
            title: "Deterministic Replay Guarantee".to_owned(),
            statement:
                "Every run with identical inputs and seed must produce byte-identical outputs."
                    .to_owned(),
            status: None,
            normative_notes: None,
            rationale: Some("Enables reproducible debugging and auditing.".to_owned()),
            notes: None,
            provenance: None,
            tags: Some(vec![
                "replay".to_owned(),
                "determinism".to_owned(),
                "replay".to_owned(),
            ]),
            section_node_id: Some("sec-invariants".to_owned()),
            ext: None,
            author: Some("@mcp-agent".to_owned()),
            base_sha: Some(main_sha.clone()),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");

    let data = assert_ok_envelope(&res);
    let id = data["id"].as_str().expect("minted id");
    assert!(id.starts_with("PV-"), "expected PV- prefix, got {id}");
    assert!(is_valid_id_any_length(id), "invalid Base32 id: {id}");
    assert_eq!(data["branch"], "doctree-agent/new-item-1");
    assert_eq!(data["base_sha"], main_sha);
    assert_eq!(data["dry_run"], false);
    let new_sha = data["new_sha"].as_str().expect("new_sha");
    assert_ne!(new_sha, main_sha);
    assert!(data["diff"].as_str().is_some_and(|d| d.contains(id)));

    // Verify commit trailer on agent branch.
    let wt_path = PathBuf::from(data["worktree_path"].as_str().expect("worktree_path"));
    let log_msg = git_stdout(&wt_path, &["log", "-1", "--format=%B"]);
    assert!(
        log_msg.contains("Doctree-Agent-Session: new-item-1"),
        "missing session trailer in commit message:\n{log_msg}"
    );

    // Verify item contents inside worktree.
    let wt_ws = load_workspace(&wt_path).expect("load worktree workspace");
    let created = wt_ws.item(id).expect("created item exists in worktree");
    assert_eq!(
        created.item.authorship.source_system.as_deref(),
        Some("mcp")
    );
    assert_eq!(created.item.authorship.origin_author, "@mcp-agent");
    assert_eq!(created.item.status, ItemStatus::Proposed);
    assert_eq!(created.item.tags, vec!["determinism", "replay"]);
    assert!(created.raw.starts_with("#:schema "));
    let review = created.item.review.as_ref().expect("review table present");
    assert!(review.normative_hash.is_some());
    assert!(review.reviewed_hash.is_none());
    assert!(review.ratified_by.is_none());
    assert!(review.ratified_at.is_none());

    // Verify item was appended to sec-invariants in outline.toml.
    let vision_doc = wt_ws.document("vision").expect("vision doc");
    let sec_inv = vision_doc
        .outline
        .nodes
        .iter()
        .find(|n| n.id == "sec-invariants")
        .expect("sec-invariants node");
    assert!(sec_inv.items.iter().any(|item_id| item_id == id));

    // Verify main branch is completely untouched.
    assert_eq!(git_stdout(&root, &["rev-parse", "HEAD"]).trim(), main_sha);
    let main_ws = load_workspace(&root).expect("load main workspace");
    assert!(main_ws.item(id).is_none());
}

#[tokio::test]
async fn propose_item_edit_enforces_cas_and_supports_dry_run() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    // Stale base_sha must fail with CAS conflict error.
    let stale_res = srv
        .propose_item_edit(Parameters(ProposeItemEditParams {
            session_id: "cas-test".to_owned(),
            id: "PV-7K2M9P4X".to_owned(),
            base_sha: "0000000000000000000000000000000000000000".to_owned(),
            patch: json!({ "rationale": "Should fail CAS check." }),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let err_payload = assert_err_result(&stale_res);
    assert!(
        err_payload["error"]
            .as_str()
            .is_some_and(|m| m.contains("stale base SHA")),
        "expected stale base SHA error, got {err_payload}"
    );

    // dry_run = true returns unified diff without committing or dirtying worktree.
    let dry_res = srv
        .propose_item_edit(Parameters(ProposeItemEditParams {
            session_id: "dry-run-1".to_owned(),
            id: "PV-7K2M9P4X".to_owned(),
            base_sha: main_sha.clone(),
            patch: json!({
                "statement": "The core must stay within a strict fixed memory envelope and prune stale state deterministically."
            }),
            dry_run: Some(true),
        }))
        .await
        .expect("rpc ok");

    let dry_data = assert_ok_envelope(&dry_res);
    assert_eq!(dry_data["dry_run"], true);
    assert!(dry_data["new_sha"].is_null());
    assert_eq!(dry_data["normative_hash_changed"], true);
    let diff = dry_data["diff"].as_str().expect("diff string");
    assert!(diff.contains("PV-7K2M9P4X.toml"));
    assert!(diff.contains("prune stale state deterministically"));

    let wt_path = PathBuf::from(dry_data["worktree_path"].as_str().expect("worktree_path"));
    assert_eq!(
        git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(),
        main_sha
    );
    assert!(
        git_stdout(&wt_path, &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "dry_run must leave worktree clean"
    );

    // Non-dry-run edit preserves unspecified fields & existing review ratification fields.
    let edit_res = srv
        .propose_item_edit(Parameters(ProposeItemEditParams {
            session_id: "dry-run-1".to_owned(),
            id: "PV-7K2M9P4X".to_owned(),
            base_sha: main_sha.clone(),
            patch: json!({
                "statement": "The core must stay within a strict fixed memory envelope and prune stale state deterministically."
            }),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let edit_data = assert_ok_envelope(&edit_res);
    assert_eq!(edit_data["dry_run"], false);
    assert!(edit_data["new_sha"].as_str().is_some());

    let wt_ws = load_workspace(&wt_path).expect("load worktree workspace");
    let edited = wt_ws.item("PV-7K2M9P4X").expect("edited item");
    assert_eq!(edited.item.title, "Bounded Resource Homeostasis");
    assert_eq!(edited.item.tags, vec!["homeostasis", "memory", "pruning"]);
    let rev = edited.item.review.as_ref().expect("review info");
    assert_eq!(
        rev.normative_hash.as_deref(),
        edit_data["normative_hash"].as_str()
    );
    assert_ne!(rev.normative_hash, rev.reviewed_hash);
    assert_eq!(rev.ratified_by.as_deref(), Some("@lead-architect"));
}

#[tokio::test]
async fn propose_link_enforces_rules_and_leaves_approval_unset() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    // 1. Invalid allowed_from/allowed_to: verified_by from problem -> verification rejected.
    let bad_kind_res = srv
        .propose_link(Parameters(ProposeLinkParams {
            session_id: "link-test".to_owned(),
            src: "PV-3F9A2K7M".to_owned(),
            relation: "verified_by".to_owned(),
            dst: "PV-9R4T6W1N".to_owned(),
            note: None,
            base_sha: Some(main_sha.clone()),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    assert_err_result(&bad_kind_res);

    // 2. Link to tombstone PV-1B5C8D2Q rejected.
    let tomb_res = srv
        .propose_link(Parameters(ProposeLinkParams {
            session_id: "link-test".to_owned(),
            src: "PV-7K2M9P4X".to_owned(),
            relation: "justified_by".to_owned(),
            dst: "PV-1B5C8D2Q".to_owned(),
            note: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let tomb_err = assert_err_result(&tomb_res);
    assert!(
        tomb_err["error"]
            .as_str()
            .is_some_and(|m| m.contains("tombstone")),
        "expected tombstone error, got {tomb_err}"
    );

    // 3. Cycle in acyclic relation `justified_by` (PV-7K2M9P4X -> PV-5M8P2R6C exists; adding reverse creates cycle).
    let cycle_res = srv
        .propose_link(Parameters(ProposeLinkParams {
            session_id: "link-test".to_owned(),
            src: "PV-5M8P2R6C".to_owned(),
            relation: "justified_by".to_owned(),
            dst: "PV-7K2M9P4X".to_owned(),
            note: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let cycle_err = assert_err_result(&cycle_res);
    assert!(
        cycle_err["error"]
            .as_str()
            .is_some_and(|m| m.contains("cycle")),
        "expected cycle error, got {cycle_err}"
    );

    // 4. Valid link leaves reviewed_by, reviewed_at, and target_hash unset.
    let ok_res = srv
        .propose_link(Parameters(ProposeLinkParams {
            session_id: "link-test".to_owned(),
            src: "PV-5M8P2R6C".to_owned(),
            relation: "justified_by".to_owned(),
            dst: "PV-3F9A2K7M".to_owned(),
            note: Some("Principle responds to the problem statement.".to_owned()),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let ok_data = assert_ok_envelope(&ok_res);
    let wt_path = PathBuf::from(ok_data["worktree_path"].as_str().expect("worktree_path"));
    let wt_ws = load_workspace(&wt_path).expect("load wt");
    let src_item = wt_ws.item("PV-5M8P2R6C").expect("source item");
    let added = src_item
        .item
        .links
        .iter()
        .find(|l| l.relation == "justified_by" && l.target == "PV-3F9A2K7M")
        .expect("newly proposed link");
    assert!(added.target_hash.is_none());
    assert!(added.reviewed_by.is_none());
    assert!(added.reviewed_at.is_none());
}

#[tokio::test]
async fn remove_link_removes_edges_and_reports_coverage_delta() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    // Removing the outgoing verified_by edge leaves the inverse PV-9R4T6W1N --verifies-->
    // PV-7K2M9P4X edge intact, so coverage stays intact.
    let rm_res = srv
        .remove_link(Parameters(RemoveLinkParams {
            session_id: "rm-link-test".to_owned(),
            src: "PV-7K2M9P4X".to_owned(),
            relation: "verified_by".to_owned(),
            dst: "PV-9R4T6W1N".to_owned(),
            base_sha: Some(main_sha),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let rm_data = assert_ok_envelope(&rm_res);
    assert_eq!(
        rm_data["coverage_impact_delta"]["missing_verification_added"],
        json!([])
    );

    // Removing the inverse verifies edge leaves PV-7K2M9P4X unverified and reports it.
    let rm_inv_res = srv
        .remove_link(Parameters(RemoveLinkParams {
            session_id: "rm-link-test".to_owned(),
            src: "PV-9R4T6W1N".to_owned(),
            relation: "verifies".to_owned(),
            dst: "PV-7K2M9P4X".to_owned(),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let rm_inv_data = assert_ok_envelope(&rm_inv_res);
    let inv_delta = &rm_inv_data["coverage_impact_delta"];
    let missing_added = inv_delta["missing_verification_added"]
        .as_array()
        .expect("missing_verification_added array");
    assert!(
        missing_added.iter().any(|v| v == "PV-7K2M9P4X"),
        "expected PV-7K2M9P4X in missing_verification_added, got {inv_delta}"
    );
}

#[tokio::test]
async fn propose_deprecate_or_split_preserves_tombstone_and_records_lifecycle() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    // Create two replacement items first in the same session.
    let mut targets = Vec::new();
    for title in ["Split Part A", "Split Part B"] {
        let res = srv
            .propose_new_item(Parameters(ProposeNewItemParams {
                session_id: "split-test".to_owned(),
                doc: "vision".to_owned(),
                kind: ItemKind::Problem,
                title: title.to_owned(),
                statement: format!("Replacement claim for {title}."),
                status: None,
                normative_notes: None,
                rationale: None,
                notes: None,
                tags: None,
                provenance: None,
                section_node_id: Some("sec-problem".to_owned()),
                ext: None,
                author: None,
                base_sha: None,
                dry_run: Some(false),
            }))
            .await
            .expect("rpc ok");
        let data = assert_ok_envelope(&res);
        targets.push(data["id"].as_str().expect("new id").to_owned());
    }

    // Split PV-3F9A2K7M into the two new items.
    let split_res = srv
        .propose_deprecate_or_split(Parameters(ProposeDeprecateOrSplitParams {
            session_id: "split-test".to_owned(),
            id: "PV-3F9A2K7M".to_owned(),
            mode: LifecycleActionMode::Split,
            targets: Some(targets.clone()),
            reason: "Decomposed into two atomic problem statements.".to_owned(),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let split_data = assert_ok_envelope(&split_res);
    let wt_path = PathBuf::from(split_data["worktree_path"].as_str().expect("worktree_path"));
    let orig_file = wt_path.join("docs/vision/items/3F/PV-3F9A2K7M.toml");
    assert!(orig_file.is_file(), "tombstone file must never be deleted");

    let wt_ws = load_workspace(&wt_path).expect("load wt");
    let tomb = wt_ws.item("PV-3F9A2K7M").expect("tombstone present");
    assert_eq!(tomb.item.status, ItemStatus::Split);
    let lc = tomb.item.lifecycle.as_ref().expect("lifecycle metadata");
    let mut expected_targets = targets.clone();
    expected_targets.sort();
    assert_eq!(lc.split_into, expected_targets);
    assert_eq!(
        lc.retired_reason.as_deref(),
        Some("Decomposed into two atomic problem statements.")
    );

    // Main remains untouched.
    assert_eq!(git_stdout(&root, &["rev-parse", "HEAD"]).trim(), main_sha);
    let main_ws = load_workspace(&root).expect("load main");
    assert_eq!(
        main_ws.item("PV-3F9A2K7M").expect("main item").item.status,
        ItemStatus::Active
    );
}

#[tokio::test]
async fn propose_outline_reorder_touches_only_outline_toml_and_reverts_on_invalid() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    let ws = load_workspace(&root).expect("load workspace");
    let doc = ws.document("vision").expect("vision doc");
    let mut reordered_nodes = doc.outline.nodes.clone();
    reordered_nodes.reverse();

    let res = srv
        .propose_outline_reorder(Parameters(ProposeOutlineReorderParams {
            session_id: "outline-test".to_owned(),
            doc: "vision".to_owned(),
            base_sha: main_sha.clone(),
            patch: json!({ "nodes": reordered_nodes }),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let data = assert_ok_envelope(&res);
    assert_eq!(data["touched_item_files"], false);
    let wt_path = PathBuf::from(data["worktree_path"].as_str().expect("worktree_path"));
    let new_sha = data["new_sha"].as_str().expect("new_sha");

    let changed_files = git_stdout(&wt_path, &["diff", "--name-only", &main_sha, new_sha]);
    assert_eq!(changed_files.trim(), "docs/vision/outline.toml");

    // Invalid outline (referencing missing item) must fail validation and revert cleanly.
    let bad_res = srv
        .propose_outline_reorder(Parameters(ProposeOutlineReorderParams {
            session_id: "outline-test".to_owned(),
            doc: "vision".to_owned(),
            base_sha: new_sha.to_owned(),
            patch: json!({
                "nodes": [{
                    "id": "sec-bad",
                    "kind": "section",
                    "title": "Broken",
                    "items": ["PV-00000000"]
                }]
            }),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let err_payload = assert_err_result(&bad_res);
    assert!(
        err_payload["validation_report"]["error_count"]
            .as_u64()
            .is_some_and(|n| n > 0),
        "expected validation errors, got {err_payload}"
    );
    assert!(
        git_stdout(&wt_path, &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "failed validation must revert worktree cleanly"
    );
    assert_eq!(git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(), new_sha);
}

#[tokio::test]
async fn validate_worktree_isolates_from_main_sqlite_cache_and_supports_nested_workspaces() {
    let (_repo, ws_root, main_sha) = build_nested_vision_repo();
    let srv = DoctreeMcpServer::new(&ws_root, false).expect("nested rw server");

    // Record main .cache/doctree.db bytes & mtime before any write/validation call.
    let main_db = srv.sqlite_path().to_path_buf();
    assert!(main_db.is_file());
    let db_meta_before = fs::metadata(&main_db).expect("db meta");
    let db_bytes_before = fs::read(&main_db).expect("db bytes");

    // Create a new item + verify via validate_worktree inside nested monorepo workspace.
    let edit_res = srv
        .propose_item_edit(Parameters(ProposeItemEditParams {
            session_id: "nested-1".to_owned(),
            id: "PV-7K2M9P4X".to_owned(),
            base_sha: main_sha.clone(),
            patch: json!({
                "statement": "The core must stay bounded inside a fixed memory envelope across nested monorepo workspaces."
            }),
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let edit_data = assert_ok_envelope(&edit_res);
    assert!(
        edit_data["path"]
            .as_str()
            .is_some_and(|p| p == "docs/vision/items/7K/PV-7K2M9P4X.toml")
    );

    let val_res = srv
        .validate_worktree(Parameters(ValidateWorktreeParams {
            session_id: "nested-1".to_owned(),
        }))
        .await
        .expect("rpc ok");
    let val_data = assert_ok_envelope(&val_res);
    assert_eq!(val_data["valid"], true);
    assert_eq!(val_data["validation_report"]["render_ok"], true);
    assert_eq!(val_data["validation_report"]["format_ok"], true);
    assert!(
        val_data["suspect_links"].as_array().is_some_and(|arr| arr
            .iter()
            .any(|s| s["src_id"] == "PV-9R4T6W1N" && s["dst_id"] == "PV-7K2M9P4X")),
        "expected PV-9R4T6W1N -> PV-7K2M9P4X suspect link, got {val_data}"
    );
    assert!(
        val_data["unratified_items"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|u| u["id"] == "PV-7K2M9P4X")),
        "expected PV-7K2M9P4X unratified, got {val_data}"
    );

    // Main .cache/doctree.db must be completely untouched.
    let db_meta_after = fs::metadata(&main_db).expect("db meta after");
    let db_bytes_after = fs::read(&main_db).expect("db bytes after");
    assert_eq!(
        db_meta_before.modified().ok(),
        db_meta_after.modified().ok()
    );
    assert_eq!(db_bytes_before, db_bytes_after);
}
