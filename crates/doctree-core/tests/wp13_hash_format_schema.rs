//! Unit & integration tests for WP-1.3: canonical normative SHA-256 hashing,
//! canonical TOML formatting, core JSON Schema export, and extension schema validation.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;

use doctree_core::{
    CONFIG_SCHEMA_FILE, CORE_ITEM_SCHEMA_FILE, ExtensionSchemaRegistry, Item, ItemKind, ItemStatus,
    Link, Meta, NORMATIVE_HASH_DOMAIN, OUTLINE_SCHEMA_FILE, Outline, Provenance, ReviewInfo,
    WorkspaceConfig, compute_normative_hash, export_core_schemas, extract_schema_directive,
    format_item_toml, format_outline_toml, normalize_normative_string, normative_preimage,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const CONFIG_TOML: &str = r#"#:schema .doctree/schemas/config.v1.schema.json

[project]
name = "project-vision-specs"
schema_version = "1.0"

[documents.vision]
path = "docs/vision"
prefix = "PV"

[extensions.hardware]
schema = ".doctree/schemas/ext/hardware.schema.json"

[extensions.verification]
schema = ".doctree/schemas/ext/verification.schema.json"
normative_fields = ["protocol", "pass_signal", "limits.max_memory_mb"]
"#;

const INVARIANT_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-7K2M9P4X"
doc = "vision"
kind = "invariant"
status = "active"
title = "Bounded Resource Homeostasis"
statement = """
The core must operate indefinitely within a fixed memory and compute envelope.
It dynamically allocates capacity while consolidating redundant structure."""
rationale = "Unbounded growth on finite hardware guarantees failure."
tags = ["pruning", "homeostasis", "memory", "homeostasis"]

[review]
normative_hash = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
reviewed_hash = "sha256:1111111111111111111111111111111111111111111111111111111111111111"
ratified_by = "@lead-architect"
ratified_at = "2026-12-29"

[authorship]
origin_author = "@lead-architect"
contributors = ["@systems-eng"]
source_system = "human"

[[provenance]]
source_type = "legacy_markdown"
ref = "Project Vision Document.md"
excerpt_locator = "§3 / Bullet 3"
captured_at = "2026-12-29"

[[links]]
relation = "verified_by"
target = "PV-9R4T6W1N"
target_hash = "sha256:7d3e1120ab44c9e87f6d5c4b3a2e1f0d9c8b7a6f5e4d3c2b1a0f9e8d7c6b5a44"
reviewed_by = "@qa-lead"
reviewed_at = "2026-12-29"
note = "Verified under hard OS memory ceiling."

[[links]]
relation = "justified_by"
target = "PV-5M8P2R6C"

[ext.hardware]
envelope = "fixed-memory-and-compute"
target_class = "commodity-cpu-gpu"
allow_unbounded_growth = false
"#;

const DOD_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-9R4T6W1N"
doc = "vision"
kind = "verification"
status = "active"
title = "Homeostatic Indefinite Stability"
statement = """
Under prolonged operation within a fixed memory and compute budget,
the core dynamically allocates capacity and prunes unused structure."""
tags = ["dod", "black-box", "endurance"]

[authorship]
origin_author = "@qa-lead"
source_system = "human"

[[links]]
relation = "verifies"
target = "PV-7K2M9P4X"

[ext.verification]
scenario_name = "The Resource-Capped Endurance Burn"
protocol = """
Pin the core inside a hard OS memory/VRAM ceiling.
Run a continuous non-repeating stream over an extended duration."""
pass_signal = "Zero OOM crashes or divergence."
failure_mode_caught = "Unbounded capacity leaks."
telemetry = ["wall_clock_latency", "memory_footprint"]

[ext.verification.limits]
max_memory_mb = 4096
"#;

const OUTLINE_TOML: &str = r#"#:schema ../../.doctree/schemas/outline.v1.schema.json
schema_version = "1.0"
doc = "vision"
title = "Project Vision Document"

[[nodes]]
id = "sec-problem"
kind = "section"
title = "The Problem"
number = true
render = { style = "bullet_list" }
items = ["PV-3F9A2K7M"]

[[nodes]]
id = "sec-dod"
kind = "section"
title = "Definition of Done"
number = true
items = ["PV-9R4T6W1N"]

[[nodes.children]]
id = "sec-dod-matrix"
kind = "subsection"
title = "Black-Box Verification Scenarios"
render = { style = "table", columns = ["title", "ext.verification.protocol", "ext.verification.pass_signal"] }
items = ["PV-9R4T6W1N"]
"#;

const HARDWARE_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "required": ["envelope", "target_class", "allow_unbounded_growth"],
  "properties": {
    "envelope": { "type": "string" },
    "target_class": { "type": "string" },
    "allow_unbounded_growth": { "type": "boolean" }
  }
}"#;

