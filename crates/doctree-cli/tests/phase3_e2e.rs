use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use doctree_git::test_support::TempGitRepo;
use doctree_git::{SessionConfig, WorktreeManager};
use serde_json::Value;

fn doctree_bin() -> &'static str {
    env!("CARGO_BIN_EXE_doctree")
}

fn examples_vision_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision")
}

fn run_doctree(args: &[&str]) -> Output {
    Command::new(doctree_bin())
        .args(args)
        .output()
        .expect("execute doctree binary")
}

fn stdout_str(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("utf8 stdout")
}

fn stderr_str(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("utf8 stderr")
}

fn parse_json_stdout(output: &Output) -> Value {
    let text = stdout_str(output);
    serde_json::from_str(&text).unwrap_or_else(|err| {
        panic!(
            "expected valid JSON stdout, got error: {err}\nstdout:\n{text}\nstderr:\n{}",
            stderr_str(output)
        )
    })
}

fn setup_vision_repo() -> TempGitRepo {
    let repo = TempGitRepo::new();
    repo.copy_dir(&examples_vision_dir(), "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    repo.commit_all("initial vision baseline");
    repo
}

fn edit_pv_7k2m9p4x_statement(repo_root: &Path) {
    let rel = "docs/vision/items/7K/PV-7K2M9P4X.toml";
    let path = repo_root.join(rel);
    let content = fs::read_to_string(&path).expect("read PV-7K2M9P4X");
    let updated = content.replace(
        "compressing, or pruning redundant structure.",
        "compressing, or pruning redundant structure under deterministic bounds.",
    );
    assert_ne!(content, updated, "expected statement replacement to match");
    fs::write(&path, updated).expect("write updated PV-7K2M9P4X");
}

fn assert_ratified_pv_7k2m9p4x(root: &Path, root_s: &str) -> Value {
    let ratify_out = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "ratify",
        "PV-7K2M9P4X",
        "--signer",
        "@lead-architect",
        "--date",
        "2026-12-30",
    ]);
    assert!(
        ratify_out.status.success(),
        "stderr: {}",
        stderr_str(&ratify_out)
    );
    let ratify_json = parse_json_stdout(&ratify_out);
    assert_eq!(ratify_json["ok"], true);
    assert_eq!(ratify_json["id"], "PV-7K2M9P4X");
    assert_eq!(ratify_json["normative_hash"], ratify_json["reviewed_hash"]);
    assert_eq!(ratify_json["ratified_by"], "@lead-architect");
    assert_eq!(ratify_json["ratified_at"], "2026-12-30");

    let ratified_toml =
        fs::read_to_string(root.join("docs/vision/items/7K/PV-7K2M9P4X.toml")).unwrap();
    assert!(ratified_toml.starts_with("#:schema "));
    ratify_json
}

fn assert_approved_verifies_link(root: &Path, root_s: &str, expected_hash: &Value) {
    let approve_out = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "approve-link",
        "PV-9R4T6W1N",
        "verifies",
        "PV-7K2M9P4X",
        "--signer",
        "@qa-lead",
        "--date",
        "2026-12-30",
    ]);
    assert!(
        approve_out.status.success(),
        "stderr: {}",
        stderr_str(&approve_out)
    );
    let approve_json = parse_json_stdout(&approve_out);
    assert_eq!(approve_json["ok"], true);
    assert_eq!(approve_json["src"], "PV-9R4T6W1N");
    assert_eq!(approve_json["relation"], "verifies");
    assert_eq!(approve_json["dst"], "PV-7K2M9P4X");
    assert_eq!(approve_json["target_hash"], *expected_hash);
    assert_eq!(approve_json["reviewed_by"], "@qa-lead");
    assert_eq!(approve_json["reviewed_at"], "2026-12-30");
    assert_eq!(approve_json["edges_updated"], 1);

    let approved_toml =
        fs::read_to_string(root.join("docs/vision/items/9R/PV-9R4T6W1N.toml")).unwrap();
    assert!(approved_toml.starts_with("#:schema "));
}

