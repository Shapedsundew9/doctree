use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

fn spec_html_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../docs/git_backed_requirements_structured_document_architecture_specification.html",
    )
}

fn init_temp_workspace(tmp: &TempDir) -> PathBuf {
    let root = tmp.path().join("ws");
    let out = run_doctree(
        &[
            "init",
            root.to_str().unwrap(),
            "--doc-slug",
            "initial",
            "--prefix",
            "IN",
        ],
        None,
    );
    assert!(
        out.status.success(),
        "init failed:\nstdout: {}\nstderr: {}",
        stdout_str(&out),
        stderr_str(&out)
    );
    root
}

#[test]
fn ingest_extract_spec_html_toc_json_works_without_workspace() {
    let tmp = TempDir::new().expect("tempdir");
    let spec = spec_html_path();
    assert!(spec.is_file(), "missing spec HTML at {}", spec.display());

    // Run from an empty directory with no doctree.toml ancestor check required.
    let out = run_doctree(
        &[
            "ingest",
            "extract",
            spec.to_str().unwrap(),
            "--toc",
            "--json",
        ],
        Some(tmp.path()),
    );
    assert!(
        out.status.success(),
        "ingest extract failed:\nstdout: {}\nstderr: {}",
        stdout_str(&out),
        stderr_str(&out)
    );

    let json = parse_json_stdout(&out);
    assert_eq!(json["format"], "html");
    let hash = json["source_hash"].as_str().expect("source_hash");
    assert!(hash.starts_with("sha256:"), "unexpected hash: {hash}");
    assert_eq!(hash.len(), 7 + 64);

    let stats = &json["stats"];
    let reduction = stats["reduction_pct"].as_f64().expect("reduction_pct");
    assert!(
        reduction >= 50.0,
        "expected >= 50% reduction, got {reduction}"
    );
    assert!(stats["table_count"].as_u64().unwrap() >= 8);
    assert!(stats["code_block_count"].as_u64().unwrap() >= 12);
    assert_eq!(stats["diagram_count"].as_u64().unwrap(), 3);

    let sections = json["sections"].as_array().expect("sections array");
    for num in 1..=10 {
        let prefix = format!("sec-{num:02}-");
        assert!(
            sections.iter().any(|s| {
                s["section_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&prefix))
            }),
            "missing numbered section starting with {prefix}"
        );
    }

    // Plain-text --toc also succeeds and reports reduction.
    let toc_text = run_doctree(
        &["ingest", "extract", spec.to_str().unwrap(), "--toc"],
        Some(tmp.path()),
    );
    assert!(
        toc_text.status.success(),
        "stderr: {}",
        stderr_str(&toc_text)
    );
    assert!(stdout_str(&toc_text).contains("reduction"));
    assert!(stdout_str(&toc_text).contains("Sections:"));
}

#[test]
fn ingest_extract_section_out_and_error_modes() {
    let tmp = TempDir::new().expect("tempdir");
    let spec = spec_html_path();

    let toc_out = run_doctree(
        &[
            "ingest",
            "extract",
            spec.to_str().unwrap(),
            "--toc",
            "--json",
        ],
        Some(tmp.path()),
    );
    assert!(toc_out.status.success(), "stderr: {}", stderr_str(&toc_out));
    let json = parse_json_stdout(&toc_out);
    let sections = json["sections"].as_array().expect("sections array");

    let first_numbered_id = sections
        .iter()
        .find_map(|s| {
            let id = s["section_id"].as_str()?;
            id.starts_with("sec-01-").then_some(id)
        })
        .expect("sec-01 id");
    let out_file = tmp.path().join("sec1.md");
    let sec_out = run_doctree(
        &[
            "ingest",
            "extract",
            spec.to_str().unwrap(),
            "--section",
            first_numbered_id,
            "--out",
            out_file.to_str().unwrap(),
        ],
        Some(tmp.path()),
    );
    assert!(sec_out.status.success(), "stderr: {}", stderr_str(&sec_out));
    assert_eq!(stdout_str(&sec_out), "");
    let sec_md = fs::read_to_string(&out_file).expect("read extracted section");
    assert_ne!(sec_md.trim(), "");

    let conflict = run_doctree(
        &[
            "ingest",
            "extract",
            spec.to_str().unwrap(),
            "--toc",
            "--section",
            first_numbered_id,
        ],
        Some(tmp.path()),
    );
    assert!(!conflict.status.success());

    let missing = run_doctree(
        &[
            "ingest",
            "extract",
            spec.to_str().unwrap(),
            "--section",
            "sec-99-nope",
        ],
        Some(tmp.path()),
    );
    assert!(!missing.status.success());
}

#[test]
fn ingest_extract_markdown_preserves_mermaid_and_supports_format_override() {
    let tmp = TempDir::new().expect("tempdir");
    let md_path = tmp.path().join("sample.txt");
    fs::write(
        &md_path,
        "---\ntitle: Sample Spec\n---\n\n# Overview\n\n```mermaid\nflowchart LR\n  A --> B\n```\n",
    )
    .expect("write markdown");

    let out = run_doctree(
        &[
            "ingest",
            "extract",
            md_path.to_str().unwrap(),
            "--format",
            "markdown",
            "--json",
        ],
        Some(tmp.path()),
    );
    assert!(out.status.success(), "stderr: {}", stderr_str(&out));
    let json = parse_json_stdout(&out);
    assert_eq!(json["format"], "markdown");
    assert_eq!(json["title"], "Sample Spec");
    assert_eq!(json["stats"]["diagram_count"], 1);
    let blocks = json["sections"][0]["blocks"].as_array().expect("blocks");
    let diag = blocks
        .iter()
        .find(|b| b["type"] == "diagram")
        .expect("diagram block");
    assert_eq!(diag["format"], "mermaid");
    assert!(
        diag["source"]
            .as_str()
            .is_some_and(|s| s.contains("flowchart LR"))
    );

    let bad_fmt = run_doctree(
        &[
            "ingest",
            "extract",
            md_path.to_str().unwrap(),
            "--format",
            "pdf",
        ],
        Some(tmp.path()),
    );
    assert!(!bad_fmt.status.success());
}

#[test]
fn doc_new_scaffolds_profiled_document_and_validates_strictly() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);
    let config_before = fs::read_to_string(root.join("doctree.toml")).expect("read doctree.toml");

    let out = run_doctree(
        &[
            "--root",
            root.to_str().unwrap(),
            "--json",
            "doc",
            "new",
            "vision",
            "--prefix",
            "VIS",
            "--profile",
            "vision",
            "--title",
            "Product Vision",
        ],
        None,
    );
    assert!(
        out.status.success(),
        "doc new failed:\nstdout: {}\nstderr: {}",
        stdout_str(&out),
        stderr_str(&out)
    );
    let json = parse_json_stdout(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["slug"], "vision");
    assert_eq!(json["prefix"], "VIS");
    assert_eq!(json["profile"], "vision");
    assert_eq!(json["path"], "docs/vision");

    let doc_toml = fs::read_to_string(root.join("docs/vision/doc.toml")).expect("doc.toml");
    assert_eq!(doc_toml, "prefix = \"VIS\"\nprofile = \"vision\"\n");

    let outline_toml =
        fs::read_to_string(root.join("docs/vision/outline.toml")).expect("outline.toml");
    assert!(outline_toml.starts_with("#:schema ../../.doctree/schemas/outline.v1.schema.json\n"));
    assert!(outline_toml.contains("doc = \"vision\""));
    assert!(outline_toml.contains("title = \"Product Vision\""));
    assert!(outline_toml.contains("nodes = []\n"));
    assert!(root.join("docs/vision/items").is_dir());

    let config_after = fs::read_to_string(root.join("doctree.toml")).expect("read updated config");
    assert!(config_after.contains("[documents.vision]"));
    assert!(config_after.contains("profile = \"vision\""));
    assert!(config_after.contains("[links.relations.refines]"));
    // Existing sections remain untouched verbatim.
    assert!(config_after.starts_with(config_before.trim_end()));
    assert_eq!(
        config_after
            .matches("[links.relations.justified_by]")
            .count(),
        1
    );

    // Custom --path works with accurate relative #:schema directive.
    let arch = run_doctree(
        &[
            "--root",
            root.to_str().unwrap(),
            "doc",
            "new",
            "architecture",
            "--prefix",
            "ARCH",
            "--profile",
            "architecture",
            "--path",
            "spec/architecture",
        ],
        None,
    );
    assert!(arch.status.success(), "stderr: {}", stderr_str(&arch));
    let arch_outline =
        fs::read_to_string(root.join("spec/architecture/outline.toml")).expect("arch outline");
    assert!(arch_outline.starts_with("#:schema ../../.doctree/schemas/outline.v1.schema.json\n"));

    // Workspace remains strictly valid.
    let val = run_doctree(
        &[
            "--root",
            root.to_str().unwrap(),
            "validate",
            "--strict",
            "--check-coverage",
        ],
        None,
    );
    assert!(
        val.status.success(),
        "validate failed:\nstdout: {}\nstderr: {}",
        stdout_str(&val),
        stderr_str(&val)
    );
}

