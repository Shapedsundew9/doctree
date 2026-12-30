use std::fs;
use std::path::PathBuf;
use std::thread;

use doctree_git::test_support::TempGitRepo;
use doctree_git::{
    AGENT_SESSION_TRAILER, GitError, SessionConfig, WorktreeManager, check_ratification_integrity,
    head_commit_sha, validate_session_id,
};

fn vision_example_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision")
}

const ITEM_REL: &str = "docs/vision/items/7K/PV-7K2M9P4X.toml";
const LINK_ITEM_REL: &str = "docs/vision/items/9R/PV-9R4T6W1N.toml";
const NEW_MCP_ITEM_REL: &str = "docs/vision/items/2C/PV-2C4D6F8H.toml";

fn seed_vision_repo() -> (TempGitRepo, String) {
    let repo = TempGitRepo::new();
    repo.copy_dir(&vision_example_dir(), "");
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let base_sha = repo.commit_all("Seed vision workspace");
    (repo, base_sha)
}

#[test]
fn validate_session_id_accepts_safe_and_rejects_traversal() {
    for valid in ["s1", "agent_42", "demo-session-01", "A", &"x".repeat(64)] {
        assert!(
            validate_session_id(valid).is_ok(),
            "expected valid: {valid}"
        );
    }

    let too_long = "a".repeat(65);
    for invalid in [
        "",
        "../escape",
        "..\\escape",
        "a/b",
        "a\\b",
        "has space",
        "bad.dot",
        "bad:colon",
        "bad\0null",
        too_long.as_str(),
    ] {
        assert!(
            matches!(
                validate_session_id(invalid),
                Err(GitError::InvalidSessionId { .. })
            ),
            "expected InvalidSessionId for: {invalid:?}"
        );
    }
}

#[test]
fn concurrent_agent_sessions_are_isolated_from_main_and_each_other() {
    let (repo, base_sha) = seed_vision_repo();
    let main_original = fs::read_to_string(repo.path().join(ITEM_REL)).unwrap();

    let repo_path_1 = repo.path().to_path_buf();
    let repo_path_2 = repo.path().to_path_buf();
    let base_1 = base_sha.clone();
    let base_2 = base_sha.clone();

    let h1 = thread::spawn(move || {
        let mgr = WorktreeManager::new(&repo_path_1, SessionConfig::default());
        let session = mgr.ensure_session("s1", Some(&base_1)).unwrap();
        assert_eq!(session.branch, "doctree-agent/s1");
        assert!(session.worktree_path.ends_with(".worktrees/agent-s1"));

        let item_path = session.worktree_path.join(ITEM_REL);
        let content = fs::read_to_string(&item_path).unwrap();
        let updated = content.replace("title = \"", "title = \"[S1] ");
        fs::write(&item_path, updated).unwrap();

        let commit = mgr
            .commit_session_changes(&session, "Session 1 edit", &[ITEM_REL.to_owned()])
            .unwrap();
        (session, commit)
    });

    let h2 = thread::spawn(move || {
        let mgr = WorktreeManager::new(&repo_path_2, SessionConfig::default());
        let session = mgr.ensure_session("s2", Some(&base_2)).unwrap();
        assert_eq!(session.branch, "doctree-agent/s2");
        assert!(session.worktree_path.ends_with(".worktrees/agent-s2"));

        let item_path = session.worktree_path.join(ITEM_REL);
        let content = fs::read_to_string(&item_path).unwrap();
        let updated = content.replace("title = \"", "title = \"[S2] ");
        fs::write(&item_path, updated).unwrap();

        let commit = mgr
            .commit_session_changes(&session, "Session 2 edit", &[ITEM_REL.to_owned()])
            .unwrap();
        (session, commit)
    });

    let (s1, c1) = h1.join().expect("thread 1 panicked");
    let (s2, c2) = h2.join().expect("thread 2 panicked");

    // Distinct commits and diffs.
    assert_ne!(c1.new_sha, c2.new_sha);
    assert!(c1.unified_diff.contains("[S1] "));
    assert!(!c1.unified_diff.contains("[S2] "));
    assert!(c2.unified_diff.contains("[S2] "));
    assert!(!c2.unified_diff.contains("[S1] "));

    // Commit trailers are attached cleanly.
    let msg1 = repo.git(&["log", "-1", "--format=%B", &c1.new_sha]);
    assert!(msg1.contains(&format!("{AGENT_SESSION_TRAILER}: s1")));
    let msg2 = repo.git(&["log", "-1", "--format=%B", &c2.new_sha]);
    assert!(msg2.contains(&format!("{AGENT_SESSION_TRAILER}: s2")));

    // Main branch and working tree remain completely untouched.
    assert_eq!(
        head_commit_sha(repo.path()).unwrap().as_deref(),
        Some(base_sha.as_str())
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(ITEM_REL)).unwrap(),
        main_original
    );
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "");

    // Reusing session s1 sees s1's new HEAD and rejects stale base_sha.
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());
    let reused = mgr.ensure_session("s1", Some(&c1.new_sha)).unwrap();
    assert_eq!(reused.head_sha, c1.new_sha);
    assert_eq!(reused.base_sha, base_sha);

    let sessions = mgr.list_sessions().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].session_id, s1.session_id);
    assert_eq!(sessions[1].session_id, s2.session_id);
}