const VERIFICATION_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "required": ["scenario_name", "protocol", "pass_signal"],
  "properties": {
    "scenario_name": { "type": "string" },
    "protocol": { "type": "string" },
    "pass_signal": { "type": "string" },
    "failure_mode_caught": { "type": "string" },
    "telemetry": {
      "type": "array",
      "items": { "type": "string" }
    },
    "limits": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "max_memory_mb": { "type": "integer", "minimum": 1 }
      }
    }
  }
}"#;

fn load_config() -> WorkspaceConfig {
    WorkspaceConfig::from_toml_str(CONFIG_TOML, "doctree.toml").expect("valid config")
}

fn load_item(src: &str) -> Item {
    toml::from_str(src).expect("valid item")
}

fn is_valid_sha256_digest(hash: &str) -> bool {
    hash.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

#[test]
fn normative_hash_matches_domain_separated_canonical_json_spec() {
    let config = load_config();
    let item = load_item(DOD_TOML);

    let hash = compute_normative_hash(&item, &config);
    assert!(is_valid_sha256_digest(&hash), "unexpected hash: {hash}");

    let preimage = normative_preimage(&item, &config);
    let expected_keys: Vec<&str> = preimage.keys().map(String::as_str).collect();
    assert_eq!(
        expected_keys,
        vec![
            "ext.verification.limits.max_memory_mb",
            "ext.verification.pass_signal",
            "ext.verification.protocol",
            "kind",
            "statement",
            "title",
        ]
    );

    let mut hasher = Sha256::new();
    hasher.update(format!("{NORMATIVE_HASH_DOMAIN}\n").as_bytes());
    hasher.update(serde_json::to_vec(&preimage).unwrap());
    let expected_hex = hasher.finalize().iter().fold(String::new(), |mut acc, b| {
        let _ = write!(acc, "{b:02x}");
        acc
    });
    assert_eq!(hash, format!("sha256:{expected_hex}"));
}

#[test]
fn cosmetic_and_non_normative_edits_preserve_hash() {
    let config = load_config();
    let base = load_item(INVARIANT_TOML);
    let base_hash = compute_normative_hash(&base, &config);

    // Whitespace, CRLF/CR, trailing spaces/tabs, leading/trailing blank lines
    let mut ws = base.clone();
    ws.title = "Bounded Resource Homeostasis   \t".to_owned();
    ws.statement = "\r\n\r\nThe core must operate indefinitely within a fixed memory and compute envelope.  \r\nIt dynamically allocates capacity while consolidating redundant structure.\t\r\n\r\n".to_owned();
    assert_eq!(compute_normative_hash(&ws, &config), base_hash);

    // TOML comments and reordered keys produce identical parsed & hashed result
    let commented = r#"# Leading comment
schema_version = "1.0"
id = "PV-7K2M9P4X"
doc = "vision"
kind = "invariant"
status = "active"
title = "Bounded Resource Homeostasis" # inline comment
statement = "The core must operate indefinitely within a fixed memory and compute envelope.\r\nIt dynamically allocates capacity while consolidating redundant structure.\n"
tags = ["zeta", "alpha"]

[authorship]
origin_author = "@different-author"
source_system = "mcp"
"#;
    let commented_item = load_item(commented);
    assert_eq!(compute_normative_hash(&commented_item, &config), base_hash);

    // Mutating rationale, notes, tags, links, meta, authorship, provenance, review, status
    let mut non_norm = base.clone();
    non_norm.status = ItemStatus::Deprecated;
    non_norm.rationale = Some("Completely rewritten rationale".to_owned());
    non_norm.notes = Some("Informative notes added later".to_owned());
    non_norm.tags = vec!["reordered".to_owned(), "tags".to_owned()];
    non_norm.links.push(Link {
        relation: "depends_on".to_owned(),
        target: "PV-11111111".to_owned(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });
    non_norm.meta = Some(Meta {
        labels: BTreeMap::from([("team".to_owned(), "core".to_owned())]),
    });
    non_norm.authorship.origin_author = "@other".to_owned();
    non_norm.provenance.push(Provenance {
        source_type: "adr".to_owned(),
        source_ref: "ADR-0042".to_owned(),
        source_hash: None,
        excerpt_locator: None,
        captured_at: None,
    });
    non_norm.review = Some(ReviewInfo {
        normative_hash: Some("sha256:deadbeef".to_owned()),
        reviewed_hash: Some("sha256:cafebabe".to_owned()),
        ratified_by: Some("@someone-else".to_owned()),
        ratified_at: Some("2027-01-01".to_owned()),
    });
    // Non-normative extension domain (hardware has normative_fields = [])
    non_norm.ext.insert(
        "hardware".to_owned(),
        json!({
            "envelope": "changed-envelope",
            "target_class": "fpga",
            "allow_unbounded_growth": true
        }),
    );
    assert_eq!(compute_normative_hash(&non_norm, &config), base_hash);

    // Whitespace-only normative_notes are ignored consistently with absence
    let mut blank_notes = base;
    blank_notes.normative_notes = Some("   \r\n\t\n  ".to_owned());
    assert_eq!(compute_normative_hash(&blank_notes, &config), base_hash);
}

#[test]
fn normative_field_changes_alter_hash() {
    let config = load_config();
    let base = load_item(DOD_TOML);
    let base_hash = compute_normative_hash(&base, &config);

    let mut diff_kind = base.clone();
    diff_kind.kind = ItemKind::Requirement;
    assert_ne!(compute_normative_hash(&diff_kind, &config), base_hash);

    let mut diff_title = base.clone();
    diff_title.title = "Different Title".to_owned();
    assert_ne!(compute_normative_hash(&diff_title, &config), base_hash);

    let mut diff_stmt = base.clone();
    diff_stmt.statement.push_str(" Extra clause.");
    assert_ne!(compute_normative_hash(&diff_stmt, &config), base_hash);

    let mut diff_notes = base.clone();
    diff_notes.normative_notes = Some("Must hold across cold restarts.".to_owned());
    assert_ne!(compute_normative_hash(&diff_notes, &config), base_hash);

    let mut diff_ext_proto = base.clone();
    diff_ext_proto.ext.get_mut("verification").unwrap()["protocol"] =
        json!("Run under a strict CPU quota instead.");
    assert_ne!(compute_normative_hash(&diff_ext_proto, &config), base_hash);

    let mut diff_ext_nested = base.clone();
    diff_ext_nested.ext.get_mut("verification").unwrap()["limits"]["max_memory_mb"] = json!(8192);
    assert_ne!(compute_normative_hash(&diff_ext_nested, &config), base_hash);

    // Non-normative field inside the same extension domain does NOT change hash
    let mut diff_ext_non_norm = base;
    diff_ext_non_norm.ext.get_mut("verification").unwrap()["telemetry"] = json!(["disk_iops"]);
    assert_eq!(
        compute_normative_hash(&diff_ext_non_norm, &config),
        base_hash
    );
}

#[test]
fn unicode_nfkc_equivalence_yields_identical_hash() {
    let config = load_config();
    let mut nfc = load_item(INVARIANT_TOML);
    nfc.title = "Café \u{00E9} фі ABC 123".to_owned();
    nfc.statement = "Ensure ﬁxed budget for \u{00E9}valuation.".to_owned();

    let mut nfd_fullwidth = nfc.clone();
    nfd_fullwidth.title =
        "Cafe\u{0301} e\u{0301} фі \u{FF21}\u{FF22}\u{FF23} \u{FF11}\u{FF12}\u{FF13}\u{00A0}"
            .to_owned();
    nfd_fullwidth.statement = "Ensure fixed budget for e\u{0301}valuation.".to_owned();

    assert_eq!(
        normalize_normative_string(&nfc.title),
        normalize_normative_string(&nfd_fullwidth.title)
    );
    assert_eq!(
        compute_normative_hash(&nfc, &config),
        compute_normative_hash(&nfd_fullwidth, &config)
    );
}

#[test]
fn formatter_round_trip_and_idempotency_for_item_and_outline() {
    for raw in [INVARIANT_TOML, DOD_TOML] {
        let directive = extract_schema_directive(raw);
        let parsed1 = load_item(raw);
        let fmt1 = format_item_toml(&parsed1, directive);

        assert!(
            fmt1.starts_with("#:schema "),
            "expected leading schema directive:\n{fmt1}"
        );
        assert!(!fmt1.contains('\r'), "must be LF-only:\n{fmt1}");
        assert!(
            fmt1.ends_with('\n') && !fmt1.ends_with("\n\n"),
            "must end with a single newline:\n{fmt1}"
        );

        let parsed2 = load_item(&fmt1);
        let fmt2 = format_item_toml(&parsed2, extract_schema_directive(&fmt1));
        assert_eq!(fmt1, fmt2, "item formatting must be strictly idempotent");

        // Tags sorted & deduplicated
        if parsed1.id == "PV-7K2M9P4X" {
            assert_eq!(parsed2.tags, vec!["homeostasis", "memory", "pruning"]);
            // Links sorted by (relation, target)
            let link_keys: Vec<(&str, &str)> = parsed2
                .links
                .iter()
                .map(|l| (l.relation.as_str(), l.target.as_str()))
                .collect();
            assert_eq!(
                link_keys,
                vec![
                    ("justified_by", "PV-5M8P2R6C"),
                    ("verified_by", "PV-9R4T6W1N"),
                ]
            );
            // Canonical section ordering
            let pos_review = fmt1.find("[review]").unwrap();
            let pos_authorship = fmt1.find("[authorship]").unwrap();
            let pos_prov = fmt1.find("[[provenance]]").unwrap();
            let pos_links = fmt1.find("[[links]]").unwrap();
            let pos_ext = fmt1.find("[ext.hardware]").unwrap();
            assert!(pos_review < pos_authorship);
            assert!(pos_authorship < pos_prov);
            assert!(pos_prov < pos_links);
            assert!(pos_links < pos_ext);
        }
    }

    // Outline round-trip & idempotency
    let outline_dir = extract_schema_directive(OUTLINE_TOML);
    let outline1: Outline = toml::from_str(OUTLINE_TOML).expect("valid outline");
    let ofmt1 = format_outline_toml(&outline1, outline_dir);
    assert!(ofmt1.starts_with("#:schema ../../.doctree/schemas/outline.v1.schema.json\n"));
    assert!(!ofmt1.contains('\r'));
    assert!(ofmt1.ends_with('\n') && !ofmt1.ends_with("\n\n"));

    let outline2: Outline = toml::from_str(&ofmt1).expect("re-parse formatted outline");
    let ofmt2 = format_outline_toml(&outline2, extract_schema_directive(&ofmt1));
    assert_eq!(outline1, outline2);
    assert_eq!(
        ofmt1, ofmt2,
        "outline formatting must be strictly idempotent"
    );
}

#[test]
fn formatter_handles_edge_case_strings_meta_labels_and_nested_ext() {
    let mut item = load_item(INVARIANT_TOML);
    item.statement = "Line 1 with \"\"\"triple\"\"\" quotes\r\nLine 2 ends with backslash \\\r\nLine 3 ends with quote\"".to_owned();
    item.normative_notes = Some("Note A\nNote B\n".to_owned());
    item.meta = Some(Meta {
        labels: BTreeMap::from([
            ("z-owner".to_owned(), "systems".to_owned()),
            ("a-domain".to_owned(), "runtime".to_owned()),
            ("key with space".to_owned(), "quoted".to_owned()),
        ]),
    });
    item.ext.insert(
        "nested".to_owned(),
        json!({
            "z_key": 2,
            "a_key": 1,
            "empty_obj": {},
            "items": [
                { "name": "alpha", "value": 10 },
                { "name": "beta", "value": 20 }
            ]
        }),
    );

    let fmt1 = format_item_toml(&item, Some(".doctree/schemas/core-item.v1.schema.json"));
    assert!(fmt1.starts_with("#:schema .doctree/schemas/core-item.v1.schema.json\n"));
    assert!(!fmt1.contains('\r'));

    let reparsed = load_item(&fmt1);
    assert_eq!(
        reparsed.statement,
        "Line 1 with \"\"\"triple\"\"\" quotes\nLine 2 ends with backslash \\\nLine 3 ends with quote\""
    );
    assert_eq!(
        reparsed.normative_notes.as_deref(),
        Some("Note A\nNote B\n")
    );
    assert_eq!(reparsed.ext.get("nested"), item.ext.get("nested"));

    let fmt2 = format_item_toml(&reparsed, extract_schema_directive(&fmt1));
    assert_eq!(fmt1, fmt2);

    // [meta.labels] keys are sorted deterministically
    let pos_a = fmt1.find("a-domain = \"runtime\"").unwrap();
    let pos_k = fmt1.find("\"key with space\" = \"quoted\"").unwrap();
    let pos_z = fmt1.find("z-owner = \"systems\"").unwrap();
    assert!(pos_a < pos_k && pos_k < pos_z);
}

#[test]
fn export_core_schemas_writes_valid_json_schemas_that_accept_real_models() {
    let tmp = tempdir().expect("tempdir");
    let written = export_core_schemas(tmp.path()).expect("export schemas");
    assert_eq!(written.len(), 3);

    for filename in [
        CORE_ITEM_SCHEMA_FILE,
        OUTLINE_SCHEMA_FILE,
        CONFIG_SCHEMA_FILE,
    ] {
        let path = tmp.path().join(filename);
        assert!(path.is_file(), "missing exported schema {filename}");
        let raw = fs::read_to_string(&path).expect("read schema");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
        assert!(
            jsonschema::validator_for(&parsed).is_ok(),
            "schema {filename} must compile cleanly"
        );
    }

    let item_schema: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(tmp.path().join(CORE_ITEM_SCHEMA_FILE)).unwrap())
            .unwrap();
    let outline_schema: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(tmp.path().join(OUTLINE_SCHEMA_FILE)).unwrap())
            .unwrap();
    let config_schema: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(tmp.path().join(CONFIG_SCHEMA_FILE)).unwrap())
            .unwrap();

    let item_val = serde_json::to_value(load_item(DOD_TOML)).unwrap();
    assert!(
        jsonschema::validator_for(&item_schema)
            .unwrap()
            .is_valid(&item_val)
    );

    let outline: Outline = toml::from_str(OUTLINE_TOML).unwrap();
    let outline_val = serde_json::to_value(outline).unwrap();
    assert!(
        jsonschema::validator_for(&outline_schema)
            .unwrap()
            .is_valid(&outline_val)
    );

    let config_val = serde_json::to_value(load_config()).unwrap();
    assert!(
        jsonschema::validator_for(&config_schema)
            .unwrap()
            .is_valid(&config_val)
    );
}

