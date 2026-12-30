use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use doctree_git::test_support::TempGitRepo;
use serde_json::Value;

fn doctree_bin() -> &'static str {
    env!("CARGO_BIN_EXE_doctree")
}

fn examples_vision_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vision")
}

fn run_doctree(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut cmd = Command::new(doctree_bin());
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.output().expect("execute doctree binary")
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
    repo.write_file(".gitignore", ".cache/\n");
    repo.commit_all("initial vision baseline");
    repo.tag("v1.0");
    repo
}

#[test]
fn index_rebuild_sync_and_ephemeral_ref() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();
    let db_path = root.join(".cache/doctree.db");

    // Ephemeral --ref index must NOT create .cache/doctree.db on disk.
    let ref_only = run_doctree(
        &["--root", root_s, "--json", "index", "--ref", "v1.0"],
        None,
    );
    assert!(
        ref_only.status.success(),
        "stderr: {}",
        stderr_str(&ref_only)
    );
    let ref_json = parse_json_stdout(&ref_only);
    assert_eq!(ref_json["ok"], true);
    assert_eq!(ref_json["mode"], "in_memory");
    assert_eq!(ref_json["git_ref"], "v1.0");
    assert_eq!(ref_json["items_total"], 5);
    assert_eq!(ref_json["suspect_links"], 0);
    assert!(!db_path.exists(), "--ref must not write database to disk");

    // Reject conflicting --rebuild --ref flags.
    let conflict = run_doctree(
        &["--root", root_s, "index", "--rebuild", "--ref", "v1.0"],
        None,
    );
    assert!(!conflict.status.success());

    // Full rebuild creates .cache/doctree.db with 5 items and 0 suspect links.
    let rebuild = run_doctree(&["--root", root_s, "--json", "index", "--rebuild"], None);
    assert!(rebuild.status.success(), "stderr: {}", stderr_str(&rebuild));
    let rebuild_json = parse_json_stdout(&rebuild);
    assert_eq!(rebuild_json["ok"], true);
    assert_eq!(rebuild_json["mode"], "rebuilt");
    assert_eq!(rebuild_json["db_path"], ".cache/doctree.db");
    assert_eq!(rebuild_json["documents_total"], 1);
    assert_eq!(rebuild_json["items_total"], 5);
    assert_eq!(rebuild_json["suspect_links"], 0);
    assert_eq!(rebuild_json["unratified_items"], 0);
    assert!(db_path.is_file());

    // Second plain index call reports up_to_date.
    let up_to_date = run_doctree(&["--root", root_s, "--json", "index"], None);
    assert!(
        up_to_date.status.success(),
        "stderr: {}",
        stderr_str(&up_to_date)
    );
    assert_eq!(parse_json_stdout(&up_to_date)["mode"], "up_to_date");

    // Human-readable index output works too.
    let human_idx = run_doctree(&["--root", root_s, "index"], None);
    assert!(human_idx.status.success());
    assert!(stdout_str(&human_idx).contains("up_to_date"));
}

