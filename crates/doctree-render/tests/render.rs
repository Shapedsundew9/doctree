use std::fs;
use std::path::Path;

use doctree_core::{RenderTarget, load_workspace};
use doctree_render::{
    RenderError, RenderOptions, render_document, render_html, render_markdown,
    render_section_preview, resolve_dotted_path,
};
use tempfile::TempDir;

const DOCTREE_TOML: &str = r#"[project]
name = "Vision Test"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.vision]
path = "docs/vision"
prefix = "PV"

[extensions.verification]
schema = ".doctree/schemas/ext/verification.schema.json"
normative_fields = ["protocol", "pass_signal"]

[links.relations.verified_by]
inverse = "verifies"
allowed_from = ["invariant", "requirement"]
allowed_to = ["verification"]

[links.relations.justified_by]
acyclic = true
"#;

const VERIFICATION_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["protocol", "pass_signal"],
  "additionalProperties": false,
  "properties": {
    "protocol": { "type": "string" },
    "pass_signal": { "type": "string" },
    "latency_ms": { "type": "integer" }
  }
}
"#;

const OUTLINE_TOML: &str = r#"schema_version = "1.0"
doc = "vision"
title = "Product Vision Specification"

[[nodes]]
id = "sec-problem"
kind = "section"
title = "The Problem"
number = true
render = { style = "bullet_list" }
items = ["PV-3F9A2K7M", "PV-1B5C8D2Q", "PV-2D4F6H8J", "PV-4G6J8M1P"]

[[nodes]]
id = "sec-invariants"
kind = "section"
title = "Invariants"
number = true
render = { style = "bullet_list" }
items = ["PV-7K2M9P4X", "PV-6N8P1R3T"]

[[nodes.children]]
id = "sec-dod-matrix"
kind = "subsection"
title = "Verification Matrix"
number = true
render = { style = "table", columns = ["display_num", "id", "title", "ext.verification.protocol", "ext.verification.pass_signal"] }
items = ["PV-9R4T6W1N", "PV-8S2T4V6W"]
"#;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

