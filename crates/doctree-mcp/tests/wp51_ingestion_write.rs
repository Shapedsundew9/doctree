//! Integration tests for WP-5.1 ingestion write MCP tools:
//! upgraded `propose_new_item`, `propose_document`, and `propose_batch`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use doctree_core::{
    DocumentProfile, ItemKind, ItemStatus, OutlineNodeKind, Provenance, WorkspaceConfig,
    compute_normative_hash, is_valid_id_any_length, load_workspace,
};
use doctree_git::check_ratification_integrity;
use doctree_git::test_support::TempGitRepo;
use doctree_mcp::tools::guard::AgentItemStatus;
use doctree_mcp::tools::write::{
    BatchItemSpec, BatchLinkSpec, BatchOutlineNodeSpec, MAX_BATCH_ITEMS, ProposeBatchParams,
    ProposeDocumentParams, ProposeNewItemParams, ValidateWorktreeParams,
};
use doctree_mcp::{DoctreeMcpServer, UNTRUSTED_DATA_NOTICE};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

const VALID_SOURCE_HASH: &str =
    "sha256:90ba22cd6ba156db683c945cfaae561a3af60aee50fc55a0ee217730f19385ec";

fn build_vision_repo() -> (TempGitRepo, PathBuf, String) {
    let repo = TempGitRepo::new();
    let vision_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision");
    repo.copy_dir(&vision_src, "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let head_sha = repo.commit_all("chore: initial vision specification");
    let root = repo.path().canonicalize().expect("canonicalize repo root");
    (repo, root, head_sha)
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

fn assert_ok_envelope(res: &CallToolResult) -> Value {
    assert_ne!(
        res.is_error,
        Some(true),
        "expected success, got error: {:?}",
        res.structured_content
    );
    let env = res
        .structured_content
        .clone()
        .expect("expected structured_content");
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
    let payload = res
        .structured_content
        .clone()
        .expect("expected structured_content");
    assert_eq!(payload["untrusted_data_notice"], UNTRUSTED_DATA_NOTICE);
    payload
}

fn sample_provenance(locator: &str) -> Vec<Provenance> {
    vec![Provenance {
        source_type: "legacy_html".to_owned(),
        source_ref:
            "docs/git_backed_requirements_structured_document_architecture_specification.html"
                .to_owned(),
        source_hash: Some(VALID_SOURCE_HASH.to_owned()),
        excerpt_locator: Some(locator.to_owned()),
        captured_at: Some("2026-12-30".to_owned()),
    }]
}

fn sample_item(
    temp_id: Option<&str>,
    kind: ItemKind,
    status: Option<AgentItemStatus>,
    title: &str,
    statement: &str,
    locator: &str,
    section_node_id: Option<&str>,
) -> BatchItemSpec {
    BatchItemSpec {
        temp_id: temp_id.map(str::to_owned),
        kind,
        status,
        title: title.to_owned(),
        statement: statement.to_owned(),
        normative_notes: None,
        rationale: None,
        notes: None,
        tags: None,
        provenance: Some(sample_provenance(locator)),
        ext: None,
        author: None,
        section_node_id: section_node_id.map(str::to_owned),
    }
}

fn sample_node(
    id: &str,
    kind: OutlineNodeKind,
    title: &str,
    parent_node_id: Option<&str>,
    items: &[&str],
) -> BatchOutlineNodeSpec {
    BatchOutlineNodeSpec {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        parent_node_id: parent_node_id.map(str::to_owned),
        number: Some(true),
        render: None,
        items: if items.is_empty() {
            None
        } else {
            Some(items.iter().map(|s| (*s).to_owned()).collect())
        },
    }
}

fn assert_ratification_clean(root: &Path, base_sha: &str, cfg: &WorkspaceConfig) {
    let report = check_ratification_integrity(
        root,
        base_sha,
        &cfg.mcp.branch_prefix,
        &cfg.mcp.forbidden_fields,
    )
    .expect("check ratification");
    assert!(
        report.is_clean(),
        "expected ratification check to pass: {report:?}"
    );
}

async fn seed_strategy_session(srv: &DoctreeMcpServer, session_id: &str) -> (PathBuf, String) {
    let doc_res = srv
        .propose_document(Parameters(ProposeDocumentParams {
            session_id: session_id.to_owned(),
            slug: "strategy".to_owned(),
            prefix: "STR".to_owned(),
            title: "Strategy".to_owned(),
            profile: Some(DocumentProfile::Vision),
            path: Some("docs/strategy".to_owned()),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let doc_data = assert_ok_envelope(&doc_res);
    let wt_path = PathBuf::from(doc_data["worktree_path"].as_str().expect("worktree_path"));
    let base_sha = git_stdout(&wt_path, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    (wt_path, base_sha)
}

#[tokio::test]
async fn propose_new_item_supports_draft_normative_notes_and_provenance() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    let res = srv
        .propose_new_item(Parameters(ProposeNewItemParams {
            session_id: "ingest-new".to_owned(),
            doc: "vision".to_owned(),
            kind: ItemKind::Requirement,
            title: "Provenance Hash Capture".to_owned(),
            statement: "Every ingested item records its upstream source hash.".to_owned(),
            status: Some(AgentItemStatus::Draft),
            normative_notes: Some("Must be formatted as lowercase sha256:<64-hex>.".to_owned()),
            rationale: Some("Enables tamper-evident traceability to legacy specs.".to_owned()),
            notes: None,
            tags: Some(vec!["ingestion".to_owned()]),
            provenance: Some(sample_provenance("§04 / Tab 1")),
            section_node_id: Some("sec-problem".to_owned()),
            ext: None,
            author: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok");
    let data = assert_ok_envelope(&res);
    let id = data["id"].as_str().expect("id").to_owned();
    assert!(is_valid_id_any_length(&id));
    assert_eq!(data["status"], "draft");
    assert_eq!(data["provenance_count"], 1);

    let wt_path = PathBuf::from(data["worktree_path"].as_str().expect("worktree_path"));
    let ws = load_workspace(&wt_path).expect("load worktree workspace");
    let created = ws.item(&id).expect("created item in worktree");
    assert_eq!(created.item.status, ItemStatus::Draft);
    assert_eq!(
        created.item.normative_notes.as_deref(),
        Some("Must be formatted as lowercase sha256:<64-hex>.")
    );
    assert_eq!(created.item.provenance.len(), 1);
    assert_eq!(
        created.item.provenance[0].source_hash.as_deref(),
        Some(VALID_SOURCE_HASH)
    );
    assert_eq!(
        created.item.authorship.source_system.as_deref(),
        Some("mcp")
    );
    let review = created.item.review.as_ref().expect("review populated");
    assert!(review.normative_hash.is_some());
    assert!(review.reviewed_hash.is_none());
    assert!(review.ratified_by.is_none());
    assert!(review.ratified_at.is_none());

    let mut without_notes = created.item.clone();
    without_notes.normative_notes = None;
    let hash_without_notes = compute_normative_hash(&without_notes, &ws.config);
    assert_ne!(
        review.normative_hash.as_deref(),
        Some(hash_without_notes.as_str())
    );
    assert_eq!(
        git_stdout(&root, &["rev-parse", "HEAD"]).trim(),
        main_sha.as_str()
    );
}

#[tokio::test]
async fn propose_new_item_rejects_invalid_provenance_entries() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    for bad_prov in [
        Provenance {
            source_type: String::new(),
            source_ref: "docs/a.md".to_owned(),
            source_hash: None,
            excerpt_locator: None,
            captured_at: None,
        },
        Provenance {
            source_type: "legacy_markdown".to_owned(),
            source_ref: "   ".to_owned(),
            source_hash: None,
            excerpt_locator: None,
            captured_at: None,
        },
        Provenance {
            source_type: "legacy_markdown".to_owned(),
            source_ref: "docs/a.md".to_owned(),
            source_hash: Some("sha256:UPPERCASE".to_owned()),
            excerpt_locator: None,
            captured_at: None,
        },
    ] {
        let err = srv
            .propose_new_item(Parameters(ProposeNewItemParams {
                session_id: "ingest-bad-prov".to_owned(),
                doc: "vision".to_owned(),
                kind: ItemKind::Note,
                title: "Bad Provenance".to_owned(),
                statement: "Should be rejected.".to_owned(),
                status: None,
                normative_notes: None,
                rationale: None,
                notes: None,
                tags: None,
                provenance: Some(vec![bad_prov]),
                section_node_id: Some("sec-problem".to_owned()),
                ext: None,
                author: None,
                base_sha: None,
                dry_run: Some(false),
            }))
            .await
            .expect("rpc ok");
        assert_err_result(&err);
    }

    assert_eq!(
        git_stdout(&root, &["rev-parse", "HEAD"]).trim(),
        main_sha.as_str()
    );
}

#[test]
fn creation_params_reject_non_agent_statuses_at_deserialization() {
    for forbidden in ["active", "deprecated", "split", "merged", "retired"] {
        let new_item_json = json!({
            "session_id": "s1",
            "doc": "vision",
            "kind": "requirement",
            "title": "T",
            "statement": "S",
            "status": forbidden,
        });
        assert!(
            serde_json::from_value::<ProposeNewItemParams>(new_item_json).is_err(),
            "propose_new_item must reject status={forbidden}"
        );

        let batch_json = json!({
            "session_id": "s1",
            "doc": "vision",
            "items": [{
                "kind": "requirement",
                "status": forbidden,
                "title": "T",
                "statement": "S",
            }]
        });
        assert!(
            serde_json::from_value::<ProposeBatchParams>(batch_json).is_err(),
            "propose_batch must reject status={forbidden}"
        );
    }
}

#[tokio::test]
async fn propose_document_scaffolds_in_worktree_preserves_security_and_passes_ratification() {
    let (_repo, root, main_sha) = build_vision_repo();
    let cfg_before = WorkspaceConfig::from_toml_str(
        &fs::read_to_string(root.join("doctree.toml")).unwrap(),
        "doctree.toml",
    )
    .expect("parse before config");

    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    let dry_data = assert_ok_envelope(
        &srv.propose_document(Parameters(ProposeDocumentParams {
            session_id: "doc-dry".to_owned(),
            slug: "architecture".to_owned(),
            prefix: "ARCH".to_owned(),
            title: "System Architecture".to_owned(),
            profile: Some(DocumentProfile::Architecture),
            path: Some("spec/architecture".to_owned()),
            base_sha: None,
            dry_run: Some(true),
        }))
        .await
        .expect("rpc ok"),
    );
    assert_eq!(dry_data["dry_run"], true);
    assert!(dry_data["new_sha"].is_null());
    let dry_wt = PathBuf::from(dry_data["worktree_path"].as_str().expect("worktree_path"));
    assert!(
        dry_data["diff"]
            .as_str()
            .unwrap_or("")
            .contains("spec/architecture/doc.toml")
    );
    assert_eq!(git_stdout(&dry_wt, &["status", "--porcelain"]).trim(), "");

    let data = assert_ok_envelope(
        &srv.propose_document(Parameters(ProposeDocumentParams {
            session_id: "doc-arch".to_owned(),
            slug: "architecture".to_owned(),
            prefix: "ARCH".to_owned(),
            title: "System Architecture".to_owned(),
            profile: Some(DocumentProfile::Architecture),
            path: Some("spec/architecture".to_owned()),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok"),
    );
    assert_eq!(data["slug"], "architecture");
    assert_eq!(data["prefix"], "ARCH");
    assert_eq!(data["profile"], "architecture");
    assert_eq!(data["validation_report"]["valid"], true);
    assert_eq!(data["validation_report"]["format_ok"], true);
    assert_eq!(data["validation_report"]["render_ok"], true);

    let wt_path = PathBuf::from(data["worktree_path"].as_str().expect("worktree_path"));
    let cfg_after = WorkspaceConfig::from_toml_str(
        &fs::read_to_string(wt_path.join("doctree.toml")).unwrap(),
        "doctree.toml",
    )
    .expect("parse after config");
    assert_eq!(cfg_after.mcp, cfg_before.mcp);
    assert_eq!(cfg_after.validation, cfg_before.validation);
    assert_eq!(
        cfg_after.documents.get("vision"),
        cfg_before.documents.get("vision")
    );
    assert!(cfg_after.documents.contains_key("architecture"));

    let trailer = git_stdout(&wt_path, &["log", "-1", "--format=%B"]);
    assert!(trailer.contains("Doctree-Agent-Session: doc-arch"));
    assert_eq!(
        git_stdout(&root, &["rev-parse", "HEAD"]).trim(),
        main_sha.as_str()
    );
    assert!(!root.join("spec/architecture/doc.toml").exists());

    let branch = data["branch"].as_str().expect("branch").to_owned();
    let _ = git_stdout(
        &root,
        &["merge", "--no-ff", "-m", "merge arch doc", &branch],
    );
    assert_ratification_clean(&root, &main_sha, &cfg_after);
}

#[tokio::test]
async fn propose_document_rejects_duplicates_and_path_traversal() {
    let (_repo, root, _main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");

    for (slug, prefix, path) in [
        ("vision", "VX", None),
        ("dup-prefix", "PV", None),
        ("bad-prefix", "arch", None),
        ("escape", "ES", Some("../outside".to_owned())),
        ("abs", "AB", Some("/tmp/outside".to_owned())),
        ("gitdir", "GD", Some(".git/hooks".to_owned())),
    ] {
        let err = srv
            .propose_document(Parameters(ProposeDocumentParams {
                session_id: "doc-bad".to_owned(),
                slug: slug.to_owned(),
                prefix: prefix.to_owned(),
                title: "Bad Doc".to_owned(),
                profile: Some(DocumentProfile::Vision),
                path,
                base_sha: None,
                dry_run: Some(false),
            }))
            .await
            .expect("rpc ok");
        assert_err_result(&err);
    }
}

fn sample_link(src: &str, relation: &str, dst: &str, note: Option<&str>) -> BatchLinkSpec {
    BatchLinkSpec {
        src: src.to_owned(),
        relation: relation.to_owned(),
        dst: dst.to_owned(),
        note: note.map(str::to_owned),
    }
}

fn build_atomic_batch_params() -> ProposeBatchParams {
    let mut goal_item = sample_item(
        Some("$goal-1"),
        ItemKind::Goal,
        Some(AgentItemStatus::Proposed),
        "Unified Traceable Corpus",
        "Maintain one linked source of truth from vision to verification.",
        "§01 / P2",
        None,
    );
    goal_item.normative_notes = Some("Scope covers repository-tracked artifacts.".to_owned());

    ProposeBatchParams {
        session_id: "batch-ok".to_owned(),
        doc: "strategy".to_owned(),
        commit_message: Some("ingest §01 strategy\nDoctree-Agent-Session: spoofed".to_owned()),
        outline_nodes: Some(vec![
            sample_node(
                "sec-context",
                OutlineNodeKind::Section,
                "Context",
                None,
                &["$prob-1", "$goal-1"],
            ),
            sample_node(
                "sec-pillars",
                OutlineNodeKind::Subsection,
                "Pillars",
                Some("sec-context"),
                &["$prin-1", "$dec-1"],
            ),
        ]),
        items: vec![
            sample_item(
                Some("$prob-1"),
                ItemKind::Problem,
                Some(AgentItemStatus::Proposed),
                "Fragmented Strategy Notes",
                "Strategy documents drift out of sync with specs.",
                "§01 / P1",
                None,
            ),
            goal_item,
            sample_item(
                Some("$prin-1"),
                ItemKind::Principle,
                Some(AgentItemStatus::Proposed),
                "Git As System Of Record",
                "All normative claims live as plain-text files in Git.",
                "§01 / Pillar 1",
                None,
            ),
            sample_item(
                Some("$dec-1"),
                ItemKind::Decision,
                Some(AgentItemStatus::Proposed),
                "Use Crockford Base32 IDs",
                "Assign permanent neutral IDs independent of outline order.",
                "§01 / Pillar 2",
                None,
            ),
            sample_item(
                Some("$rat-1"),
                ItemKind::Rationale,
                Some(AgentItemStatus::Draft),
                "Avoid Renumbering Churn",
                "Stable IDs keep cross-references valid across reorganizations.",
                "§01 / Note 1",
                Some("sec-pillars"),
            ),
            sample_item(
                Some("$note-1"),
                ItemKind::Note,
                Some(AgentItemStatus::Draft),
                "Architecture Overview Diagram",
                "```mermaid\nflowchart LR\n  A[Vision] --> B[Spec]\n```",
                "§01 / Diagram 1",
                Some("sec-pillars"),
            ),
        ],
        links: Some(vec![
            sample_link(
                "$goal-1",
                "justified_by",
                "$prob-1",
                Some("Addresses problem."),
            ),
            sample_link("$prin-1", "derives_from", "$goal-1", None),
            sample_link("$dec-1", "justified_by", "$rat-1", None),
            sample_link("$dec-1", "refines", "$prin-1", None),
        ]),
        base_sha: None,
        dry_run: Some(false),
    }
}

#[tokio::test]
async fn propose_batch_commits_nested_outline_items_and_temp_id_links_atomically() {
    let (_repo, root, main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");
    let (wt_path, pre_batch_sha) = seed_strategy_session(&srv, "batch-ok").await;

    let data = assert_ok_envelope(
        &srv.propose_batch(Parameters(build_atomic_batch_params()))
            .await
            .expect("rpc ok"),
    );

    let id_map = data["id_map"].as_object().expect("id_map object");
    assert_eq!(id_map.len(), 6);
    assert_eq!(data["created_items"].as_array().expect("items").len(), 6);
    assert_eq!(data["created_links"].as_array().expect("links").len(), 4);
    assert_eq!(data["modified_paths"].as_array().expect("paths").len(), 7);
    assert_eq!(data["validation_report"]["valid"], true);

    let commit_count = git_stdout(
        &wt_path,
        &["rev-list", "--count", &format!("{pre_batch_sha}..HEAD")],
    );
    assert_eq!(commit_count.trim(), "1");

    let commit_body = git_stdout(&wt_path, &["log", "-1", "--format=%B"]);
    assert!(commit_body.contains("spec(mcp): ingest §01 strategy"));
    assert!(commit_body.contains("Doctree-Agent-Session: batch-ok"));
    assert!(!commit_body.contains("\nDoctree-Agent-Session: spoofed"));

    let ws = load_workspace(&wt_path).expect("load worktree workspace");
    let dec = ws
        .item(id_map["$dec-1"].as_str().unwrap())
        .expect("decision item");
    assert_eq!(dec.item.links.len(), 2);
    for link in &dec.item.links {
        assert!(link.target_hash.is_none());
        assert!(link.reviewed_by.is_none());
        assert!(link.reviewed_at.is_none());
    }
    assert_eq!(
        ws.item(id_map["$rat-1"].as_str().unwrap())
            .unwrap()
            .item
            .status,
        ItemStatus::Draft
    );

    let val_res = srv
        .validate_worktree(Parameters(ValidateWorktreeParams {
            session_id: "batch-ok".to_owned(),
        }))
        .await
        .expect("rpc ok");
    assert_eq!(assert_ok_envelope(&val_res)["valid"], true);

    let branch = data["branch"].as_str().expect("branch").to_owned();
    let _ = git_stdout(&root, &["merge", "--no-ff", "-m", "merge batch", &branch]);
    let cfg = WorkspaceConfig::load(root.join("doctree.toml")).expect("load config");
    assert_ratification_clean(&root, &main_sha, &cfg);
}

#[tokio::test]
async fn propose_batch_rejects_limit_forbidden_kind_and_cycle() {
    let (_repo, root, _main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");
    let (wt_path, base_sha) = seed_strategy_session(&srv, "batch-err").await;

    let too_many: Vec<BatchItemSpec> = (0..=MAX_BATCH_ITEMS)
        .map(|i| {
            sample_item(
                Some(&format!("$item-{i}")),
                ItemKind::Note,
                None,
                &format!("Item {i}"),
                "S.",
                "§01",
                Some("sec-core"),
            )
        })
        .collect();
    assert_err_result(
        &srv.propose_batch(Parameters(ProposeBatchParams {
            session_id: "batch-err".to_owned(),
            doc: "strategy".to_owned(),
            commit_message: None,
            outline_nodes: None,
            items: too_many,
            links: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok"),
    );

    assert_err_result(
        &srv.propose_batch(Parameters(ProposeBatchParams {
            session_id: "batch-err".to_owned(),
            doc: "strategy".to_owned(),
            commit_message: None,
            outline_nodes: Some(vec![sample_node(
                "sec-bad",
                OutlineNodeKind::Section,
                "Bad",
                None,
                &["$inv-1"],
            )]),
            items: vec![sample_item(
                Some("$inv-1"),
                ItemKind::Invariant,
                None,
                "Disallowed",
                "Must fail.",
                "§01",
                None,
            )],
            links: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok"),
    );
    assert_eq!(
        git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(),
        base_sha.as_str()
    );
    assert_eq!(git_stdout(&wt_path, &["status", "--porcelain"]).trim(), "");
}

#[tokio::test]
async fn propose_batch_rejects_in_batch_acyclic_link_cycle() {
    let (_repo, root, _main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");
    let (wt_path, base_sha) = seed_strategy_session(&srv, "batch-cyc").await;

    let cyc_err = assert_err_result(
        &srv.propose_batch(Parameters(ProposeBatchParams {
            session_id: "batch-cyc".to_owned(),
            doc: "strategy".to_owned(),
            commit_message: None,
            outline_nodes: Some(vec![sample_node(
                "sec-cyc",
                OutlineNodeKind::Section,
                "Cycle",
                None,
                &["$a", "$b"],
            )]),
            items: vec![
                sample_item(
                    Some("$a"),
                    ItemKind::Goal,
                    None,
                    "A",
                    "Goal A.",
                    "§01",
                    None,
                ),
                sample_item(
                    Some("$b"),
                    ItemKind::Goal,
                    None,
                    "B",
                    "Goal B.",
                    "§01",
                    None,
                ),
            ],
            links: Some(vec![
                BatchLinkSpec {
                    src: "$a".to_owned(),
                    relation: "refines".to_owned(),
                    dst: "$b".to_owned(),
                    note: None,
                },
                BatchLinkSpec {
                    src: "$b".to_owned(),
                    relation: "refines".to_owned(),
                    dst: "$a".to_owned(),
                    note: None,
                },
            ]),
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok"),
    );
    assert!(cyc_err["error"].as_str().unwrap_or("").contains("cycle"));
    assert_eq!(
        git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(),
        base_sha.as_str()
    );
    assert_eq!(git_stdout(&wt_path, &["status", "--porcelain"]).trim(), "");
}

#[tokio::test]
async fn propose_batch_rolls_back_orphan_failure_and_supports_dry_run() {
    let (_repo, root, _main_sha) = build_vision_repo();
    let srv = DoctreeMcpServer::new(&root, false).expect("rw server");
    let (wt_path, base_sha) = seed_strategy_session(&srv, "batch-rb").await;

    for bad_temp in ["no-dollar", "$bad space"] {
        assert_err_result(
            &srv.propose_batch(Parameters(ProposeBatchParams {
                session_id: "batch-rb".to_owned(),
                doc: "strategy".to_owned(),
                commit_message: None,
                outline_nodes: None,
                items: vec![sample_item(
                    Some(bad_temp),
                    ItemKind::Note,
                    None,
                    "T",
                    "S",
                    "§01",
                    None,
                )],
                links: None,
                base_sha: None,
                dry_run: Some(false),
            }))
            .await
            .expect("rpc ok"),
        );
    }

    let orphan_err = assert_err_result(
        &srv.propose_batch(Parameters(ProposeBatchParams {
            session_id: "batch-rb".to_owned(),
            doc: "strategy".to_owned(),
            commit_message: None,
            outline_nodes: None,
            items: vec![sample_item(
                Some("$orphan"),
                ItemKind::Note,
                None,
                "Orphan",
                "Unplaced.",
                "§01",
                None,
            )],
            links: None,
            base_sha: None,
            dry_run: Some(false),
        }))
        .await
        .expect("rpc ok"),
    );
    assert!(
        orphan_err["error"]
            .as_str()
            .unwrap_or("")
            .contains("reverted")
    );
    assert_eq!(
        git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(),
        base_sha.as_str()
    );
    assert_eq!(git_stdout(&wt_path, &["status", "--porcelain"]).trim(), "");

    let dry_data = assert_ok_envelope(
        &srv.propose_batch(Parameters(ProposeBatchParams {
            session_id: "batch-rb".to_owned(),
            doc: "strategy".to_owned(),
            commit_message: Some("dry run batch".to_owned()),
            outline_nodes: Some(vec![sample_node(
                "sec-dry",
                OutlineNodeKind::Section,
                "Dry",
                None,
                &["$d1"],
            )]),
            items: vec![sample_item(
                Some("$d1"),
                ItemKind::Goal,
                Some(AgentItemStatus::Draft),
                "Dry Goal",
                "Validated without committing.",
                "§01",
                None,
            )],
            links: None,
            base_sha: None,
            dry_run: Some(true),
        }))
        .await
        .expect("rpc ok"),
    );
    assert_eq!(dry_data["dry_run"], true);
    assert!(dry_data["new_sha"].is_null());
    assert!(dry_data["diff"].as_str().unwrap_or("").contains("Dry Goal"));
    assert_eq!(
        git_stdout(&wt_path, &["rev-parse", "HEAD"]).trim(),
        base_sha.as_str()
    );
    assert_eq!(git_stdout(&wt_path, &["status", "--porcelain"]).trim(), "");
}