#[test]
fn doc_new_rejects_duplicates_invalid_prefix_and_unsafe_paths() {
    let tmp = TempDir::new().expect("tempdir");
    let root = init_temp_workspace(&tmp);

    let cases: &[&[&str]] = &[
        // Duplicate slug
        &["doc", "new", "initial", "--prefix", "NEW"],
        // Duplicate prefix
        &["doc", "new", "other", "--prefix", "IN"],
        // Invalid prefix
        &["doc", "new", "other", "--prefix", "bad"],
        &["doc", "new", "other", "--prefix", "A"],
        // Invalid profile
        &[
            "doc",
            "new",
            "other",
            "--prefix",
            "OT",
            "--profile",
            "unknown",
        ],
        // Unsafe paths
        &[
            "doc",
            "new",
            "other",
            "--prefix",
            "OT",
            "--path",
            "../escape",
        ],
        &[
            "doc", "new", "other", "--prefix", "OT", "--path", "/abs/dir",
        ],
        &[
            "doc",
            "new",
            "other",
            "--prefix",
            "OT",
            "--path",
            "C:\\win\\doc",
        ],
        &[
            "doc",
            "new",
            "other",
            "--prefix",
            "OT",
            "--path",
            ".doctree/bad",
        ],
    ];

    for case in cases {
        let mut args = vec!["--root", root.to_str().unwrap()];
        args.extend_from_slice(case);
        let out = run_doctree(&args, None);
        assert!(
            !out.status.success(),
            "expected failure for args {case:?}, got success:\nstdout: {}",
            stdout_str(&out)
        );
    }
}