const FIXTURE_ITEMS: &[(&str, &str)] = &[
    (
        "docs/vision/items/3F/PV-3F9A2K7M.toml",
        r#"schema_version = "1.0"
id = "PV-3F9A2K7M"
doc = "vision"
kind = "problem"
status = "active"
title = "Context loss across tools"
statement = "Teams lose traceability when requirements live only in prose with <manual> links & copy/paste."
rationale = "Atomic IDs survive renumbering."
tags = ["traceability", "core"]

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/vision/items/1B/PV-1B5C8D2Q.toml",
        r#"schema_version = "1.0"
id = "PV-1B5C8D2Q"
doc = "vision"
kind = "requirement"
status = "retired"
title = "Legacy XML export"
statement = "Export specifications as XML v1."

[authorship]
origin_author = "alice"

[lifecycle]
retired_reason = "Replaced by deterministic Markdown and offline HTML."
"#,
    ),
    (
        "docs/vision/items/0A/PV-0A2B3C4D.toml",
        r#"schema_version = "1.0"
id = "PV-0A2B3C4D"
doc = "vision"
kind = "goal"
status = "merged"
title = "Single source of truth"
statement = "Merged into core traceability problem."

[authorship]
origin_author = "bob"

[lifecycle]
superseded_by = ["PV-3F9A2K7M"]
"#,
    ),
    (
        "docs/vision/items/5M/PV-5M8P2R6C.toml",
        r#"schema_version = "1.0"
id = "PV-5M8P2R6C"
doc = "vision"
kind = "requirement"
status = "split"
title = "Broad performance envelope"
statement = "Split into latency and throughput requirements."

[authorship]
origin_author = "alice"

[lifecycle]
split_into = ["PV-7K2M9P4X", "PV-9R4T6W1N"]
"#,
    ),
    (
        "docs/vision/items/2D/PV-2D4F6H8J.toml",
        r#"schema_version = "1.0"
id = "PV-2D4F6H8J"
doc = "vision"
kind = "note"
status = "draft"
title = "Secret draft idea"
statement = "Draft content should stay hidden by default."

[authorship]
origin_author = "carol"
"#,
    ),
    (
        "docs/vision/items/4G/PV-4G6J8M1P.toml",
        r#"schema_version = "1.0"
id = "PV-4G6J8M1P"
doc = "vision"
kind = "goal"
status = "proposed"
title = "Zero-drift CI checks"
statement = "CI verifies formatting, validation, and rendering deterministically."

[authorship]
origin_author = "bob"
"#,
    ),
    (
        "docs/vision/items/7K/PV-7K2M9P4X.toml",
        r#"schema_version = "1.0"
id = "PV-7K2M9P4X"
doc = "vision"
kind = "invariant"
status = "active"
title = "Deterministic compilation"
statement = "Rendering twice produces byte-identical output."

[authorship]
origin_author = "alice"

[[links]]
relation = "verified_by"
target = "PV-9R4T6W1N"
"#,
    ),
    (
        "docs/vision/items/6N/PV-6N8P1R3T.toml",
        r#"schema_version = "1.0"
id = "PV-6N8P1R3T"
doc = "vision"
kind = "requirement"
status = "deprecated"
title = "Old hashing formula"
statement = "Use MD5 for content checks."

[authorship]
origin_author = "alice"

[lifecycle]
superseded_by = ["PV-7K2M9P4X"]
retired_reason = "MD5 is not collision-resistant."
"#,
    ),
    (
        "docs/vision/items/9R/PV-9R4T6W1N.toml",
        r#"schema_version = "1.0"
id = "PV-9R4T6W1N"
doc = "vision"
kind = "verification"
status = "active"
title = "Double-render equality test"
statement = "Render from two paths and compare SHA-256."

[authorship]
origin_author = "alice"

[ext.verification]
protocol = "pytest-double-render"
pass_signal = "stdout sha256 identical"
latency_ms = 12
"#,
    ),
    (
        "docs/vision/items/8S/PV-8S2T4V6W.toml",
        r#"schema_version = "1.0"
id = "PV-8S2T4V6W"
doc = "vision"
kind = "verification"
status = "proposed"
title = "Table cell | pipe safety"
statement = "Ensure pipes do not break Markdown tables."

[authorship]
origin_author = "bob"

[ext.verification]
protocol = "md-table-check"
pass_signal = "columns aligned"
"#,
    ),
];

fn create_fixture_workspace() -> TempDir {
    let dir = TempDir::new().expect("create tempdir");
    let root = dir.path();

    write_file(&root.join("doctree.toml"), DOCTREE_TOML);
    write_file(
        &root.join(".doctree/schemas/ext/verification.schema.json"),
        VERIFICATION_SCHEMA,
    );
    write_file(&root.join("docs/vision/outline.toml"), OUTLINE_TOML);

    for (rel_path, content) in FIXTURE_ITEMS {
        write_file(&root.join(rel_path), content);
    }

    dir
}

#[test]
fn double_render_is_byte_identical_across_different_paths() {
    let dir_a = create_fixture_workspace();
    let dir_b = create_fixture_workspace();
    assert_ne!(dir_a.path(), dir_b.path());

    let ws_a = load_workspace(dir_a.path()).expect("load ws A");
    let ws_b = load_workspace(dir_b.path()).expect("load ws B");
    let opts = RenderOptions::default();

    let md_a = render_markdown(&ws_a, "vision", &opts).expect("render md A");
    let md_b = render_markdown(&ws_b, "vision", &opts).expect("render md B");
    assert_eq!(md_a, md_b, "Markdown renders must be byte-for-byte equal");

    let html_a = render_html(&ws_a, "vision", &opts).expect("render html A");
    let html_b = render_html(&ws_b, "vision", &opts).expect("render html B");
    assert_eq!(html_a, html_b, "HTML renders must be byte-for-byte equal");

    // Verify neither output leaks the temp directory path
    let path_a = dir_a.path().to_string_lossy();
    let path_b = dir_b.path().to_string_lossy();
    assert!(!md_a.contains(path_a.as_ref()));
    assert!(!md_b.contains(path_b.as_ref()));
    assert!(!html_a.contains(path_a.as_ref()));
    assert!(!html_b.contains(path_b.as_ref()));

    // Verify render_document dispatches identically
    assert_eq!(
        render_document(&ws_a, "vision", RenderTarget::Markdown, &opts).expect("dispatch md"),
        md_a
    );
    assert_eq!(
        render_document(&ws_a, "vision", RenderTarget::Html, &opts).expect("dispatch html"),
        html_a
    );
}

