use std::fs;
use std::path::Path;
use std::str::FromStr;

use doctree_core::{
    DocConfig, DocumentProfile, ItemKind, ValidateOptions, WorkspaceConfig, config_schema_json,
    load_workspace, validate_workspace,
};
use tempfile::TempDir;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

#[test]
fn document_profile_round_trips_str_and_defaults() {
    for (name, expected) in [
        ("vision", DocumentProfile::Vision),
        ("requirements", DocumentProfile::Requirements),
        ("architecture", DocumentProfile::Architecture),
        ("custom", DocumentProfile::Custom),
    ] {
        assert_eq!(expected.as_str(), name);
        assert_eq!(expected.to_string(), name);
        assert_eq!(
            DocumentProfile::from_str(name).expect("parse profile"),
            expected
        );
    }

    assert!(DocumentProfile::from_str("unknown").is_err());
    assert!(DocumentProfile::from_str("Vision").is_err());

    let vision = DocumentProfile::Vision.defaults();
    assert_eq!(
        vision.allowed_kinds,
        Some(vec![
            ItemKind::Problem,
            ItemKind::Goal,
            ItemKind::Principle,
            ItemKind::Constraint,
            ItemKind::Rationale,
            ItemKind::Decision,
            ItemKind::Note,
        ])
    );
    assert_eq!(vision.require_verification_for, Some(vec![]));
    assert!(vision.suggested_relations.contains_key("refines"));
    assert!(vision.suggested_relations.contains_key("derives_from"));
    assert!(vision.suggested_relations.contains_key("justified_by"));
    assert!(!vision.suggested_relations.contains_key("verified_by"));

    let reqs = DocumentProfile::Requirements.defaults();
    assert_eq!(
        reqs.allowed_kinds,
        Some(vec![
            ItemKind::Requirement,
            ItemKind::Invariant,
            ItemKind::Constraint,
            ItemKind::Verification,
            ItemKind::Rationale,
            ItemKind::Note,
        ])
    );
    assert_eq!(
        reqs.require_verification_for,
        Some(vec![ItemKind::Invariant, ItemKind::Requirement])
    );
    assert!(reqs.suggested_relations.contains_key("verified_by"));
    assert!(reqs.suggested_relations.contains_key("verifies"));
    assert!(reqs.suggested_relations.contains_key("refines"));
    assert!(reqs.suggested_relations.contains_key("derives_from"));
    assert!(reqs.suggested_relations.contains_key("justified_by"));

    let arch = DocumentProfile::Architecture.defaults();
    assert_eq!(arch.allowed_kinds.as_ref().map(Vec::len), Some(10));
    assert_eq!(
        arch.require_verification_for,
        Some(vec![ItemKind::Invariant])
    );
    assert!(arch.suggested_relations.contains_key("verified_by"));
    assert!(arch.suggested_relations.contains_key("justified_by"));

    let custom = DocumentProfile::Custom.defaults();
    assert_eq!(custom.allowed_kinds, None);
    assert_eq!(custom.require_verification_for, None);
    assert!(custom.suggested_relations.is_empty());
}

