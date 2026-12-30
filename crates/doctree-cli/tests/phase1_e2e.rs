use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use doctree_core::is_valid_id_any_length;
use serde_json::Value;
use tempfile::TempDir;

fn doctree_bin() -> &'static str {
    env!("CARGO_BIN_EXE_doctree")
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

fn init_temp_workspace(tmp: &TempDir) -> PathBuf {
    let root = tmp.path().join("ws");
    let out = run_doctree(&["init", root.to_str().unwrap()], None);
    assert!(
        out.status.success(),
        "init failed:\nstdout: {}\nstderr: {}",
        stdout_str(&out),
        stderr_str(&out)
    );
    root
}

#[test]
fn init_scaffolds_valid_workspace_and_schema_export_works() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("my-specs");

    let out = run_doctree(
        &[
            "--json",
            "init",
            root.to_str().unwrap(),
            "--name",
            "demo-specs",
            "--prefix",
            "DS",
        ],
        None,
    );
    assert!(out.status.success(), "stderr: {}", stderr_str(&out));
    let json = parse_json_stdout(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["prefix"], "DS");

    for rel in [
        "doctree.toml",
        ".doctree/schemas/core-item.v1.schema.json",
        ".doctree/schemas/outline.v1.schema.json",
        ".doctree/schemas/config.v1.schema.json",
        ".doctree/schemas/ext/hardware.schema.json",
        ".doctree/schemas/ext/verification.schema.json",
        "docs/vision/doc.toml",
        "docs/vision/outline.toml",
    ] {
        assert!(root.join(rel).is_file(), "missing scaffolded file {rel}");
    }
    assert!(root.join("docs/vision/items").is_dir());

    // Re-init refuses to overwrite an existing workspace.
    let again = run_doctree(&["init", root.to_str().unwrap()], None);
    assert!(!again.status.success());

    // Explicit schema export works standalone outside any workspace.
    let export_dir = tmp.path().join("exported-schemas");
    let exp = run_doctree(
        &[
            "--json",
            "schema",
            "export",
            "--out",
            export_dir.to_str().unwrap(),
        ],
        Some(tmp.path()),
    );
    assert!(exp.status.success(), "stderr: {}", stderr_str(&exp));
    let exp_json = parse_json_stdout(&exp);
    assert_eq!(exp_json["ok"], true);
    assert_eq!(exp_json["files"].as_array().unwrap().len(), 3);
    assert!(export_dir.join("core-item.v1.schema.json").is_file());
    assert!(export_dir.join("outline.v1.schema.json").is_file());
    assert!(export_dir.join("config.v1.schema.json").is_file());

    // Fresh workspace passes fmt, validate, and render checks.
    let val = run_doctree(
        &[
            "--root",
            root.to_str().unwrap(),
            "--json",
            "validate",
            "--strict",
            "--check-coverage",
        ],
        None,
    );
    assert!(val.status.success(), "stdout: {}", stdout_str(&val));
    let val_json = parse_json_stdout(&val);
    assert_eq!(val_json["ok"], true);
    assert_eq!(val_json["error_count"], 0);
}

fn create_sample_item(
    root: &Path,
    kind: &str,
    title: &str,
    statement: &str,
    status: &str,
    section: Option<&str>,
    tags: Option<&str>,
) -> Value {
    let mut args = vec![
        "--root",
        root.to_str().unwrap(),
        "--doc",
        "vision",
        "--json",
        "new",
        "--kind",
        kind,
        "--title",
        title,
        "--statement",
        statement,
        "--author",
        "@alice",
        "--status",
        status,
    ];
    if let Some(sec) = section {
        args.extend(["--section", sec]);
    }
    if let Some(t) = tags {
        args.extend(["--tag", t]);
    }
    let out = run_doctree(&args, None);
    assert!(
        out.status.success(),
        "new failed:\nstdout: {}\nstderr: {}",
        stdout_str(&out),
        stderr_str(&out)
    );
    parse_json_stdout(&out)
}

