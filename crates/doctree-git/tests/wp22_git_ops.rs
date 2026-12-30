use std::path::PathBuf;

use doctree_core::ItemStatus;
use doctree_git::test_support::TempGitRepo;
use doctree_git::{
    GitError, collect_provenance, diff_refs, head_commit_sha, load_workspace_at_ref,
    working_tree_digest,
};

fn vision_example_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision")
}

const ACTIVE_TOMBSTONE_SEED: &str = r#"#:schema ../../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-1B5C8D2Q"
doc = "vision"
kind = "invariant"
status = "active"
title = "Legacy Combined Resource & Parallelism Clause"
statement = """
(Historical record retained for auditability.) Combined fixed-budget homeostasis
with SIMD/SIMT silicon-native parallelism in a single requirement."""
rationale = "Original combined invariant prior to split."

[review]
normative_hash = "sha256:6d6aec234b416da03df5d0c75496aecc9abfe69667f954b0fa5f0cb0b182861a"

[authorship]
origin_author = "@lead-architect"
source_system = "human"
"#;

const NEW_SPLIT_TARGET_ITEM: &str = r#"#:schema ../../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-4N8Q1Z5W"
doc = "vision"
kind = "invariant"
status = "proposed"
title = "Silicon-Native Parallelism"
statement = """
All core update and inference loops must expose regular data parallelism
suitable for SIMD/SIMT execution without irregular pointer-chasing stalls."""
rationale = "Extracted from PV-1B5C8D2Q during atomic-claim split."

[authorship]
origin_author = "@lead-architect"
source_system = "human"
"#;

#[test]
fn handles_non_git_and_unborn_repositories_gracefully() {
    let non_git = tempfile::tempdir().expect("create tempdir");
    let tracked = vec!["doctree.toml".to_owned()];

    assert_eq!(head_commit_sha(non_git.path()).unwrap(), None);
    assert!(
        collect_provenance(non_git.path(), None, &tracked)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        load_workspace_at_ref(non_git.path(), "HEAD"),
        Err(GitError::NotARepository { .. })
    ));
    assert!(matches!(
        collect_provenance(non_git.path(), Some("HEAD"), &tracked),
        Err(GitError::NotARepository { .. })
    ));

    let unborn = TempGitRepo::new();
    unborn.write_file(
        "doctree.toml",
        "[project]\nname = \"x\"\nschema_version = \"1.0\"\n",
    );
    assert_eq!(head_commit_sha(unborn.path()).unwrap(), None);
    assert!(
        collect_provenance(unborn.path(), None, &tracked)
            .unwrap()
            .is_empty()
    );
}

struct FourCommitFixture {
    repo: TempGitRepo,
    c1: String,
    c2: String,
    c3: String,
    c4: String,
}

const TOMBSTONE_REL: &str = "docs/vision/items/1B/PV-1B5C8D2Q.toml";
const PROBLEM_REL: &str = "docs/vision/items/3F/PV-3F9A2K7M.toml";
const PRINCIPLE_REL: &str = "docs/vision/items/5M/PV-5M8P2R6C.toml";
const SPLIT_TARGET_REL: &str = "docs/vision/items/4N/PV-4N8Q1Z5W.toml";