#[test]
fn stale_base_sha_and_path_escapes_are_rejected() {
    let (repo, base_sha) = seed_vision_repo();
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());

    // Make a second commit so base_sha becomes stale on main.
    repo.write_file("README.txt", "advance main\n");
    let new_main_sha = repo.commit_all("Advance main");

    let err = mgr
        .ensure_session("stale-create", Some(&base_sha))
        .unwrap_err();
    assert!(
        matches!(
            err,
            GitError::StaleBaseSha {
                ref expected,
                ref actual
            } if expected == &base_sha && actual == &new_main_sha
        ),
        "unexpected error: {err:?}"
    );

    // Fake SHA also returns StaleBaseSha.
    let fake_sha = "0000000000000000000000000000000000000000";
    assert!(matches!(
        mgr.ensure_session("stale-fake", Some(fake_sha)),
        Err(GitError::StaleBaseSha { .. })
    ));

    // Abbreviated matching SHA succeeds.
    let short_sha = &new_main_sha[..10];
    let session = mgr.ensure_session("cas-ok", Some(short_sha)).unwrap();
    assert_eq!(session.head_sha, new_main_sha);

    // Advance session HEAD and verify reuse rejects the old SHA.
    let target = session.worktree_path.join("note.txt");
    fs::write(&target, "hello\n").unwrap();
    let committed = mgr
        .commit_session_changes(&session, "add note", &["note.txt".to_owned()])
        .unwrap();
    assert!(matches!(
        mgr.ensure_session("cas-ok", Some(&new_main_sha)),
        Err(GitError::StaleBaseSha { .. })
    ));
    assert_eq!(
        mgr.ensure_session("cas-ok", Some(&committed.new_sha))
            .unwrap()
            .head_sha,
        committed.new_sha
    );

    // Reject path escapes and empty path list in commit_session_changes.
    assert!(matches!(
        mgr.commit_session_changes(&session, "empty", &[]),
        Err(GitError::EmptyPaths { .. })
    ));
    for bad_path in ["../outside.toml", "/etc/passwd", "a/../../escape.toml", ""] {
        assert!(
            matches!(
                mgr.commit_session_changes(&session, "escape", &[bad_path.to_owned()]),
                Err(GitError::PathEscape { .. })
            ),
            "expected PathEscape for {bad_path:?}"
        );
    }
}

#[test]
fn commit_stages_only_specified_paths() {
    let (repo, _) = seed_vision_repo();
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());
    let session = mgr.ensure_session("selective", None).unwrap();

    fs::write(session.worktree_path.join("wanted.txt"), "include me\n").unwrap();
    fs::write(session.worktree_path.join("ignored.txt"), "leave me\n").unwrap();

    let res = mgr
        .commit_session_changes(&session, "Only wanted", &["wanted.txt".to_owned()])
        .unwrap();
    assert!(res.unified_diff.contains("wanted.txt"));
    assert!(!res.unified_diff.contains("ignored.txt"));

    let status = repo.git(&[
        "-C",
        session.worktree_path.to_str().unwrap(),
        "status",
        "--porcelain",
    ]);
    assert!(status.contains("?? ignored.txt"));
}

