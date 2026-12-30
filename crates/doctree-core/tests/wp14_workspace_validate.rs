use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use doctree_core::{
    Authorship, DoctreeError, ExtensionSchemaRegistry, Item, ItemKind, ItemStatus, Lifecycle, Link,
    LoadedDocument, LoadedWorkspace, Outline, OutlineNode, OutlineNodeKind, ReviewInfo, Severity,
    ValidateOptions, WorkspaceConfig, compute_normative_hash, compute_numbered_outline,
    format_item_toml, load_item_from_str, load_outline_from_str, load_workspace,
    load_workspace_with_config, validate_workspace,
};
use serde_json::json;
use tempfile::TempDir;

const HARDWARE_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["voltage_v"],
  "properties": {
    "voltage_v": { "type": "number" },
    "notes": { "type": "string" }
  },
  "additionalProperties": false
}"#;

const VERIFICATION_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["protocol", "pass_signal"],
  "properties": {
    "protocol": { "type": "string" },
    "pass_signal": { "type": "string" }
  },
  "additionalProperties": false
}"#;

fn base_config_toml() -> &'static str {
    r#"[project]
name = "test-workspace"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.vision]
path = "docs/vision"
prefix = "PV"

[links.relations.verified_by]
inverse = "verifies"
allowed_from = ["invariant", "requirement"]
allowed_to = ["verification"]

[links.relations.verifies]
inverse = "verified_by"
allowed_from = ["verification"]
allowed_to = ["invariant", "requirement"]

[links.relations.justified_by]
acyclic = true
propagate_suspect = true

[links.relations.references]
propagate_suspect = false

[extensions.hardware]
schema = ".doctree/schemas/ext/hardware.schema.json"
normative_fields = ["voltage_v"]

[extensions.verification]
schema = ".doctree/schemas/ext/verification.schema.json"
normative_fields = ["protocol", "pass_signal"]

[validation]
reject_orphans = true
reject_cycles = true
require_verification_for = ["invariant"]
forbid_links_to_tombstones = true
"#
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write file");
}

fn make_item(id: &str, doc: &str, kind: ItemKind, status: ItemStatus, title: &str) -> Item {
    Item {
        schema_version: "1.0".to_owned(),
        id: id.to_owned(),
        doc: doc.to_owned(),
        kind,
        status,
        title: title.to_owned(),
        statement: format!("Normative statement for {id}."),
        normative_notes: None,
        rationale: None,
        notes: None,
        tags: Vec::new(),
        review: None,
        authorship: Authorship {
            origin_author: "alice".to_owned(),
            contributors: Vec::new(),
            source_system: None,
        },
        provenance: Vec::new(),
        links: Vec::new(),
        lifecycle: None,
        meta: None,
        ext: BTreeMap::new(),
    }
}

fn stamp_ratified(item: &mut Item, cfg: &WorkspaceConfig) -> String {
    let hash = compute_normative_hash(item, cfg);
    item.review = Some(ReviewInfo {
        normative_hash: Some(hash.clone()),
        reviewed_hash: Some(hash.clone()),
        ratified_by: Some("reviewer".to_owned()),
        ratified_at: Some("2026-01-01".to_owned()),
    });
    hash
}

fn setup_minimal_workspace(config_toml: &str) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write_file(&root.join("doctree.toml"), config_toml);
    write_file(
        &root.join(".doctree/schemas/ext/hardware.schema.json"),
        HARDWARE_SCHEMA,
    );
    write_file(
        &root.join(".doctree/schemas/ext/verification.schema.json"),
        VERIFICATION_SCHEMA,
    );
    tmp
}

fn write_item_sharded(root: &Path, doc_path: &str, shard_depth: usize, item: &Item) {
    let rel = doctree_core::item_relative_path(doc_path, &item.id, shard_depth)
        .expect("compute item path");
    write_file(&root.join(rel), &format_item_toml(item, None));
}