#[test]
fn extension_schema_registry_validates_registered_and_rejects_unregistered_or_invalid() {
    let tmp = tempdir().expect("tempdir");
    let ext_dir = tmp.path().join(".doctree/schemas/ext");
    fs::create_dir_all(&ext_dir).unwrap();
    fs::write(ext_dir.join("hardware.schema.json"), HARDWARE_SCHEMA).unwrap();
    fs::write(
        ext_dir.join("verification.schema.json"),
        VERIFICATION_SCHEMA,
    )
    .unwrap();

    let config = load_config();
    let registry = ExtensionSchemaRegistry::load(tmp.path(), &config).expect("load registry");
    assert!(registry.is_registered("hardware"));
    assert!(registry.is_registered("verification"));
    assert!(!registry.is_registered("unknown"));

    // Valid hardware & verification payloads pass
    let inv = load_item(INVARIANT_TOML);
    let dod = load_item(DOD_TOML);
    assert!(registry.validate_item_extensions(&inv).is_ok());
    assert!(registry.validate_item_extensions(&dod).is_ok());

    // Unregistered domain rejected with ext.<domain> path
    let mut unregistered = inv.clone();
    unregistered
        .ext
        .insert("robotics".to_owned(), json!({ "dof": 6 }));
    let errs = registry
        .validate_item_extensions(&unregistered)
        .expect_err("must reject unregistered domain");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].domain, "robotics");
    assert_eq!(errs[0].path, "ext.robotics");
    assert!(errs[0].message.contains("unregistered extension namespace"));

    // Invalid field type produces clear dotted path diagnostic
    let mut bad_type = inv;
    bad_type.ext.get_mut("hardware").unwrap()["allow_unbounded_growth"] = json!("nope");
    let errs = registry
        .validate_item_extensions(&bad_type)
        .expect_err("must reject wrong type");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].domain, "hardware");
    assert_eq!(errs[0].path, "ext.hardware.allow_unbounded_growth");

    // Nested invalid value produces clear dotted path diagnostic
    let mut bad_nested = dod;
    bad_nested.ext.get_mut("verification").unwrap()["limits"]["max_memory_mb"] = json!(0);
    let errs = registry
        .validate_item_extensions(&bad_nested)
        .expect_err("must reject value below minimum");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].domain, "verification");
    assert_eq!(errs[0].path, "ext.verification.limits.max_memory_mb");
}