fn build_four_commit_fixture() -> FourCommitFixture {
    let repo = TempGitRepo::new();
    let vision_src = vision_example_dir();

    // Commit 1: baseline v1.0 with PV-1B5C8D2Q still active.
    repo.copy_dir(&vision_src, "");
    let final_tombstone = std::fs::read_to_string(repo.path().join(TOMBSTONE_REL)).unwrap();
    repo.write_file(TOMBSTONE_REL, ACTIVE_TOMBSTONE_SEED);
    let c1 = repo.commit_all("Initial vision baseline");
    repo.annotated_tag("v1.0", "Vision specification v1.0");

    let original_problem = std::fs::read_to_string(repo.path().join(PROBLEM_REL)).unwrap();

    // Commit 2: cosmetic-only edit to PV-3F9A2K7M (rationale only, normative hash unchanged).
    let cosmetic_problem = original_problem.replace(
        "Captures the core structural rigidity of offline monolithic tensor optimization.",
        "Captures the core rigidity of offline training (clarified rationale).",
    );
    assert_ne!(cosmetic_problem, original_problem);
    repo.write_file(PROBLEM_REL, &cosmetic_problem);
    let c2 = repo.commit_all("Clarify rationale on PV-3F9A2K7M");

    // Commit 3: normative edit + new link on PV-3F9A2K7M.
    let normative_problem = format!(
        "{}\n[[links]]\nrelation = \"justified_by\"\ntarget = \"PV-5M8P2R6C\"\n",
        cosmetic_problem.replace(
            "prior competencies.",
            "prior competencies and deployed reliability.",
        )
    );
    repo.write_file(PROBLEM_REL, &normative_problem);
    let c3 = repo.commit_all("Refine PV-3F9A2K7M statement and link to principle");

    // Commit 4: split tombstone on PV-1B5C8D2Q + add replacement item PV-4N8Q1Z5W.
    repo.write_file(TOMBSTONE_REL, &final_tombstone);
    repo.write_file(SPLIT_TARGET_REL, NEW_SPLIT_TARGET_ITEM);
    let c4 = repo.commit_all("Split PV-1B5C8D2Q into homeostasis and parallelism invariants");

    FourCommitFixture {
        repo,
        c1,
        c2,
        c3,
        c4,
    }
}

#[test]
fn provenance_and_ref_loading_end_to_end() {
    let f = build_four_commit_fixture();

    // Write an untracked file to ensure provenance and ref reads ignore uncommitted files.
    let untracked_rel = "docs/vision/items/UN/PV-UNTRCKED.toml";
    f.repo.write_file(untracked_rel, "# uncommitted\n");

    // HEAD SHA.
    assert_eq!(
        head_commit_sha(f.repo.path()).unwrap().as_deref(),
        Some(f.c4.as_str())
    );

    // Provenance at HEAD (single walk).
    let tracked = vec![
        PROBLEM_REL.to_owned(),
        PRINCIPLE_REL.to_owned(),
        TOMBSTONE_REL.to_owned(),
        SPLIT_TARGET_REL.to_owned(),
        untracked_rel.to_owned(),
    ];
    let prov = collect_provenance(f.repo.path(), None, &tracked).unwrap();

    assert_eq!(prov.len(), 4);
    assert!(!prov.contains_key(untracked_rel));

    let p_problem = &prov[PROBLEM_REL];
    assert_eq!(p_problem.first_commit_sha, f.c1);
    assert_eq!(p_problem.last_commit_sha, f.c3);
    assert_eq!(
        p_problem.last_committer,
        "Doctree Test <doctree-test@example.com>"
    );
    assert_eq!(p_problem.last_commit_at.len(), 20);
    assert!(p_problem.last_commit_at.ends_with('Z'));

    let p_principle = &prov[PRINCIPLE_REL];
    assert_eq!(p_principle.first_commit_sha, f.c1);
    assert_eq!(p_principle.last_commit_sha, f.c1);

    let p_tombstone = &prov[TOMBSTONE_REL];
    assert_eq!(p_tombstone.first_commit_sha, f.c1);
    assert_eq!(p_tombstone.last_commit_sha, f.c4);

    let p_new = &prov[SPLIT_TARGET_REL];
    assert_eq!(p_new.first_commit_sha, f.c4);
    assert_eq!(p_new.last_commit_sha, f.c4);

    // Provenance pinned at annotated tag v1.0.
    let prov_v1 = collect_provenance(f.repo.path(), Some("v1.0"), &tracked).unwrap();
    assert_eq!(prov_v1[PROBLEM_REL].first_commit_sha, f.c1);
    assert_eq!(prov_v1[PROBLEM_REL].last_commit_sha, f.c1);
    assert!(!prov_v1.contains_key(SPLIT_TARGET_REL));

    // Point-in-time workspace loading at v1.0 (zero working-tree mutation).
    let ws_v1 = load_workspace_at_ref(f.repo.path(), "v1.0").unwrap();
    assert_eq!(ws_v1.all_items().len(), 5);
    assert!(ws_v1.item("PV-4N8Q1Z5W").is_none());
    assert_eq!(
        ws_v1.item("PV-1B5C8D2Q").unwrap().item.status,
        ItemStatus::Active
    );
    assert!(
        ws_v1
            .item("PV-3F9A2K7M")
            .unwrap()
            .item
            .statement
            .contains("prior competencies.")
    );
    assert_eq!(ws_v1.item("PV-3F9A2K7M").unwrap().item.links, []);
    assert!(ws_v1.extension_schemas.is_registered("hardware"));
    assert!(ws_v1.extension_schemas.is_registered("verification"));

    // Confirm working tree still holds HEAD content untouched.
    let disk_problem = std::fs::read_to_string(f.repo.path().join(PROBLEM_REL)).unwrap();
    assert!(disk_problem.contains("deployed reliability."));
}