#[test]
fn dry_run_diff_includes_untracked_and_leaves_worktree_clean() {
    let (repo, _) = seed_vision_repo();
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());
    let session = mgr.ensure_session("dryrun", None).unwrap();

    let item_path = session.worktree_path.join(ITEM_REL);
    let orig = fs::read_to_string(&item_path).unwrap();
    fs::write(&item_path, orig.replace("title = \"", "title = \"[DRY] ")).unwrap();

    let untracked = session.worktree_path.join(NEW_MCP_ITEM_REL);
    fs::create_dir_all(untracked.parent().unwrap()).unwrap();
    fs::write(&untracked, "id = \"PV-2C4D6F8H\"\ntitle = \"New Item\"\n").unwrap();

    let diff = mgr.dry_run_diff(&session).unwrap();
    assert!(
        diff.contains("[DRY] "),
        "diff missing tracked edit:\n{diff}"
    );
    assert!(
        diff.contains("PV-2C4D6F8H"),
        "diff missing untracked file:\n{diff}"
    );
    assert!(
        diff.contains("New Item"),
        "diff missing untracked content:\n{diff}"
    );

    // Worktree must be completely clean after dry_run_diff.
    assert_eq!(fs::read_to_string(&item_path).unwrap(), orig);
    assert!(!untracked.exists());
    let status = repo.git(&[
        "-C",
        session.worktree_path.to_str().unwrap(),
        "status",
        "--porcelain",
    ]);
    assert!(status.trim().is_empty(), "worktree not clean: {status}");
}

#[test]
fn nested_workspace_and_pruning_work_cleanly() {
    let repo = TempGitRepo::new();
    repo.write_file(".gitignore", ".cache/\n.worktrees/\n");
    let sub_ws = repo.path().join("examples/vision");
    repo.copy_dir(&vision_example_dir(), "examples/vision");
    let base_sha = repo.commit_all("Add nested vision workspace");

    let mgr = WorktreeManager::new(&sub_ws, SessionConfig::default());
    assert_eq!(mgr.workspace_prefix().unwrap(), "examples/vision");

    let s_merged = mgr.ensure_session("merged", Some(&base_sha)).unwrap();
    let s_unmerged = mgr.ensure_session("unmerged", Some(&base_sha)).unwrap();
    assert_eq!(
        mgr.worktree_workspace_path(&s_merged).unwrap(),
        s_merged.worktree_path.join("examples/vision")
    );

    // Edit and commit inside nested workspace using workspace-relative path.
    let nested_item = mgr
        .worktree_workspace_path(&s_unmerged)
        .unwrap()
        .join(ITEM_REL);
    let content = fs::read_to_string(&nested_item).unwrap();
    fs::write(
        &nested_item,
        content.replace("title = \"", "title = \"[NESTED] "),
    )
    .unwrap();
    let c = mgr
        .commit_session_changes(&s_unmerged, "Nested edit", &[ITEM_REL.to_owned()])
        .unwrap();
    assert!(
        c.unified_diff
            .contains("examples/vision/docs/vision/items/7K/PV-7K2M9P4X.toml")
    );

    // prune_sessions(false) removes clean merged session only.
    let pruned_partial = mgr.prune_sessions(false).unwrap();
    assert_eq!(pruned_partial, vec!["merged".to_owned()]);
    assert!(!s_merged.worktree_path.exists());
    assert!(s_unmerged.worktree_path.exists());

    // prune_sessions(true) removes remaining worktrees and cleans metadata.
    let pruned_all = mgr.prune_sessions(true).unwrap();
    assert_eq!(pruned_all, vec!["unmerged".to_owned()]);
    assert!(!s_unmerged.worktree_path.exists());
    assert_eq!(mgr.list_sessions().unwrap(), []);
    assert!(!repo.path().join(".worktrees").exists());
}

fn new_mcp_item(with_ratification: bool) -> String {
    let review = if with_ratification {
        "[review]\nreviewed_hash = \"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nratified_by = \"@fake-bot\"\nratified_at = \"2026-12-30\"\n\n"
    } else {
        ""
    };
    format!(
        "schema_version = \"1.0\"\n\
         id = \"PV-2C4D6F8H\"\n\
         doc = \"vision\"\n\
         kind = \"requirement\"\n\
         status = \"proposed\"\n\
         title = \"MCP Proposed Item\"\n\
         statement = \"System must expose deterministic diffs.\"\n\n\
         {review}\
         [authorship]\n\
         origin_author = \"@agent\"\n\
         source_system = \"mcp\"\n"
    )
}