#[test]
fn html_is_self_contained_offline_with_valid_anchors_and_escaping() {
    let dir = create_fixture_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");
    let html = render_html(&ws, "vision", &RenderOptions::default()).expect("render html");

    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<style>"));
    assert!(html.contains("prefers-color-scheme: dark"));
    assert!(
        !html.contains("http://"),
        "HTML must not reference external http:// URLs"
    );
    assert!(
        !html.contains("https://"),
        "HTML must not reference external https:// URLs"
    );

    // Anchors exist for visible items and tombstones
    for expected_id in [
        "sec-problem",
        "sec-invariants",
        "sec-dod-matrix",
        "PV-3F9A2K7M",
        "PV-4G6J8M1P",
        "PV-7K2M9P4X",
        "PV-6N8P1R3T",
        "PV-9R4T6W1N",
        "PV-8S2T4V6W",
        "tombstone-appendix",
        "PV-0A2B3C4D",
        "PV-1B5C8D2Q",
        "PV-5M8P2R6C",
    ] {
        let needle = format!(r#"id="{expected_id}""#);
        assert!(
            html.contains(&needle),
            "expected HTML anchor {needle} to be present"
        );
    }

    // HTML escapes angle brackets, ampersands, and slashes from item text
    // (minijinja escapes `/` as `&#x2f;`).
    assert!(html.contains("&lt;manual&gt; links &amp; copy&#x2f;paste."));
    assert!(!html.contains("<manual>"));
}

#[test]
fn table_rendering_extracts_extension_columns_and_escapes_pipes() {
    let dir = create_fixture_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");
    let md = render_markdown(&ws, "vision", &RenderOptions::default()).expect("render md");
    let html = render_html(&ws, "vision", &RenderOptions::default()).expect("render html");

    // Markdown table headers & extracted extension values
    assert!(md.contains("| Number | ID | Title | Protocol | Pass Signal |"));
    assert!(md.contains("pytest-double-render"));
    assert!(md.contains("stdout sha256 identical"));
    assert!(md.contains(r"Table cell \| pipe safety"));
    assert!(md.contains("md-table-check"));
    assert!(md.contains("[Proposed]"));

    // HTML table headers & extracted extension values
    assert!(html.contains("<th>Protocol</th>"));
    assert!(html.contains("<th>Pass Signal</th>"));
    assert!(html.contains("pytest-double-render"));
    assert!(html.contains("stdout sha256 identical"));

    // Verify dotted-path resolver handles nested/array/scalar/missing paths
    let ver = ws.item("PV-9R4T6W1N").expect("verification item");
    assert_eq!(
        resolve_dotted_path(
            &ver.item,
            Some("§2.2.1"),
            &ver.normative_hash,
            "ext.verification.protocol"
        ),
        Some("pytest-double-render".to_owned())
    );
    assert_eq!(
        resolve_dotted_path(
            &ver.item,
            Some("§2.2.1"),
            &ver.normative_hash,
            "ext.verification.latency_ms"
        ),
        Some("12".to_owned())
    );
    assert_eq!(
        resolve_dotted_path(
            &ver.item,
            Some("§2.2.1"),
            &ver.normative_hash,
            "ext.verification.missing"
        ),
        None
    );
}

#[test]
fn tombstone_appendix_collects_and_sorts_tombstones_outside_body() {
    let dir = create_fixture_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");
    let md = render_markdown(&ws, "vision", &RenderOptions::default()).expect("render md");

    let (body, appendix) = md
        .split_once("## Tombstone Appendix")
        .expect("must have Tombstone Appendix");

    for tombstone_id in ["PV-0A2B3C4D", "PV-1B5C8D2Q", "PV-5M8P2R6C"] {
        assert!(
            !body.contains(tombstone_id),
            "tombstone {tombstone_id} must be omitted from main body"
        );
        assert!(
            appendix.contains(tombstone_id),
            "tombstone {tombstone_id} must appear in Tombstone Appendix"
        );
    }

    // Strict sorted order by permanent ID
    let merged_pos = appendix.find("PV-0A2B3C4D").expect("merged pos");
    let retired_pos = appendix.find("PV-1B5C8D2Q").expect("retired pos");
    let split_pos = appendix.find("PV-5M8P2R6C").expect("split pos");
    assert!(merged_pos < retired_pos && retired_pos < split_pos);

    assert!(appendix.contains("[Merged]"));
    assert!(appendix.contains("[Retired]"));
    assert!(appendix.contains("[Split]"));
    assert!(appendix.contains("Replaced by deterministic Markdown and offline HTML."));
    assert!(appendix.contains("PV-7K2M9P4X"));
    assert!(appendix.contains("PV-9R4T6W1N"));
}

#[test]
fn lifecycle_visibility_for_draft_proposed_and_deprecated() {
    let dir = create_fixture_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");

    let md_default = render_markdown(&ws, "vision", &RenderOptions::default()).expect("default md");
    assert!(!md_default.contains("PV-2D4F6H8J"));
    assert!(!md_default.contains("Secret draft idea"));
    assert!(md_default.contains("[Proposed]"));
    assert!(md_default.contains("Zero-drift CI checks"));
    assert!(md_default.contains("[Deprecated]"));
    assert!(md_default.contains("Deprecation notice"));
    assert!(md_default.contains("Superseded by:"));
    assert!(md_default.contains("[`PV-7K2M9P4X`](#PV-7K2M9P4X)"));

    let md_drafts = render_markdown(
        &ws,
        "vision",
        &RenderOptions {
            include_drafts: true,
        },
    )
    .expect("drafts md");
    assert!(md_drafts.contains("PV-2D4F6H8J"));
    assert!(md_drafts.contains("Secret draft idea"));
    assert!(md_drafts.contains("[Draft]"));
}

#[test]
fn section_preview_renders_single_section_cleanly() {
    let dir = create_fixture_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");

    let preview =
        render_section_preview(&ws, "vision", "sec-dod-matrix", &RenderOptions::default())
            .expect("render section preview");

    assert!(!preview.contains("# Product Vision Specification"));
    assert!(preview.contains("### §2.3 Verification Matrix"));
    assert!(preview.contains("pytest-double-render"));
    assert!(!preview.contains("The Problem"));
    assert!(!preview.contains("Tombstone Appendix"));

    let err = render_section_preview(&ws, "vision", "no-such-node", &RenderOptions::default())
        .expect_err("missing node should fail");
    assert!(matches!(err, RenderError::NodeNotFound { .. }));
}

#[test]
fn custom_template_override_takes_precedence_and_supports_doc_override() {
    let dir = create_fixture_workspace();
    let custom_md = "CUSTOM-WS {{ title }} ({{ sections | length }} sections)\n";
    write_file(
        &dir.path().join(".doctree/templates/markdown.jinja"),
        custom_md,
    );

    let ws = load_workspace(dir.path()).expect("load workspace with override");
    let md = render_markdown(&ws, "vision", &RenderOptions::default()).expect("render custom md");
    assert_eq!(md, "CUSTOM-WS Product Vision Specification (2 sections)\n");

    // Per-document doc.toml template override takes precedence over .doctree/templates/
    let doc_override = r#"[render.templates]
markdown = "docs/vision/custom-doc.jinja"
"#;
    write_file(&dir.path().join("docs/vision/doc.toml"), doc_override);
    write_file(
        &dir.path().join("docs/vision/custom-doc.jinja"),
        "CUSTOM-DOC {{ doc }}: {{ title }}\n",
    );

    let ws_doc = load_workspace(dir.path()).expect("load workspace with doc override");
    let md_doc =
        render_markdown(&ws_doc, "vision", &RenderOptions::default()).expect("render doc md");
    assert_eq!(md_doc, "CUSTOM-DOC vision: Product Vision Specification\n");
}