const MULTI_PROFILE_FILES: &[(&str, &str)] = &[
    (
        "doctree.toml",
        r#"[project]
name = "multi-profile"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.vision]
path = "docs/vision"
prefix = "PV"
profile = "vision"

[documents.reqs]
path = "docs/reqs"
prefix = "RQ"
profile = "requirements"

[documents.arch]
path = "docs/arch"
prefix = "AR"
profile = "architecture"

[documents.custom]
path = "docs/custom"
prefix = "CU"
profile = "custom"

[links.relations.verified_by]
inverse = "verifies"
allowed_from = ["invariant", "requirement"]
allowed_to = ["verification"]

[links.relations.verifies]
inverse = "verified_by"
allowed_from = ["verification"]
allowed_to = ["invariant", "requirement"]

[validation]
require_verification_for = ["invariant"]
"#,
    ),
    (
        "docs/vision/outline.toml",
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-vision"
kind = "section"
title = "Direction"
items = ["PV-2A3B4C5D", "PV-3B4C5D6E"]
"#,
    ),
    (
        "docs/vision/items/2A/PV-2A3B4C5D.toml",
        r#"schema_version = "1.0"
id = "PV-2A3B4C5D"
doc = "vision"
kind = "goal"
status = "active"
title = "Fast offline tooling"
statement = "Run reliably without network access."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/vision/items/3B/PV-3B4C5D6E.toml",
        r#"schema_version = "1.0"
id = "PV-3B4C5D6E"
doc = "vision"
kind = "principle"
status = "active"
title = "Deterministic outputs"
statement = "Same input produces byte-identical output."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/reqs/outline.toml",
        r#"schema_version = "1.0"
doc = "reqs"
title = "Requirements"

[[nodes]]
id = "sec-reqs"
kind = "section"
title = "Functional"
items = ["RQ-2A3B4C5D", "RQ-3B4C5D6E", "RQ-4C5D6E7F", "RQ-5D6E7F8G"]
"#,
    ),
    (
        "docs/reqs/items/2A/RQ-2A3B4C5D.toml",
        r#"schema_version = "1.0"
id = "RQ-2A3B4C5D"
doc = "reqs"
kind = "requirement"
status = "active"
title = "Unverified requirement"
statement = "When invoked, the system shall log diagnostics."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/reqs/items/3B/RQ-3B4C5D6E.toml",
        r#"schema_version = "1.0"
id = "RQ-3B4C5D6E"
doc = "reqs"
kind = "invariant"
status = "active"
title = "Unverified invariant"
statement = "Output paths remain inside workspace root."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/reqs/items/4C/RQ-4C5D6E7F.toml",
        r#"schema_version = "1.0"
id = "RQ-4C5D6E7F"
doc = "reqs"
kind = "requirement"
status = "active"
title = "Verified requirement"
statement = "The CLI shall exit 0 on valid workspaces."

[authorship]
origin_author = "alice"

[[links]]
relation = "verified_by"
target = "RQ-5D6E7F8G"
"#,
    ),
    (
        "docs/reqs/items/5D/RQ-5D6E7F8G.toml",
        r#"schema_version = "1.0"
id = "RQ-5D6E7F8G"
doc = "reqs"
kind = "verification"
status = "active"
title = "Exit code check"
statement = "Run CLI on valid fixture and assert exit code 0."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/arch/outline.toml",
        r#"schema_version = "1.0"
doc = "arch"
title = "Architecture"

[[nodes]]
id = "sec-arch"
kind = "section"
title = "Design"
items = ["AR-2A3B4C5D", "AR-3B4C5D6E"]
"#,
    ),
    (
        "docs/arch/items/2A/AR-2A3B4C5D.toml",
        r#"schema_version = "1.0"
id = "AR-2A3B4C5D"
doc = "arch"
kind = "requirement"
status = "active"
title = "Arch requirement"
statement = "Modules communicate via explicit traits."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/arch/items/3B/AR-3B4C5D6E.toml",
        r#"schema_version = "1.0"
id = "AR-3B4C5D6E"
doc = "arch"
kind = "decision"
status = "active"
title = "Use SQLite read model"
statement = "SQLite stays disposable and rebuildable."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/custom/outline.toml",
        r#"schema_version = "1.0"
doc = "custom"
title = "Custom"

[[nodes]]
id = "sec-custom"
kind = "section"
title = "Notes"
items = ["CU-2A3B4C5D", "CU-3B4C5D6E"]
"#,
    ),
    (
        "docs/custom/items/2A/CU-2A3B4C5D.toml",
        r#"schema_version = "1.0"
id = "CU-2A3B4C5D"
doc = "custom"
kind = "invariant"
status = "active"
title = "Custom unverified invariant"
statement = "Must still follow workspace default verification rule."

[authorship]
origin_author = "alice"
"#,
    ),
    (
        "docs/custom/items/3B/CU-3B4C5D6E.toml",
        r#"schema_version = "1.0"
id = "CU-3B4C5D6E"
doc = "custom"
kind = "verification"
status = "active"
title = "Custom verification"
statement = "Allowed because custom has no kind restrictions."

[authorship]
origin_author = "alice"
"#,
    ),
];

#[test]
fn multi_profile_workspace_enforces_per_document_rules() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();

    for (rel, content) in MULTI_PROFILE_FILES {
        write_file(&root.join(rel), content);
    }

    let ws = load_workspace(root).expect("load workspace");
    let report = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: false,
            check_coverage: true,
        },
    );

    let missing_ids: Vec<&str> = report
        .errors()
        .filter(|d| d.code == "MISSING_VERIFICATION")
        .filter_map(|d| d.item_id.as_deref())
        .collect();
    assert_eq!(
        missing_ids,
        vec!["CU-2A3B4C5D", "RQ-2A3B4C5D", "RQ-3B4C5D6E"]
    );
    assert!(
        report.errors().all(|d| d.code == "MISSING_VERIFICATION"),
        "unexpected errors: {:?}",
        report.errors().collect::<Vec<_>>()
    );
}