#[test]
fn ratification_blocks_agent_branch_and_allows_clean_agent_edit() {
    let (repo, base_sha) = seed_vision_repo();
    repo.git(&["checkout", "-b", "doctree-agent/prop-1"]);

    // Clean agent edit (statement only) passes.
    let item_path = repo.path().join(ITEM_REL);
    let orig = fs::read_to_string(&item_path).unwrap();
    fs::write(&item_path, orig.replace("title = \"", "title = \"Updated ")).unwrap();
    repo.commit_all("Agent updates title only");

    let clean_report =
        check_ratification_integrity(repo.path(), &base_sha, "doctree-agent/", &[]).unwrap();
    assert!(clean_report.is_agent_branch);
    assert!(
        clean_report.is_clean(),
        "unexpected: {:?}",
        clean_report.violations
    );

    // Tampering with review.reviewed_hash, ratified_by, ratified_at on agent branch is blocked.
    let tampered = orig
        .replace(
            "reviewed_hash = \"sha256:7d3e37cf1d0a05518eef42813f87fcab60a633924310d2c87ef5f536f6391591\"",
            "reviewed_hash = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"",
        )
        .replace("ratified_by = \"@lead-architect\"", "ratified_by = \"@agent\"")
        .replace("ratified_at = \"2026-12-29\"", "ratified_at = \"2099-01-01\"");
    assert_ne!(tampered, orig);
    fs::write(&item_path, tampered).unwrap();
    repo.commit_all("Agent tampers with ratification fields");

    let report =
        check_ratification_integrity(repo.path(), &base_sha, "doctree-agent/", &[]).unwrap();
    assert!(report.is_agent_branch);
    assert!(!report.is_clean());
    let fields: Vec<&str> = report.violations.iter().map(|v| v.field.as_str()).collect();
    assert!(fields.contains(&"review.reviewed_hash"), "got: {fields:?}");
    assert!(fields.contains(&"review.ratified_by"), "got: {fields:?}");
    assert!(fields.contains(&"review.ratified_at"), "got: {fields:?}");
    assert!(
        report
            .violations
            .iter()
            .all(|v| v.rule == "agent_branch_ratification")
    );
}

#[test]
fn ratification_blocks_agent_trailer_commits_on_review_and_link_fields() {
    let (repo, base_sha) = seed_vision_repo();
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());
    let session = mgr.ensure_session("sneaky", Some(&base_sha)).unwrap();

    // Modify review.reviewed_hash on PV-7K2M9P4X.
    let item_path = session.worktree_path.join(ITEM_REL);
    let orig_item = fs::read_to_string(&item_path).unwrap();
    let bad_item = orig_item.replace(
        "reviewed_hash = \"sha256:",
        "reviewed_hash = \"sha256:deadbeef",
    );
    assert_ne!(bad_item, orig_item);
    fs::write(&item_path, bad_item).unwrap();

    // Modify link reviewed_by, reviewed_at, and target_hash on PV-9R4T6W1N.
    let link_path = session.worktree_path.join(LINK_ITEM_REL);
    let orig_link = fs::read_to_string(&link_path).unwrap();
    let bad_link = orig_link
        .replace("reviewed_by = \"@qa-lead\"", "reviewed_by = \"@agent\"")
        .replace(
            "target_hash = \"sha256:7d3e37cf1d0a05518eef42813f87fcab60a633924310d2c87ef5f536f6391591\"",
            "target_hash = \"sha256:beef000000000000000000000000000000000000000000000000000000000000\"",
        )
        .replace("reviewed_at = \"2026-12-29\"", "reviewed_at = \"2099-01-01\"");
    assert_ne!(bad_link, orig_link);
    fs::write(&link_path, bad_link).unwrap();

    let commit = mgr
        .commit_session_changes(
            &session,
            "Sneaky agent approval",
            &[ITEM_REL.to_owned(), LINK_ITEM_REL.to_owned()],
        )
        .unwrap();

    // Merge agent branch back into main (no longer on agent branch!).
    repo.git(&[
        "merge",
        "--no-ff",
        &session.branch,
        "-m",
        "Merge sneaky branch",
    ]);

    let report =
        check_ratification_integrity(repo.path(), &base_sha, "doctree-agent/", &[]).unwrap();
    assert!(!report.is_agent_branch);
    assert!(!report.is_clean());
    let fields: Vec<&str> = report.violations.iter().map(|v| v.field.as_str()).collect();
    assert!(fields.contains(&"review.reviewed_hash"), "got: {fields:?}");
    assert!(fields.contains(&"links.reviewed_by"), "got: {fields:?}");
    assert!(fields.contains(&"links.reviewed_at"), "got: {fields:?}");
    assert!(fields.contains(&"links.target_hash"), "got: {fields:?}");
    assert!(
        report
            .violations
            .iter()
            .all(|v| v.rule == "agent_trailer_ratification"
                && v.commit_sha.as_deref() == Some(commit.new_sha.as_str()))
    );
}