#[test]
fn valid_workspace_passes_strict_and_coverage() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    let cfg = WorkspaceConfig::load(root.join("doctree.toml")).expect("load config");

    let mut inv = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Invariant,
        ItemStatus::Active,
        "Power budget",
    );
    inv.ext
        .insert("hardware".to_owned(), json!({"voltage_v": 5.0}));

    let mut ver = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Verification,
        ItemStatus::Active,
        "Bench test",
    );
    ver.ext.insert(
        "verification".to_owned(),
        json!({"protocol": "measure rail", "pass_signal": "5.0V +/- 2%"}),
    );
    let ver_hash = stamp_ratified(&mut ver, &cfg);

    inv.links.push(Link {
        relation: "verified_by".to_owned(),
        target: ver.id.clone(),
        target_hash: Some(ver_hash),
        reviewed_by: Some("reviewer".to_owned()),
        reviewed_at: Some("2026-01-01".to_owned()),
        note: None,
    });
    stamp_ratified(&mut inv, &cfg);

    let mut tomb = make_item(
        "PV-1B5C8D2Q",
        "vision",
        ItemKind::Requirement,
        ItemStatus::Retired,
        "Old requirement",
    );
    tomb.lifecycle = Some(Lifecycle {
        retired_reason: Some("Superseded by unified architecture.".to_owned()),
        ..Default::default()
    });

    write_item_sharded(root, "docs/vision", 2, &inv);
    write_item_sharded(root, "docs/vision", 2, &ver);
    write_item_sharded(root, "docs/vision", 2, &tomb);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-invariants"
kind = "section"
title = "Invariants"
items = ["PV-3F9A2K7M"]

[[nodes]]
id = "sec-verification"
kind = "section"
title = "Verification"
items = ["PV-7K2M9P4X"]
"#,
    );

    let ws = load_workspace(root).expect("load workspace");
    let report = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: true,
            check_coverage: true,
        },
    );

    assert!(
        report.diagnostics.is_empty(),
        "expected clean report, got: {:?}",
        report.diagnostics
    );
    assert!(report.is_valid());
    assert_eq!(report.suspect_links, Vec::new());
    assert_eq!(report.unratified_items, Vec::new());
}

#[test]
fn load_workspace_with_explicit_config_path() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    fs::rename(root.join("doctree.toml"), root.join("custom.toml")).expect("rename config");
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"
"#,
    );

    let ws = load_workspace_with_config(root, "custom.toml").expect("load with relative config");
    assert_eq!(ws.config_path, root.join("custom.toml"));
    let ws_abs = load_workspace_with_config(root, root.join("custom.toml"))
        .expect("load with absolute config");
    assert_eq!(ws_abs.config_path, root.join("custom.toml"));
}