#[test]
fn ratify_and_approve_link_clear_unratified_and_suspect_flags() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // Baseline passes validate --strict --check-coverage.
    let baseline = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "validate",
        "--strict",
        "--check-coverage",
    ]);
    assert!(
        baseline.status.success(),
        "stderr: {}",
        stderr_str(&baseline)
    );

    // Edit active item PV-7K2M9P4X normative statement.
    edit_pv_7k2m9p4x_statement(root);

    // Validate reports PV-7K2M9P4X as unratified and PV-9R4T6W1N -> PV-7K2M9P4X as suspect.
    let after_edit = run_doctree(&["--root", root_s, "--json", "validate"]);
    let edit_json = parse_json_stdout(&after_edit);
    let unratified = edit_json["unratified_items"].as_array().unwrap();
    assert!(
        unratified.iter().any(|u| u["item_id"] == "PV-7K2M9P4X"),
        "expected PV-7K2M9P4X in unratified_items: {edit_json}"
    );
    let suspect = edit_json["suspect_links"].as_array().unwrap();
    assert!(
        suspect.iter().any(|s| {
            s["source_id"] == "PV-9R4T6W1N"
                && s["relation"] == "verifies"
                && s["target_id"] == "PV-7K2M9P4X"
        }),
        "expected PV-9R4T6W1N -> PV-7K2M9P4X in suspect_links: {edit_json}"
    );

    // SQLite read model also sees the suspect link.
    let idx = run_doctree(&["--root", root_s, "--json", "index", "--rebuild"]);
    assert!(idx.status.success(), "stderr: {}", stderr_str(&idx));
    let suspect_cli = run_doctree(&["--root", root_s, "--json", "suspect"]);
    assert!(suspect_cli.status.success());
    assert_eq!(parse_json_stdout(&suspect_cli)["count"], 1);

    // Human-only ratify clears unratified_items while suspect link still remains.
    let ratify_json = assert_ratified_pv_7k2m9p4x(root, root_s);
    let after_ratify = run_doctree(&["--root", root_s, "--json", "validate"]);
    let after_ratify_json = parse_json_stdout(&after_ratify);
    assert_eq!(
        after_ratify_json["unratified_items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        after_ratify_json["suspect_links"].as_array().unwrap().len(),
        1
    );

    // Human-only approve-link clears the suspect link.
    assert_approved_verifies_link(root, root_s, &ratify_json["normative_hash"]);

    // Both validate --strict --check-coverage and fmt --check pass with 0 unratified / 0 suspect.
    let final_val = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "validate",
        "--strict",
        "--check-coverage",
    ]);
    assert!(
        final_val.status.success(),
        "stderr: {}",
        stderr_str(&final_val)
    );
    let final_json = parse_json_stdout(&final_val);
    assert_eq!(final_json["ok"], true);
    assert_eq!(final_json["unratified_items"].as_array().unwrap().len(), 0);
    assert_eq!(final_json["suspect_links"].as_array().unwrap().len(), 0);

    let fmt_check = run_doctree(&["--root", root_s, "fmt", "--check"]);
    assert!(
        fmt_check.status.success(),
        "stderr: {}",
        stderr_str(&fmt_check)
    );

    // SQLite read model now reports 0 suspect links and 0 unratified items.
    let cov = run_doctree(&["--root", root_s, "--json", "coverage"]);
    assert!(cov.status.success(), "stderr: {}", stderr_str(&cov));
    let cov_json = parse_json_stdout(&cov);
    assert_eq!(cov_json["suspect_link_count"], 0);
    assert_eq!(cov_json["unratified_count"], 0);
}

#[test]
fn ratify_default_date_and_input_validation() {
    let repo = setup_vision_repo();
    let root_s = repo.path().to_str().unwrap();

    // Omitting --date defaults to a valid YYYY-MM-DD UTC date.
    let default_date = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "ratify",
        "PV-7K2M9P4X",
        "--signer",
        "@lead-architect",
    ]);
    assert!(default_date.status.success());
    let dd = parse_json_stdout(&default_date)["ratified_at"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(dd.len(), 10);
    assert_eq!(&dd[4..5], "-");
    assert_eq!(&dd[7..8], "-");

    // Invalid date / empty signer / missing link fail cleanly.
    assert!(
        !run_doctree(&[
            "--root",
            root_s,
            "ratify",
            "PV-7K2M9P4X",
            "--signer",
            "@a",
            "--date",
            "2026-02-29",
        ])
        .status
        .success()
    );
    assert!(
        !run_doctree(&["--root", root_s, "ratify", "PV-7K2M9P4X", "--signer", "   "])
            .status
            .success()
    );
    assert!(
        !run_doctree(&[
            "--root",
            root_s,
            "approve-link",
            "PV-9R4T6W1N",
            "justified_by",
            "PV-7K2M9P4X",
            "--signer",
            "@qa-lead",
        ])
        .status
        .success()
    );
}