#[test]
fn search_filters_and_hyphenated_ids() {
    let repo = setup_vision_repo();
    let root_s = repo.path().to_str().unwrap();

    // Search "homeostasis" finds PV-7K2M9P4X.
    let search = run_doctree(&["--root", root_s, "search", "homeostasis", "--json"], None);
    assert!(search.status.success(), "stderr: {}", stderr_str(&search));
    let search_json = parse_json_stdout(&search);
    let hits = search_json["hits"].as_array().unwrap();
    assert!(!hits.is_empty(), "expected hits for 'homeostasis'");
    assert!(
        hits.iter().any(|h| h["id"] == "PV-7K2M9P4X"),
        "expected PV-7K2M9P4X in search hits: {hits:?}"
    );

    // Search with --kind, --tag, --status, --doc (after subcommand), --limit, --offset.
    let filtered = run_doctree(
        &[
            "--root",
            root_s,
            "search",
            "homeostasis",
            "--doc",
            "vision",
            "--kind",
            "invariant",
            "--tag",
            "memory,pruning",
            "--status",
            "active",
            "--limit",
            "5",
            "--offset",
            "0",
            "--json",
        ],
        None,
    );
    assert!(
        filtered.status.success(),
        "stderr: {}",
        stderr_str(&filtered)
    );
    let filtered_hits = parse_json_stdout(&filtered)["hits"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(filtered_hits.len(), 1);
    assert_eq!(filtered_hits[0]["id"], "PV-7K2M9P4X");

    // Hyphenated ID search does not trigger FTS5 syntax errors.
    let id_search = run_doctree(&["--root", root_s, "search", "PV-7K2M9P4X", "--json"], None);
    assert!(
        id_search.status.success(),
        "stderr: {}",
        stderr_str(&id_search)
    );
    let id_hits = parse_json_stdout(&id_search)["hits"]
        .as_array()
        .unwrap()
        .clone();
    assert!(id_hits.iter().any(|h| h["id"] == "PV-7K2M9P4X"));

    // Human-readable search output.
    let human_search = run_doctree(&["--root", root_s, "search", "homeostasis"], None);
    assert!(human_search.status.success());
    assert!(stdout_str(&human_search).contains("PV-7K2M9P4X"));

    // Invalid kind filter fails cleanly.
    let bad_kind = run_doctree(
        &["--root", root_s, "search", "homeostasis", "--kind", "bogus"],
        None,
    );
    assert!(!bad_kind.status.success());
}

#[test]
fn coverage_and_suspect_detect_upstream_mutation_without_clobbering_ref() {
    let repo = setup_vision_repo();
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // Coverage JSON and human output (including --doc after subcommand).
    let cov = run_doctree(
        &["--root", root_s, "coverage", "--doc", "vision", "--json"],
        None,
    );
    assert!(cov.status.success(), "stderr: {}", stderr_str(&cov));
    let cov_json = parse_json_stdout(&cov);
    assert_eq!(cov_json["doc"], "vision");
    assert_eq!(cov_json["total_items"], 5);
    assert_eq!(cov_json["suspect_link_count"], 0);
    assert_eq!(cov_json["unratified_count"], 0);
    assert_eq!(cov_json["by_kind"]["invariant"], 2);

    let human_cov = run_doctree(&["--root", root_s, "coverage"], None);
    assert!(human_cov.status.success());
    assert!(stdout_str(&human_cov).contains("Total items: 5"));

    // Initially zero suspect links.
    let sus0 = run_doctree(
        &["--root", root_s, "suspect", "--doc", "vision", "--json"],
        None,
    );
    assert!(sus0.status.success(), "stderr: {}", stderr_str(&sus0));
    assert_eq!(parse_json_stdout(&sus0)["count"], 0);
    assert!(stdout_str(&run_doctree(&["--root", root_s, "suspect"], None)).contains("No suspect"));

    // Mutate PV-5M8P2R6C statement + update hashes (leaving PV-7K2M9P4X link target_hash stale).
    let principle_path = root.join("docs/vision/items/5M/PV-5M8P2R6C.toml");
    let principle_text = fs::read_to_string(&principle_path).unwrap();
    fs::write(
        &principle_path,
        principle_text.replace(
            "finite, commodity hardware",
            "strictly bounded edge hardware",
        ),
    )
    .unwrap();
    let fmt_upd = run_doctree(&["--root", root_s, "fmt", "--update-hashes"], None);
    assert!(fmt_upd.status.success(), "stderr: {}", stderr_str(&fmt_upd));
    repo.commit_all("tighten hardware principle");

    // Plain `suspect` transparently syncs and surfaces PV-7K2M9P4X -> PV-5M8P2R6C.
    let sus1 = run_doctree(
        &[
            "--root", root_s, "suspect", "--doc", "vision", "--limit", "10", "--offset", "0",
            "--json",
        ],
        None,
    );
    assert!(sus1.status.success(), "stderr: {}", stderr_str(&sus1));
    let sus1_json = parse_json_stdout(&sus1);
    assert_eq!(sus1_json["count"], 1);
    assert_eq!(sus1_json["suspect_links"][0]["src_id"], "PV-7K2M9P4X");
    assert_eq!(sus1_json["suspect_links"][0]["relation"], "justified_by");
    assert_eq!(sus1_json["suspect_links"][0]["dst_id"], "PV-5M8P2R6C");

    let human_sus = run_doctree(&["--root", root_s, "suspect"], None);
    assert!(human_sus.status.success());
    assert!(stdout_str(&human_sus).contains("PV-7K2M9P4X --[justified_by]--> PV-5M8P2R6C"));

    // Ephemeral --ref v1.0 still sees 0 suspect links and does not overwrite on-disk DB.
    let ref_v1 = run_doctree(
        &["--root", root_s, "--json", "index", "--ref", "v1.0"],
        None,
    );
    assert!(ref_v1.status.success(), "stderr: {}", stderr_str(&ref_v1));
    assert_eq!(parse_json_stdout(&ref_v1)["suspect_links"], 0);

    let sus_still_1 = run_doctree(&["--root", root_s, "suspect", "--json"], None);
    assert!(sus_still_1.status.success());
    assert_eq!(parse_json_stdout(&sus_still_1)["count"], 1);
}

fn apply_diff_mutations(repo: &TempGitRepo) -> String {
    let root = repo.path();
    let root_s = root.to_str().unwrap();

    // 1. Normative edit on PV-5M8P2R6C.
    let p_path = root.join("docs/vision/items/5M/PV-5M8P2R6C.toml");
    let p_text = fs::read_to_string(&p_path).unwrap();
    fs::write(
        &p_path,
        p_text.replace("finite, commodity hardware", "bounded edge hardware"),
    )
    .unwrap();

    // 2. Cosmetic edit (notes only) on PV-3F9A2K7M.
    let prob_path = root.join("docs/vision/items/3F/PV-3F9A2K7M.toml");
    let prob_text = fs::read_to_string(&prob_path).unwrap();
    fs::write(
        &prob_path,
        prob_text.replace(
            "rationale = \"Captures the core structural rigidity of offline monolithic tensor optimization.\"",
            "rationale = \"Captures the core structural rigidity of offline monolithic tensor optimization.\"\nnotes = \"Editorial clarification for M2 diff test.\"",
        ),
    )
    .unwrap();

    // 3. Tombstone PV-9R4T6W1N (active -> retired) with lifecycle block.
    let ver_path = root.join("docs/vision/items/9R/PV-9R4T6W1N.toml");
    let ver_text = fs::read_to_string(&ver_path).unwrap();
    let ver_retired = ver_text.replace("status = \"active\"", "status = \"retired\"")
        + "\n[lifecycle]\nretired_reason = \"Replaced by next-gen endurance harness.\"\n";
    fs::write(&ver_path, ver_retired).unwrap();

    // 4. Add a new item via `doctree new` and link it to PV-7K2M9P4X.
    let created = run_doctree(
        &[
            "--root",
            root_s,
            "--doc",
            "vision",
            "--json",
            "new",
            "--kind",
            "note",
            "--title",
            "Added Telemetry Note",
            "--statement",
            "Track memory headroom during long-horizon tests.",
            "--author",
            "@tester",
            "--section",
            "sec-dod",
        ],
        None,
    );
    assert!(created.status.success(), "stderr: {}", stderr_str(&created));
    let created_json = parse_json_stdout(&created);
    let new_id = created_json["id"].as_str().unwrap().to_owned();
    let new_path = root.join(created_json["path"].as_str().unwrap());
    let mut new_text = fs::read_to_string(&new_path).unwrap();
    new_text.push_str("\n[[links]]\nrelation = \"justified_by\"\ntarget = \"PV-7K2M9P4X\"\n");
    fs::write(&new_path, new_text).unwrap();

    let fmt_upd = run_doctree(&["--root", root_s, "fmt", "--update-hashes"], None);
    assert!(fmt_upd.status.success(), "stderr: {}", stderr_str(&fmt_upd));
    repo.commit_all("apply normative, cosmetic, tombstone, and addition changes");
    new_id
}

#[test]
fn diff_reports_added_normative_cosmetic_tombstoned_and_links() {
    let repo = setup_vision_repo();
    let root_s = repo.path().to_str().unwrap();

    // Invalid diff range syntax fails cleanly.
    for bad_range in ["v1.0", "..HEAD", "v1.0..", "v1.0...HEAD"] {
        let out = run_doctree(&["--root", root_s, "diff", bad_range], None);
        assert!(
            !out.status.success(),
            "expected invalid range '{bad_range}' to fail"
        );
    }

    let new_id = apply_diff_mutations(&repo);

    // JSON diff output.
    let diff_json_out = run_doctree(&["--root", root_s, "--json", "diff", "v1.0..HEAD"], None);
    assert!(
        diff_json_out.status.success(),
        "stderr: {}",
        stderr_str(&diff_json_out)
    );
    let diff = parse_json_stdout(&diff_json_out);
    assert_eq!(diff["base_ref"], "v1.0");
    assert_eq!(diff["head_ref"], "HEAD");
    assert!(
        diff["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == new_id)
    );
    assert!(
        diff["modified_normative"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == "PV-5M8P2R6C")
    );
    assert!(
        diff["modified_cosmetic"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == "PV-3F9A2K7M")
    );
    assert!(
        diff["status_changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == "PV-9R4T6W1N"
                && i["base_status"] == "active"
                && i["head_status"] == "retired")
    );
    assert!(
        diff["tombstoned"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == "PV-9R4T6W1N")
    );
    assert!(diff["links_added"].as_array().unwrap().iter().any(|l| {
        l["src_id"] == new_id && l["relation"] == "justified_by" && l["dst_id"] == "PV-7K2M9P4X"
    }));

    // Human diff output.
    let diff_human = run_doctree(&["--root", root_s, "diff", "v1.0..HEAD"], None);
    assert!(diff_human.status.success());
    let text = stdout_str(&diff_human);
    assert!(text.contains("Diff v1.0..HEAD"));
    assert!(text.contains("Added (1):"));
    assert!(text.contains("Normatively modified (1):"));
    // Both PV-3F9A2K7M (notes) and PV-9R4T6W1N (status/lifecycle) kept their normative_hash.
    assert!(text.contains("Cosmetically modified (2):"));
    assert!(text.contains("Status changed (1):"));
    assert!(text.contains("Tombstoned (1):"));
    assert!(text.contains("Links added (1):"));

    // Read-only diff leaves working tree clean.
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "");
}