#[test]
fn outline_numbering_sections_subsections_items_and_tombstones() {
    let mut items = BTreeMap::new();
    for id in ["PV-3F9A2K7M", "PV-7K2M9P4X", "PV-5M8P2R6C", "PV-9R4T6W1N"] {
        items.insert(
            id.to_owned(),
            make_item(id, "vision", ItemKind::Goal, ItemStatus::Active, id),
        );
    }
    items.insert(
        "PV-1B5C8D2Q".to_owned(),
        make_item(
            "PV-1B5C8D2Q",
            "vision",
            ItemKind::Goal,
            ItemStatus::Retired,
            "tomb",
        ),
    );

    let outline = Outline {
        schema_version: "1.0".to_owned(),
        doc: "vision".to_owned(),
        title: "Vision".to_owned(),
        nodes: vec![
            OutlineNode {
                id: "sec-intro".to_owned(),
                kind: OutlineNodeKind::Section,
                title: "Introduction".to_owned(),
                number: Some(false),
                render: None,
                items: vec!["PV-3F9A2K7M".to_owned()],
                children: Vec::new(),
            },
            OutlineNode {
                id: "sec-goals".to_owned(),
                kind: OutlineNodeKind::Section,
                title: "Goals".to_owned(),
                number: Some(true),
                render: None,
                items: vec!["PV-7K2M9P4X".to_owned(), "PV-1B5C8D2Q".to_owned()],
                children: vec![OutlineNode {
                    id: "sec-sub".to_owned(),
                    kind: OutlineNodeKind::Subsection,
                    title: "Subgoals".to_owned(),
                    number: None, // defaults to true
                    render: None,
                    items: vec!["PV-5M8P2R6C".to_owned(), "PV-MISSING0".to_owned()],
                    children: Vec::new(),
                }],
            },
            OutlineNode {
                id: "sec-final".to_owned(),
                kind: OutlineNodeKind::Section,
                title: "Final".to_owned(),
                number: None,
                render: None,
                items: vec!["PV-9R4T6W1N".to_owned(), "PV-7K2M9P4X".to_owned()],
                children: Vec::new(),
            },
        ],
    };

    let numbered = compute_numbered_outline(&outline, &items);

    // Unnumbered section does not advance counter and suppresses item numbering.
    assert_eq!(numbered.nodes[0].display_num, None);
    assert!(!numbered.nodes[0].numbered);
    assert_eq!(numbered.nodes[0].depth, 0);
    assert_eq!(numbered.nodes[0].items[0].display_num, None);
    assert_eq!(numbered.nodes[0].items[0].depth, 1);

    // Section 1 gets §1; active item §1.1; tombstone skipped (None); subsection §1.2.
    let s1 = &numbered.nodes[1];
    assert_eq!(s1.display_num.as_deref(), Some("§1"));
    assert_eq!(s1.items[0].display_num.as_deref(), Some("§1.1"));
    assert_eq!(s1.items[1].display_num, None); // tombstone
    let sub = &s1.children[0];
    assert_eq!(sub.display_num.as_deref(), Some("§1.2"));
    assert_eq!(sub.depth, 1);
    assert_eq!(sub.items[0].display_num.as_deref(), Some("§1.2.1"));
    assert_eq!(sub.items[0].depth, 2);
    assert_eq!(sub.items[1].display_num, None); // missing reference

    // Section 2 gets §2; multi-placement records both positions in order.
    let s2 = &numbered.nodes[2];
    assert_eq!(s2.display_num.as_deref(), Some("§2"));
    assert_eq!(s2.items[0].display_num.as_deref(), Some("§2.1"));
    assert_eq!(s2.items[1].display_num.as_deref(), Some("§2.2"));

    let multi = numbered.placements_for("PV-7K2M9P4X");
    assert_eq!(multi.len(), 2);
    assert_eq!(multi[0].display_num.as_deref(), Some("§1.1"));
    assert_eq!(multi[1].display_num.as_deref(), Some("§2.2"));
    assert!(multi[0].sort_order < multi[1].sort_order);

    // All sort_order values strictly increase in pre-order.
    let mut orders = Vec::new();
    for node in numbered.flattened_nodes() {
        orders.push(node.sort_order);
        for p in &node.items {
            orders.push(p.sort_order);
        }
    }
    let mut sorted = orders.clone();
    sorted.sort_unstable();
    assert_eq!(orders, sorted);
    sorted.dedup();
    assert_eq!(orders.len(), sorted.len());
}

#[test]
fn strict_toml_unknown_keys_rejected_on_load() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"
"#,
    );
    write_file(
        &root.join("docs/vision/items/3F/PV-3F9A2K7M.toml"),
        r#"schema_version = "1.0"
id = "PV-3F9A2K7M"
doc = "vision"
kind = "goal"
status = "draft"
title = "Typo"
statemnt = "Bad key"

[authorship]
origin_author = "alice"
"#,
    );

    let err = load_workspace(root).expect_err("unknown field must fail");
    assert!(matches!(err, DoctreeError::TomlParse { .. }));
}