#[test]
fn new_invalid_section_leaves_no_file() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);

    let bad = run_doctree(
        &[
            "--root",
            root.to_str().unwrap(),
            "--doc",
            "vision",
            "new",
            "--kind",
            "requirement",
            "--title",
            "Bad Section Item",
            "--statement",
            "Should not be written.",
            "--author",
            "@alice",
            "--section",
            "sec-does-not-exist",
        ],
        None,
    );
    assert!(!bad.status.success());
    assert_eq!(
        fs::read_dir(root.join("docs/vision/items"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn new_with_and_without_section() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);

    // Create item WITH --section from a nested directory to exercise upward discovery.
    let nested = root.join("docs/vision");
    let ok_sec = run_doctree(
        &[
            "--doc",
            "vision",
            "--json",
            "new",
            "--kind",
            "requirement",
            "--title",
            "Deterministic Output",
            "--statement",
            "Compilation must produce byte-identical output.",
            "--author",
            "@alice",
            "--section",
            "sec-overview",
            "--tag",
            "zeta,alpha",
        ],
        Some(&nested),
    );
    assert!(ok_sec.status.success(), "stderr: {}", stderr_str(&ok_sec));
    let created = parse_json_stdout(&ok_sec);
    let id1 = created["id"].as_str().unwrap();
    assert!(is_valid_id_any_length(id1), "invalid ID minted: {id1}");
    let item1_text = fs::read_to_string(root.join(created["path"].as_str().unwrap())).unwrap();
    assert!(
        item1_text.starts_with("#:schema ../../../../.doctree/schemas/core-item.v1.schema.json\n")
    );
    assert!(item1_text.contains("tags = [\"alpha\", \"zeta\"]"));
    assert!(
        fs::read_to_string(root.join("docs/vision/outline.toml"))
            .unwrap()
            .contains(id1)
    );

    let root_s = root.to_str().unwrap();
    assert!(
        run_doctree(&["--root", root_s, "fmt", "--check"], None)
            .status
            .success()
    );
    assert!(
        run_doctree(
            &["--root", root_s, "validate", "--strict", "--check-coverage"],
            None
        )
        .status
        .success()
    );

    // Create item WITHOUT --section -> triggers ORPHAN_ITEM under validate.
    let orphan = create_sample_item(
        &root,
        "note",
        "Unplaced Note",
        "Not yet placed in outline.",
        "draft",
        None,
        None,
    );
    let id2 = orphan["id"].as_str().unwrap();
    assert_ne!(id1, id2);

    let val_orphan = run_doctree(&["--root", root_s, "--json", "validate"], None);
    assert!(!val_orphan.status.success());
    let val_json = parse_json_stdout(&val_orphan);
    assert_eq!(val_json["ok"], false);
    assert!(
        val_json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "ORPHAN_ITEM" && d["item_id"] == id2)
    );
}