#[test]
fn diff_refs_classifies_normative_cosmetic_links_and_tombstones() {
    let f = build_four_commit_fixture();

    // Semantic diff: v1.0 -> c2 (cosmetic only).
    let cosmetic_diff = diff_refs(f.repo.path(), "v1.0", &f.c2).unwrap();
    assert_eq!(cosmetic_diff.added, []);
    assert_eq!(cosmetic_diff.removed, []);
    assert_eq!(cosmetic_diff.modified_normative, []);
    assert_eq!(cosmetic_diff.modified_cosmetic.len(), 1);
    assert_eq!(cosmetic_diff.modified_cosmetic[0].id, "PV-3F9A2K7M");
    assert_eq!(
        cosmetic_diff.modified_cosmetic[0].base_hash,
        cosmetic_diff.modified_cosmetic[0].head_hash
    );
    assert!(
        cosmetic_diff.modified_cosmetic[0]
            .changed_fields
            .contains(&"rationale".to_owned())
    );
    assert_eq!(cosmetic_diff.tombstoned, []);
    assert_eq!(cosmetic_diff.links_added, []);

    // Semantic diff: v1.0 -> HEAD.
    let full_diff = diff_refs(f.repo.path(), "v1.0", "HEAD").unwrap();
    assert_eq!(full_diff.base_ref, "v1.0");
    assert_eq!(full_diff.head_ref, "HEAD");
    assert_eq!(full_diff.added.len(), 1);
    assert_eq!(full_diff.added[0].id, "PV-4N8Q1Z5W");
    assert_eq!(full_diff.removed, []);

    assert_eq!(full_diff.modified_normative.len(), 1);
    let norm_change = &full_diff.modified_normative[0];
    assert_eq!(norm_change.id, "PV-3F9A2K7M");
    assert_ne!(norm_change.base_hash, norm_change.head_hash);
    assert!(norm_change.changed_fields.contains(&"statement".to_owned()));
    assert!(norm_change.changed_fields.contains(&"links".to_owned()));

    assert_eq!(full_diff.status_changed.len(), 1);
    assert_eq!(full_diff.status_changed[0].id, "PV-1B5C8D2Q");
    assert_eq!(full_diff.status_changed[0].base_status, ItemStatus::Active);
    assert_eq!(full_diff.status_changed[0].head_status, ItemStatus::Split);

    assert_eq!(full_diff.tombstoned.len(), 1);
    assert_eq!(full_diff.tombstoned[0].id, "PV-1B5C8D2Q");

    assert_eq!(full_diff.links_added.len(), 1);
    assert_eq!(full_diff.links_added[0].src_id, "PV-3F9A2K7M");
    assert_eq!(full_diff.links_added[0].relation, "justified_by");
    assert_eq!(full_diff.links_added[0].dst_id, "PV-5M8P2R6C");
    assert_eq!(full_diff.links_removed, []);

    // Round-trip JSON determinism check.
    let json = serde_json::to_string(&full_diff).unwrap();
    let roundtrip: doctree_git::RefDiffReport = serde_json::from_str(&json).unwrap();
    assert_eq!(roundtrip, full_diff);

    // Invalid ref returns RefNotFound.
    assert!(matches!(
        diff_refs(f.repo.path(), "does-not-exist", "HEAD"),
        Err(GitError::RefNotFound { .. })
    ));
}