#[test]
fn extension_schema_validation_reports_invalid_and_unregistered() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let mut item = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Bad ext",
    );
    item.ext
        .insert("hardware".to_owned(), json!({"voltage_v": "not-a-number"}));
    item.ext.insert("unknown".to_owned(), json!({"foo": "bar"}));
    write_item_sharded(root, "docs/vision", 2, &item);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "Section 1"
items = ["PV-3F9A2K7M"]
"#,
    );

    let ws = load_workspace(root).expect("load workspace");
    let report = validate_workspace(&ws, &ValidateOptions::default());

    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"EXT_SCHEMA"), "codes: {codes:?}");
    assert!(codes.contains(&"EXT_UNREGISTERED"), "codes: {codes:?}");
}

#[test]
fn duplicate_id_across_documents_and_tombstones_detected() {
    let cfg = r#"[project]
name = "dup-test"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.arch]
path = "docs/arch"
prefix = "AR"

[documents.vision]
path = "docs/vision"
prefix = "PV"
"#;
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write_file(&root.join("doctree.toml"), cfg);

    let a = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Original",
    );
    let mut b = make_item(
        "PV-3F9A2K7M",
        "arch",
        ItemKind::Goal,
        ItemStatus::Retired,
        "Duplicate tombstone",
    );
    b.lifecycle = Some(Lifecycle {
        retired_reason: Some("Duplicate".to_owned()),
        ..Default::default()
    });

    write_item_sharded(root, "docs/vision", 2, &a);
    write_item_sharded(root, "docs/arch", 2, &b);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M"]
"#,
    );
    write_file(
        &root.join("docs/arch/outline.toml"),
        r#"schema_version = "1.0"
doc = "arch"
title = "Arch"
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());

    let dup_diags: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "DUPLICATE_ID")
        .collect();
    assert_eq!(dup_diags.len(), 2, "diags: {:?}", report.diagnostics);
}

#[test]
fn path_and_id_consistency_checks() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    // Wrong filename stem
    let bad_name = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Bad name",
    );
    write_file(
        &root.join("docs/vision/items/3F/PV-WRONGNAM.toml"),
        &format_item_toml(&bad_name, None),
    );

    // Wrong doc slug
    let bad_doc = make_item(
        "PV-7K2M9P4X",
        "other",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Bad doc",
    );
    write_item_sharded(root, "docs/vision", 2, &bad_doc);

    // Wrong prefix
    let bad_prefix = make_item(
        "XX-5M8P2R6C",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Bad prefix",
    );
    write_item_sharded(root, "docs/vision", 2, &bad_prefix);

    // Wrong shard bucket (flat instead of 9R/)
    let bad_shard = make_item(
        "PV-9R4T6W1N",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Bad shard",
    );
    write_item_sharded(root, "docs/vision", 0, &bad_shard);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "wrong-slug"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "All"
items = ["PV-3F9A2K7M", "PV-7K2M9P4X", "XX-5M8P2R6C", "PV-9R4T6W1N"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();

    assert!(codes.contains(&"ID_FILENAME_MISMATCH"), "{codes:?}");
    assert!(codes.contains(&"DOC_SLUG_MISMATCH"), "{codes:?}");
    assert!(codes.contains(&"PREFIX_MISMATCH"), "{codes:?}");
    assert!(codes.contains(&"SHARD_MISMATCH"), "{codes:?}");
    assert!(codes.contains(&"OUTLINE_DOC_MISMATCH"), "{codes:?}");
}

#[test]
fn outline_tree_integrity_duplicate_node_missing_item_and_orphan() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let placed = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Placed",
    );
    let orphan = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Orphan",
    );
    let mut tomb = make_item(
        "PV-1B5C8D2Q",
        "vision",
        ItemKind::Goal,
        ItemStatus::Retired,
        "Tombstone",
    );
    tomb.lifecycle = Some(Lifecycle {
        retired_reason: Some("Done".to_owned()),
        ..Default::default()
    });

    write_item_sharded(root, "docs/vision", 2, &placed);
    write_item_sharded(root, "docs/vision", 2, &orphan);
    write_item_sharded(root, "docs/vision", 2, &tomb);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-dup"