#[test]
fn fmt_check_drift_detection_and_update_hashes_preserves_reviewed_hash() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);
    let root_s = root.to_str().unwrap();

    let created = create_sample_item(
        &root,
        "requirement",
        "Hash Stability",
        "Original requirement statement.",
        "active",
        Some("sec-overview"),
        Some("b,a"),
    );
    let rel_path = created["path"].as_str().unwrap();
    let orig_hash = created["normative_hash"].as_str().unwrap();
    let item_path = root.join(rel_path);

    let raw = fs::read_to_string(&item_path).unwrap();
    let ratified = raw.replace(
        &format!("normative_hash = \"{orig_hash}\""),
        &format!(
            "normative_hash = \"{orig_hash}\"\nreviewed_hash = \"{orig_hash}\"\nratified_by = \"@lead\"\nratified_at = \"2026-12-30\""
        ),
    );
    let drifted = ratified.replace("tags = [\"a\", \"b\"]", "tags = [\"b\", \"a\"]");
    fs::write(&item_path, &drifted).unwrap();

    // fmt --check detects drift without modifying the file.
    let check_fail = run_doctree(&["--root", root_s, "--json", "fmt", "--check"], None);
    assert!(!check_fail.status.success());
    let check_json = parse_json_stdout(&check_fail);
    assert_eq!(check_json["changed_files"], serde_json::json!([rel_path]));
    assert_eq!(fs::read_to_string(&item_path).unwrap(), drifted);

    assert!(
        run_doctree(&["--root", root_s, "fmt"], None)
            .status
            .success()
    );
    assert!(
        run_doctree(&["--root", root_s, "fmt", "--check"], None)
            .status
            .success()
    );

    // Edit normative statement -> strict validate fails with NORMATIVE_HASH_MISMATCH.
    let edited = fs::read_to_string(&item_path).unwrap().replace(
        "Original requirement statement.",
        "Updated normative statement.",
    );
    fs::write(&item_path, &edited).unwrap();
    let strict_fail = run_doctree(&["--root", root_s, "--json", "validate", "--strict"], None);
    assert!(!strict_fail.status.success());
    assert!(
        parse_json_stdout(&strict_fail)["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "NORMATIVE_HASH_MISMATCH")
    );

    // fmt --update-hashes updates normative_hash WITHOUT touching reviewed_hash.
    let upd = run_doctree(
        &["--root", root_s, "--json", "fmt", "--update-hashes"],
        None,
    );
    assert!(upd.status.success(), "stderr: {}", stderr_str(&upd));
    assert_eq!(
        parse_json_stdout(&upd)["updated_hashes"],
        serde_json::json!([rel_path])
    );

    let after_update = fs::read_to_string(&item_path).unwrap();
    assert!(after_update.contains(&format!("reviewed_hash = \"{orig_hash}\"")));
    assert!(!after_update.contains(&format!("normative_hash = \"{orig_hash}\"")));

    let val_after = run_doctree(&["--root", root_s, "--json", "validate", "--strict"], None);
    assert!(
        val_after.status.success(),
        "stdout: {}",
        stdout_str(&val_after)
    );
    assert_eq!(
        parse_json_stdout(&val_after)["unratified_items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn render_and_render_check_drift_detection_and_include_drafts() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);
    let root_s = root.to_str().unwrap();

    create_sample_item(
        &root,
        "requirement",
        "Visible Requirement",
        "Always shown in output.",
        "active",
        Some("sec-overview"),
        None,
    );
    create_sample_item(
        &root,
        "note",
        "Hidden Draft Note",
        "Only visible with include-drafts.",
        "draft",
        Some("sec-overview"),
        None,
    );

    // Before first render, render --check reports missing files and does not create them.
    let missing_check = run_doctree(&["--root", root_s, "--json", "render", "--check"], None);
    assert!(!missing_check.status.success());
    assert_eq!(parse_json_stdout(&missing_check)["ok"], false);
    assert!(!root.join("generated/vision.md").exists());

    assert!(
        run_doctree(&["--root", root_s, "render"], None)
            .status
            .success()
    );
    let md = fs::read_to_string(root.join("generated/vision.md")).unwrap();
    let html = fs::read_to_string(root.join("generated/vision.html")).unwrap();
    assert!(md.contains("Visible Requirement") && !md.contains("Hidden Draft Note"));
    assert!(html.contains("Visible Requirement") && !html.contains("Hidden Draft Note"));
    assert!(
        run_doctree(&["--root", root_s, "render", "--check"], None)
            .status
            .success()
    );

    // --include-drafts changes output and fails --check against non-draft artifact.
    assert!(
        !run_doctree(
            &[
                "--root",
                root_s,
                "render",
                "--check",
                "--include-drafts",
                "--targets",
                "markdown",
            ],
            None,
        )
        .status
        .success()
    );

    // Corrupt generated/vision.md -> render --check detects drift without overwriting.
    let md_path = root.join("generated/vision.md");
    fs::write(&md_path, "tampered\n").unwrap();
    let drift_check = run_doctree(&["--root", root_s, "--json", "render", "--check"], None);
    assert!(!drift_check.status.success());
    assert_eq!(parse_json_stdout(&drift_check)["ok"], false);
    assert_eq!(fs::read_to_string(&md_path).unwrap(), "tampered\n");

    let cfg_path = root.join("doctree.toml");
    let rerender = run_doctree(
        &[
            "--config",
            cfg_path.to_str().unwrap(),
            "render",
            "--targets",
            "markdown",
        ],
        Some(tmp.path()),
    );
    assert!(
        rerender.status.success(),
        "stderr: {}",
        stderr_str(&rerender)
    );
    assert!(
        run_doctree(&["--root", root_s, "render", "--check"], None)
            .status
            .success()
    );
}