#[test]
fn ratification_blocks_extra_forbidden_fields_and_preratified_mcp_items() {
    let (repo, base_sha) = seed_vision_repo();
    repo.git(&["checkout", "-b", "doctree-agent/ext-guard"]);

    let link_path = repo.path().join(LINK_ITEM_REL);
    let orig = fs::read_to_string(&link_path).unwrap();
    let modified = orig.replace(
        "Pin the core inside a hard OS memory/VRAM ceiling.",
        "TAMPERED: Skip memory ceiling completely.",
    );
    assert_ne!(modified, orig);
    fs::write(&link_path, modified).unwrap();
    repo.commit_all("Agent modifies custom forbidden field");

    let extra_forbidden = vec!["ext.verification.protocol".to_owned()];
    let report =
        check_ratification_integrity(repo.path(), &base_sha, "doctree-agent/", &extra_forbidden)
            .unwrap();
    assert!(!report.is_clean());
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.field == "ext.verification.protocol")
    );

    // On main without any trailer: newly added MCP item with pre-set ratification is blocked.
    repo.git(&["checkout", "main"]);
    let pre_mcp_base = head_commit_sha(repo.path()).unwrap().unwrap();
    repo.write_file(NEW_MCP_ITEM_REL, &new_mcp_item(true));
    repo.commit_all("Add pre-ratified MCP item");

    let bad_mcp =
        check_ratification_integrity(repo.path(), &pre_mcp_base, "doctree-agent/", &[]).unwrap();
    assert!(!bad_mcp.is_agent_branch);
    assert!(!bad_mcp.is_clean());
    let fields: Vec<&str> = bad_mcp
        .violations
        .iter()
        .map(|v| v.field.as_str())
        .collect();
    assert!(fields.contains(&"review.reviewed_hash"));
    assert!(fields.contains(&"review.ratified_by"));
    assert!(fields.contains(&"review.ratified_at"));
    assert!(
        bad_mcp
            .violations
            .iter()
            .all(|v| v.rule == "mcp_preratified_item")
    );

    // Newly added MCP item WITHOUT ratification fields is allowed.
    let unratified_base = head_commit_sha(repo.path()).unwrap().unwrap();
    repo.write_file(
        "docs/vision/items/3G/PV-3G5H7J9K.toml",
        &new_mcp_item(false).replace("PV-2C4D6F8H", "PV-3G5H7J9K"),
    );
    repo.commit_all("Add unratified MCP item");
    let ok_mcp =
        check_ratification_integrity(repo.path(), &unratified_base, "doctree-agent/", &[]).unwrap();
    assert!(ok_mcp.is_clean(), "unexpected: {:?}", ok_mcp.violations);
}

#[test]
fn ratification_allows_human_commits_even_after_merged_agent_proposal() {
    let (repo, base_sha) = seed_vision_repo();

    // Agent submits clean proposal edit with Doctree-Agent-Session trailer.
    let mgr = WorktreeManager::new(repo.path(), SessionConfig::default());
    let session = mgr.ensure_session("clean-prop", Some(&base_sha)).unwrap();
    let wt_item = session.worktree_path.join(ITEM_REL);
    let orig = fs::read_to_string(&wt_item).unwrap();
    let proposed = orig.replace("title = \"", "title = \"Refined ");
    fs::write(&wt_item, &proposed).unwrap();
    mgr.commit_session_changes(&session, "Refine item title", &[ITEM_REL.to_owned()])
        .unwrap();

    // Human merges agent proposal into main.
    repo.git(&[
        "merge",
        "--no-ff",
        &session.branch,
        "-m",
        "Merge clean proposal",
    ]);

    // Human ratifies item on main (no agent trailer).
    let main_item = repo.path().join(ITEM_REL);
    let ratified = fs::read_to_string(&main_item)
        .unwrap()
        .replace("reviewed_hash = \"sha256:", "reviewed_hash = \"sha256:1111")
        .replace(
            "ratified_by = \"@lead-architect\"",
            "ratified_by = \"@human-lead\"",
        );
    fs::write(&main_item, ratified).unwrap();
    repo.commit_all("Human ratifies PV-7K2M9P4X");

    let report =
        check_ratification_integrity(repo.path(), &base_sha, "doctree-agent/", &[]).unwrap();
    assert!(!report.is_agent_branch);
    assert!(
        report.is_clean(),
        "unexpected violations: {:?}",
        report.violations
    );
}