#[test]
fn supports_workspace_in_repository_subdirectory() {
    let repo = TempGitRepo::new();
    let sub_ws = repo.path().join("specs/vision");
    repo.copy_dir(&vision_example_dir(), "specs/vision");
    let c1 = repo.commit_all("Add vision workspace in subdir");
    repo.tag("sub-v1");

    let rel_item = "docs/vision/items/3F/PV-3F9A2K7M.toml";
    let original = std::fs::read_to_string(sub_ws.join(rel_item)).unwrap();
    let updated = original.replace("offline monolithic", "offline static monolithic");
    std::fs::write(sub_ws.join(rel_item), updated).unwrap();
    let c2 = repo.commit_all("Edit item under subdir workspace");

    let prov = collect_provenance(&sub_ws, None, &[rel_item.to_owned()]).unwrap();
    assert_eq!(prov[rel_item].first_commit_sha, c1);
    assert_eq!(prov[rel_item].last_commit_sha, c2);

    let ws_v1 = load_workspace_at_ref(&sub_ws, "sub-v1").unwrap();
    assert_eq!(ws_v1.all_items().len(), 5);

    let report = diff_refs(&sub_ws, "sub-v1", "HEAD").unwrap();
    assert_eq!(report.modified_cosmetic.len(), 1);
    assert_eq!(report.modified_cosmetic[0].id, "PV-3F9A2K7M");
}

#[test]
fn working_tree_digest_is_order_independent_and_tracks_edits_and_deletions() {
    let repo = TempGitRepo::new();
    repo.write_file("a.toml", "value = 1\n");
    repo.write_file("dir/b.toml", "value = 2\n");

    let d1 =
        working_tree_digest(repo.path(), &["a.toml".to_owned(), "dir/b.toml".to_owned()]).unwrap();
    let d2 = working_tree_digest(
        repo.path(),
        &[
            "./dir\\b.toml".to_owned(),
            "a.toml".to_owned(),
            "a.toml".to_owned(),
        ],
    )
    .unwrap();

    assert!(d1.starts_with("sha256:"));
    assert_eq!(d1.len(), "sha256:".len() + 64);
    assert_eq!(d1, d2);

    // Editing a file changes the digest.
    repo.write_file("a.toml", "value = 99\n");
    let d3 =
        working_tree_digest(repo.path(), &["a.toml".to_owned(), "dir/b.toml".to_owned()]).unwrap();
    assert_ne!(d1, d3);

    // Deleting a tracked file changes the digest without failing.
    repo.remove_file("dir/b.toml");
    let d4 =
        working_tree_digest(repo.path(), &["a.toml".to_owned(), "dir/b.toml".to_owned()]).unwrap();
    assert_ne!(d3, d4);
}

#[test]
fn merge_commit_does_not_steal_last_commit_of_untouched_files() {
    let repo = TempGitRepo::new();
    repo.write_file("a.txt", "base-a\n");
    repo.write_file("b.txt", "base-b\n");
    let c_base = repo.commit_all("base");

    repo.git(&["checkout", "-b", "feature"]);
    repo.write_file("a.txt", "feature-a\n");
    let c_feat = repo.commit_all("touch a on feature");

    repo.git(&["checkout", "main"]);
    repo.write_file("b.txt", "main-b\n");
    let c_main = repo.commit_all("touch b on main");

    repo.git(&["merge", "--no-ff", "feature", "-m", "merge feature"]);

    let prov =
        collect_provenance(repo.path(), None, &["a.txt".to_owned(), "b.txt".to_owned()]).unwrap();

    assert_eq!(prov["a.txt"].first_commit_sha, c_base);
    assert_eq!(prov["a.txt"].last_commit_sha, c_feat);
    assert_eq!(prov["b.txt"].first_commit_sha, c_base);
    assert_eq!(prov["b.txt"].last_commit_sha, c_main);
}