kind = "section"
title = "First"
items = ["PV-3F9A2K7M", "PV-99999999"]

[[nodes]]
id = "sec-dup"
kind = "section"
title = "Second"
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();

    assert!(codes.contains(&"DUPLICATE_OUTLINE_NODE"), "{codes:?}");
    assert!(codes.contains(&"OUTLINE_MISSING_ITEM"), "{codes:?}");
    assert!(codes.contains(&"ORPHAN_ITEM"), "{codes:?}");

    // Ensure tombstone is NOT reported as an orphan.
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "ORPHAN_ITEM" && d.item_id.as_deref() == Some("PV-1B5C8D2Q")),
        "tombstone should be exempt from orphan check"
    );

    // Turning reject_orphans = false clears ORPHAN_ITEM.
    let relaxed = base_config_toml().replace("reject_orphans = true", "reject_orphans = false");
    write_file(&root.join("doctree.toml"), &relaxed);
    let ws2 = load_workspace(root).expect("reload");
    let report2 = validate_workspace(&ws2, &ValidateOptions::default());
    assert!(!report2.diagnostics.iter().any(|d| d.code == "ORPHAN_ITEM"));
}

#[test]
fn referential_integrity_dangling_kind_rules_and_tombstone_links() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let mut goal = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Goal",
    );
    let mut tomb = make_item(
        "PV-1B5C8D2Q",
        "vision",
        ItemKind::Verification,
        ItemStatus::Retired,
        "Retired verification",
    );
    tomb.lifecycle = Some(Lifecycle {
        retired_reason: Some("Replaced".to_owned()),
        ..Default::default()
    });
    let mut req = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Requirement,
        ItemStatus::Proposed,
        "Requirement",
    );

    // Invalid from kind (goal cannot use verified_by), invalid to kind (target is goal),
    // dangling link, and link to tombstone.
    goal.links.push(Link {
        relation: "verified_by".to_owned(),
        target: req.id.clone(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });
    req.links.push(Link {
        relation: "verified_by".to_owned(),
        target: "PV-ZZZZZZZZ".to_owned(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });
    req.links.push(Link {
        relation: "verified_by".to_owned(),
        target: tomb.id.clone(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });

    write_item_sharded(root, "docs/vision", 2, &goal);
    write_item_sharded(root, "docs/vision", 2, &req);
    write_item_sharded(root, "docs/vision", 2, &tomb);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M", "PV-7K2M9P4X"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();

    assert!(codes.contains(&"LINK_INVALID_FROM_KIND"), "{codes:?}");
    assert!(codes.contains(&"LINK_INVALID_TO_KIND"), "{codes:?}");
    assert!(codes.contains(&"DANGLING_LINK"), "{codes:?}");
    assert!(codes.contains(&"LINK_TO_TOMBSTONE"), "{codes:?}");

    // Disabling forbid_links_to_tombstones clears LINK_TO_TOMBSTONE.
    let relaxed = base_config_toml().replace(
        "forbid_links_to_tombstones = true",
        "forbid_links_to_tombstones = false",
    );
    write_file(&root.join("doctree.toml"), &relaxed);
    let ws2 = load_workspace(root).expect("reload");
    let report2 = validate_workspace(&ws2, &ValidateOptions::default());
    assert!(
        !report2
            .diagnostics
            .iter()
            .any(|d| d.code == "LINK_TO_TOMBSTONE")
    );
}

#[test]
fn acyclic_relation_cycle_detection() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let mut a = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "A",
    );
    let mut b = make_item(
        "PV-5M8P2R6C",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "B",
    );
    let mut c = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "C",
    );
    let mut self_loop = make_item(
        "PV-9R4T6W1N",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Self",
    );

    let link_to = |target: &str| Link {
        relation: "justified_by".to_owned(),
        target: target.to_owned(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    };

    a.links.push(link_to(&b.id));
    b.links.push(link_to(&c.id));
    c.links.push(link_to(&a.id));
    self_loop.links.push(link_to(&self_loop.id));

    for item in [&a, &b, &c, &self_loop] {
        write_item_sharded(root, "docs/vision", 2, item);
    }
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M", "PV-5M8P2R6C", "PV-7K2M9P4X", "PV-9R4T6W1N"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    let cycle_diags: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "RELATION_CYCLE")
        .collect();
    assert_eq!(cycle_diags.len(), 2, "{:?}", report.diagnostics);
    assert!(cycle_diags.iter().any(|d| {
        d.message
            .contains("PV-3F9A2K7M -> PV-5M8P2R6C -> PV-7K2M9P4X -> PV-3F9A2K7M")
    }));
    assert!(
        cycle_diags
            .iter()
            .any(|d| d.message.contains("PV-9R4T6W1N -> PV-9R4T6W1N"))
    );

    let relaxed = base_config_toml().replace("reject_cycles = true", "reject_cycles = false");
    write_file(&root.join("doctree.toml"), &relaxed);
    let ws2 = load_workspace(root).expect("reload");
    let report2 = validate_workspace(&ws2, &ValidateOptions::default());
    assert!(
        !report2
            .diagnostics
            .iter()
            .any(|d| d.code == "RELATION_CYCLE")
    );
}