#[test]
fn vision_profile_rejects_verification_unless_doc_toml_overrides() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();

    write_file(
        &root.join("doctree.toml"),
        r#"[project]
name = "vision-kind-check"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.vision]
path = "docs/vision"
prefix = "PV"
profile = "vision"
"#,
    );
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-v"
kind = "section"
title = "Vision"
items = ["PV-2A3B4C5D"]
"#,
    );
    write_file(
        &root.join("docs/vision/items/2A/PV-2A3B4C5D.toml"),
        r#"schema_version = "1.0"
id = "PV-2A3B4C5D"
doc = "vision"
kind = "verification"
status = "active"
title = "Should be disallowed"
statement = "Verification is outside default vision allowed_kinds."

[authorship]
origin_author = "alice"
"#,
    );

    let ws = load_workspace(root).expect("load workspace");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    assert!(
        report
            .errors()
            .any(|d| d.code == "DISALLOWED_KIND" && d.item_id.as_deref() == Some("PV-2A3B4C5D")),
        "expected DISALLOWED_KIND, got {:?}",
        report.diagnostics
    );

    // Override allowed_kinds and require_verification_for via doc.toml.
    write_file(
        &root.join("docs/vision/doc.toml"),
        r#"allowed_kinds = ["goal", "verification"]
require_verification_for = ["verification"]
"#,
    );
    let ws_overridden = load_workspace(root).expect("reload workspace with doc.toml");
    let doc = ws_overridden.document("vision").expect("vision doc");
    assert_eq!(doc.config.profile, Some(DocumentProfile::Vision));
    assert_eq!(
        doc.config.allowed_kinds,
        Some(vec![ItemKind::Goal, ItemKind::Verification])
    );
    assert_eq!(
        doc.config.require_verification_for,
        vec![ItemKind::Verification]
    );

    let report_overridden = validate_workspace(
        &ws_overridden,
        &ValidateOptions {
            strict: false,
            check_coverage: true,
        },
    );
    assert!(
        !report_overridden
            .errors()
            .any(|d| d.code == "DISALLOWED_KIND"),
        "doc.toml allowed_kinds override should permit verification"
    );
    assert!(
        report_overridden.errors().any(
            |d| d.code == "MISSING_VERIFICATION" && d.item_id.as_deref() == Some("PV-2A3B4C5D")
        ),
        "doc.toml require_verification_for override should apply"
    );
}

#[test]
fn doc_toml_profile_overrides_doctree_entry_and_legacy_config_omits_profile() {
    let legacy = WorkspaceConfig::from_toml_str(
        r#"[project]
name = "legacy"
schema_version = "1.0"

[documents.vision]
path = "docs/vision"
prefix = "PV"

[validation]
require_verification_for = ["invariant"]
"#,
        "doctree.toml",
    )
    .expect("parse legacy config");

    let serialized = toml::to_string(&legacy).expect("serialize legacy config");
    assert!(!serialized.contains("profile"));

    let effective_legacy = legacy
        .effective_doc_config("vision", None)
        .expect("effective legacy");
    assert_eq!(effective_legacy.profile, None);
    assert_eq!(effective_legacy.allowed_kinds, None);
    assert_eq!(
        effective_legacy.require_verification_for,
        vec![ItemKind::Invariant]
    );

    let doc_override = DocConfig::from_toml_str("profile = \"requirements\"\n", "doc.toml")
        .expect("parse doc override");
    let effective_overridden = legacy
        .effective_doc_config("vision", Some(&doc_override))
        .expect("effective overridden");
    assert_eq!(
        effective_overridden.profile,
        Some(DocumentProfile::Requirements)
    );
    assert_eq!(
        effective_overridden.require_verification_for,
        vec![ItemKind::Invariant, ItemKind::Requirement]
    );
}

#[test]
fn exported_config_schema_validates_profile_field() {
    let schema_str = config_schema_json().expect("generate config schema");
    let schema_val: serde_json::Value = serde_json::from_str(&schema_str).expect("parse schema");
    let validator = jsonschema::validator_for(&schema_val).expect("compile schema");

    let valid_doc = serde_json::json!({
        "project": { "name": "test", "schema_version": "1.0" },
        "documents": {
            "vision": { "path": "docs/vision", "prefix": "PV", "profile": "vision" },
            "reqs": { "path": "docs/reqs", "prefix": "RQ", "profile": "requirements" },
            "arch": { "path": "docs/arch", "prefix": "AR", "profile": "architecture" },
            "custom": { "path": "docs/custom", "prefix": "CU", "profile": "custom" },
            "legacy": { "path": "docs/legacy", "prefix": "LG" }
        }
    });
    assert!(
        validator.is_valid(&valid_doc),
        "valid profiles should pass schema: {:?}",
        validator.iter_errors(&valid_doc).collect::<Vec<_>>()
    );

    let invalid_doc = serde_json::json!({
        "project": { "name": "test", "schema_version": "1.0" },
        "documents": {
            "vision": { "path": "docs/vision", "prefix": "PV", "profile": "bogus" }
        }
    });
    assert!(!validator.is_valid(&invalid_doc));
}