#[test]
fn check_ratification_blocks_agent_tampering_and_allows_human_ratification() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // Case 1: Agent branch tampers with review.reviewed_hash -> MUST fail.
    repo.git(&["checkout", "-b", "doctree-agent/tamper-branch"]);
    edit_pv_7k2m9p4x_statement(root);
    let tamper_ratify = run_doctree(&[
        "--root",
        root_s,
        "ratify",
        "PV-7K2M9P4X",
        "--signer",
        "@agent-spoof",
        "--date",
        "2026-12-30",
    ]);
    assert!(tamper_ratify.status.success());
    repo.commit_all("attempt ratification on agent branch");

    let agent_branch_check = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "check-ratification",
        "--base",
        "main",
    ]);
    assert_eq!(agent_branch_check.status.code(), Some(1));
    let ab_json = parse_json_stdout(&agent_branch_check);
    assert_eq!(ab_json["ok"], false);
    assert_eq!(ab_json["is_agent_branch"], true);
    assert!(
        ab_json["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["field"] == "review.reviewed_hash"
                && v["rule"] == "agent_branch_ratification"),
        "expected agent_branch_ratification violation on review.reviewed_hash: {ab_json}"
    );

    // Case 2: Human branch carrying Doctree-Agent-Session trailer tampering with reviewed_hash -> MUST fail.
    repo.git(&["checkout", "main"]);
    repo.git(&["checkout", "-b", "human/trailer-tamper"]);
    edit_pv_7k2m9p4x_statement(root);
    let tamper2 = run_doctree(&[
        "--root",
        root_s,
        "ratify",
        "PV-7K2M9P4X",
        "--signer",
        "@agent-trailer",
        "--date",
        "2026-12-30",
    ]);
    assert!(tamper2.status.success());
    repo.commit_all("ratify with agent trailer\n\nDoctree-Agent-Session: s-99");

    let trailer_check = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "check-ratification",
        "--base",
        "main",
    ]);
    assert_eq!(trailer_check.status.code(), Some(1));
    let tr_json = parse_json_stdout(&trailer_check);
    assert_eq!(tr_json["ok"], false);
    assert_eq!(tr_json["is_agent_branch"], false);
    assert!(
        tr_json["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["field"] == "review.reviewed_hash"
                && v["rule"] == "agent_trailer_ratification"
                && v["commit_sha"].is_string()),
        "expected agent_trailer_ratification violation with commit_sha: {tr_json}"
    );
}

#[test]
fn check_ratification_allows_clean_human_branch_ratification() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // Clean human branch ratification (no agent prefix, no agent trailer) -> MUST pass.
    repo.git(&["checkout", "-b", "human/clean-ratify"]);
    edit_pv_7k2m9p4x_statement(root);
    assert!(
        run_doctree(&[
            "--root",
            root_s,
            "ratify",
            "PV-7K2M9P4X",
            "--signer",
            "@lead-architect",
            "--date",
            "2026-12-30",
        ])
        .status
        .success()
    );
    assert!(
        run_doctree(&[
            "--root",
            root_s,
            "approve-link",
            "PV-9R4T6W1N",
            "verifies",
            "PV-7K2M9P4X",
            "--signer",
            "@qa-lead",
            "--date",
            "2026-12-30",
        ])
        .status
        .success()
    );
    repo.commit_all("human ratification and link approval");

    let clean_check = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "check-ratification",
        "--base",
        "main",
    ]);
    assert!(
        clean_check.status.success(),
        "stderr: {}",
        stderr_str(&clean_check)
    );
    let clean_json = parse_json_stdout(&clean_check);
    assert_eq!(clean_json["ok"], true);
    assert_eq!(clean_json["violation_count"], 0);
}