#[test]
fn tombstone_metadata_integrity() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let split_bad = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Split,
        "Split bad",
    );
    let merged_bad = make_item(
        "PV-5M8P2R6C",
        "vision",
        ItemKind::Goal,
        ItemStatus::Merged,
        "Merged bad",
    );
    let retired_bad = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Goal,
        ItemStatus::Retired,
        "Retired bad",
    );
    let deprecated_warn = make_item(
        "PV-9R4T6W1N",
        "vision",
        ItemKind::Goal,
        ItemStatus::Deprecated,
        "Deprecated warn",
    );

    for item in [&split_bad, &merged_bad, &retired_bad, &deprecated_warn] {
        write_item_sharded(root, "docs/vision", 2, item);
    }
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-9R4T6W1N"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());

    let tomb_errs: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "TOMBSTONE_METADATA" && d.severity == Severity::Error)
        .collect();
    assert_eq!(tomb_errs.len(), 3, "{:?}", report.diagnostics);

    let dep_warn = report
        .diagnostics
        .iter()
        .find(|d| d.code == "DEPRECATED_MISSING_SUPERSEDED_BY")
        .expect("deprecated warning");
    assert_eq!(dep_warn.severity, Severity::Warning);
}

#[test]
fn normative_hash_mismatch_warning_vs_strict_error() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    let mut item = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Drift",
    );
    item.review = Some(ReviewInfo {
        normative_hash: Some(
            "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
        ),
        reviewed_hash: None,
        ratified_by: None,
        ratified_at: None,
    });
    write_item_sharded(root, "docs/vision", 2, &item);
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M"]
"#,
    );

    let ws = load_workspace(root).expect("load");

    let non_strict = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: false,
            check_coverage: false,
        },
    );
    assert!(non_strict.is_valid());
    assert_eq!(non_strict.warning_count(), 1);
    assert_eq!(non_strict.diagnostics[0].code, "NORMATIVE_HASH_MISMATCH");
    assert_eq!(non_strict.diagnostics[0].severity, Severity::Warning);

    let strict = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: true,
            check_coverage: false,
        },
    );
    assert!(!strict.is_valid());
    assert_eq!(strict.error_count(), 1);
    assert_eq!(strict.diagnostics[0].code, "NORMATIVE_HASH_MISMATCH");
    assert_eq!(strict.diagnostics[0].severity, Severity::Error);
}

#[test]
fn suspect_links_and_unratified_active_items() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    let cfg = WorkspaceConfig::load(root.join("doctree.toml")).expect("config");

    let mut target = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Target",
    );
    stamp_ratified(&mut target, &cfg);

    let mut active_unratified = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Active,
        "Active unratified",
    );
    active_unratified.review = Some(ReviewInfo {
        normative_hash: Some(compute_normative_hash(&active_unratified, &cfg)),
        reviewed_hash: Some("sha256:stale".to_owned()),
        ratified_by: None,
        ratified_at: None,
    });
    // Suspect link on propagate_suspect = true relation
    active_unratified.links.push(Link {
        relation: "justified_by".to_owned(),
        target: target.id.clone(),
        target_hash: Some("sha256:oldhash".to_owned()),
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });
    // Non-propagating relation should NOT flag suspect
    active_unratified.links.push(Link {
        relation: "references".to_owned(),
        target: target.id.clone(),
        target_hash: Some("sha256:oldhash".to_owned()),
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });

    write_item_sharded(root, "docs/vision", 2, &active_unratified);
    write_item_sharded(root, "docs/vision", 2, &target);
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M", "PV-7K2M9P4X"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());

    assert!(report.is_valid());
    assert_eq!(report.suspect_links.len(), 1);
    assert_eq!(report.suspect_links[0].source_id, "PV-3F9A2K7M");
    assert_eq!(report.suspect_links[0].relation, "justified_by");
    assert_eq!(report.suspect_links[0].target_id, "PV-7K2M9P4X");
    assert_eq!(report.suspect_links[0].recorded_hash, "sha256:oldhash");

    // Only the active item (not the proposed target) is reported unratified.
    assert_eq!(report.unratified_items.len(), 1);
    assert_eq!(report.unratified_items[0].item_id, "PV-3F9A2K7M");
    assert_eq!(
        report.unratified_items[0].reviewed_hash.as_deref(),
        Some("sha256:stale")
    );
}

#[test]
fn coverage_policy_outgoing_verified_by_and_incoming_verifies() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    let cfg = WorkspaceConfig::load(root.join("doctree.toml")).expect("config");

    let mut inv_missing = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Invariant,
        ItemStatus::Active,
        "Unverified invariant",
    );
    stamp_ratified(&mut inv_missing, &cfg);

    let mut inv_incoming = make_item(
        "PV-5M8P2R6C",
        "vision",
        ItemKind::Invariant,
        ItemStatus::Active,
        "Verified via incoming",
    );
    stamp_ratified(&mut inv_incoming, &cfg);

    let mut ver = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Verification,
        ItemStatus::Active,
        "Verifier",
    );
    ver.links.push(Link {
        relation: "verifies".to_owned(),
        target: inv_incoming.id.clone(),
        target_hash: None,
        reviewed_by: None,
        reviewed_at: None,
        note: None,
    });
    stamp_ratified(&mut ver, &cfg);

    for item in [&inv_missing, &inv_incoming, &ver] {
        write_item_sharded(root, "docs/vision", 2, item);
    }
    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M", "PV-5M8P2R6C", "PV-7K2M9P4X"]
"#,
    );

    let ws = load_workspace(root).expect("load");

    let without_cov = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: false,
            check_coverage: false,
        },
    );
    assert!(without_cov.is_valid());

    let with_cov = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: false,
            check_coverage: true,
        },
    );
    let cov_errs: Vec<_> = with_cov
        .diagnostics
        .iter()
        .filter(|d| d.code == "MISSING_VERIFICATION")
        .collect();
    assert_eq!(cov_errs.len(), 1);
    assert_eq!(cov_errs[0].item_id.as_deref(), Some("PV-3F9A2K7M"));
}