#[test]
fn gc_cache_removes_temp_caches_db_and_stale_worktrees() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // Build active SQLite DB and create stale temp/WAL/SHM files.
    let idx = run_doctree(&["--root", root_s, "index", "--rebuild"]);
    assert!(idx.status.success(), "stderr: {}", stderr_str(&idx));
    let cache_dir = root.join(".cache");
    let db_path = cache_dir.join("doctree.db");
    let tmp_file = cache_dir.join("doctree.db.tmp.12345");
    let wal_file = cache_dir.join("doctree.db-wal");
    let shm_file = cache_dir.join("doctree.db-shm");
    fs::write(&tmp_file, "stale-tmp").unwrap();
    fs::write(&wal_file, "stale-wal").unwrap();
    fs::write(&shm_file, "stale-shm").unwrap();

    // Create an unmerged agent worktree session.
    let mgr = WorktreeManager::new(root, SessionConfig::default());
    let session = mgr.ensure_session("stale-1", None).unwrap();
    let wt_item = session
        .worktree_path
        .join("docs/vision/items/7K/PV-7K2M9P4X.toml");
    edit_pv_7k2m9p4x_statement(&session.worktree_path);
    assert!(wt_item.exists());
    let _ = mgr
        .commit_session_changes(
            &session,
            "agent proposal",
            &["docs/vision/items/7K/PV-7K2M9P4X.toml".to_owned()],
        )
        .unwrap();

    // Without --all: purges only .tmp.* files; active DB and unmerged worktree stay.
    let gc_partial = run_doctree(&["--root", root_s, "--json", "gc-cache"]);
    assert!(
        gc_partial.status.success(),
        "stderr: {}",
        stderr_str(&gc_partial)
    );
    let partial_json = parse_json_stdout(&gc_partial);
    assert_eq!(partial_json["ok"], true);
    assert_eq!(partial_json["all"], false);
    assert!(!tmp_file.exists());
    assert!(db_path.exists());
    assert!(session.worktree_path.exists());

    // Recreate a temp file and run gc-cache --all: purges DB, WAL, SHM, tmp, and all worktrees.
    fs::write(&tmp_file, "stale-tmp-2").unwrap();
    let gc_all = run_doctree(&["--root", root_s, "--json", "gc-cache", "--all"]);
    assert!(gc_all.status.success(), "stderr: {}", stderr_str(&gc_all));
    let all_json = parse_json_stdout(&gc_all);
    assert_eq!(all_json["ok"], true);
    assert_eq!(all_json["all"], true);
    assert!(!tmp_file.exists());
    assert!(!db_path.exists());
    assert!(!wal_file.exists());
    assert!(!shm_file.exists());
    assert!(!session.worktree_path.exists());
    assert_eq!(
        all_json["pruned_worktrees"].as_array().unwrap(),
        &vec![Value::String("stale-1".to_owned())]
    );

    // Tracked files remain untouched and working tree is clean.
    assert!(root.join("docs/vision/items/7K/PV-7K2M9P4X.toml").exists());
    let status = repo.git(&["status", "--porcelain"]);
    assert!(
        status.trim().is_empty(),
        "expected clean git status, got: {status}"
    );
}

#[test]
fn migrate_v1_0_is_idempotent_and_dry_run_makes_no_edits() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    let item_path = root.join("docs/vision/items/7K/PV-7K2M9P4X.toml");
    let before = fs::read_to_string(&item_path).unwrap();

    let dry = run_doctree(&[
        "--root",
        root_s,
        "--json",
        "migrate",
        "--to",
        "1.0",
        "--dry-run",
    ]);
    assert!(dry.status.success(), "stderr: {}", stderr_str(&dry));
    let dry_json = parse_json_stdout(&dry);
    assert_eq!(dry_json["ok"], true);
    assert_eq!(dry_json["target_version"], "1.0");
    assert_eq!(dry_json["items_checked"], 5);
    assert_eq!(dry_json["items_migrated"], 0);
    assert_eq!(dry_json["files_changed"].as_array().unwrap().len(), 0);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(fs::read_to_string(&item_path).unwrap(), before);

    let first = run_doctree(&["--root", root_s, "--json", "migrate", "--to", "1.0"]);
    assert!(first.status.success(), "stderr: {}", stderr_str(&first));
    let first_json = parse_json_stdout(&first);
    assert_eq!(first_json["ok"], true);
    assert_eq!(first_json["items_checked"], 5);
    assert_eq!(first_json["items_migrated"], 0);
    assert_eq!(first_json["dry_run"], false);

    let second = run_doctree(&["--root", root_s, "--json", "migrate", "--to", "1.0"]);
    assert!(second.status.success());
    assert_eq!(first_json, parse_json_stdout(&second));
    assert_eq!(fs::read_to_string(&item_path).unwrap(), before);
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "");

    // Unsupported version fails cleanly.
    let bad = run_doctree(&["--root", root_s, "migrate", "--to", "9.9"]);
    assert!(!bad.status.success());
}