#[test]
fn doc_config_allowed_kinds_and_required_links() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();

    write_file(
        &root.join("docs/vision/doc.toml"),
        r#"allowed_kinds = ["requirement"]

[required_links]
requirement = ["justified_by"]
"#,
    );

    let bad_kind = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Goal,
        ItemStatus::Proposed,
        "Disallowed",
    );
    let missing_req_link = make_item(
        "PV-7K2M9P4X",
        "vision",
        ItemKind::Requirement,
        ItemStatus::Proposed,
        "Missing link",
    );
    write_item_sharded(root, "docs/vision", 2, &bad_kind);
    write_item_sharded(root, "docs/vision", 2, &missing_req_link);

    write_file(
        &root.join("docs/vision/outline.toml"),
        r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M", "PV-7K2M9P4X"]
"#,
    );

    let ws = load_workspace(root).expect("load");
    let report = validate_workspace(&ws, &ValidateOptions::default());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"DISALLOWED_KIND"), "{codes:?}");
    assert!(codes.contains(&"REQUIRED_LINK_MISSING"), "{codes:?}");
}

#[test]
fn in_memory_from_parts_matches_disk_validation_deterministically() {
    let tmp = setup_minimal_workspace(base_config_toml());
    let root = tmp.path();
    let cfg = WorkspaceConfig::load(root.join("doctree.toml")).expect("config");

    let mut inv = make_item(
        "PV-3F9A2K7M",
        "vision",
        ItemKind::Invariant,
        ItemStatus::Active,
        "In-memory item",
    );
    stamp_ratified(&mut inv, &cfg);
    let raw_item = format_item_toml(
        &inv,
        Some("#:schema ../../../.doctree/schemas/core-item.v1.schema.json"),
    );
    let raw_outline = r#"schema_version = "1.0"
doc = "vision"
title = "Vision"

[[nodes]]
id = "sec-1"
kind = "section"
title = "One"
items = ["PV-3F9A2K7M"]
"#;

    // Write to disk
    write_file(
        &root.join("docs/vision/items/3F/PV-3F9A2K7M.toml"),
        &raw_item,
    );
    write_file(&root.join("docs/vision/outline.toml"), raw_outline);
    let disk_ws = load_workspace(root).expect("load disk");
    let disk_report = validate_workspace(
        &disk_ws,
        &ValidateOptions {
            strict: true,
            check_coverage: true,
        },
    );

    // Build identical workspace in memory (M2 Git-blob seam)
    let loaded_item = load_item_from_str(
        "vision",
        "docs/vision/items/3F/PV-3F9A2K7M.toml",
        raw_item,
        &cfg,
    )
    .expect("load item from str");
    assert_eq!(
        loaded_item.schema_directive.as_deref(),
        Some("#:schema ../../../.doctree/schemas/core-item.v1.schema.json")
    );
    let (outline, outline_dir) =
        load_outline_from_str("docs/vision/outline.toml", raw_outline).expect("load outline");
    let eff = cfg.effective_doc_config("vision", None).expect("eff");
    let mut docs = BTreeMap::new();
    docs.insert(
        "vision".to_owned(),
        LoadedDocument {
            slug: "vision".to_owned(),
            path: "docs/vision".into(),
            config: eff,
            doc_config: None,
            outline_path: "docs/vision/outline.toml".into(),
            outline_raw: raw_outline.to_owned(),
            outline_schema_directive: outline_dir,
            outline,
            numbered_outline: compute_numbered_outline(
                &Outline {
                    schema_version: "1.0".to_owned(),
                    doc: "vision".to_owned(),
                    title: "Vision".to_owned(),
                    nodes: Vec::new(),
                },
                &BTreeMap::new(),
            ),
            items: vec![loaded_item],
        },
    );
    let mem_ws = LoadedWorkspace::from_parts(
        "/virtual".into(),
        "/virtual/doctree.toml".into(),
        cfg,
        docs,
        ExtensionSchemaRegistry::empty(),
    );
    let mem_report = validate_workspace(
        &mem_ws,
        &ValidateOptions {
            strict: true,
            check_coverage: true,
        },
    );

    assert_eq!(disk_report, mem_report);
    assert_eq!(
        disk_ws.document("vision").expect("vision").numbered_outline,
        mem_ws.document("vision").expect("vision").numbered_outline
    );
}
