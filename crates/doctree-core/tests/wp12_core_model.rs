//! Unit & contract tests for WP-1.2: config discovery, strict TOML model,
//! Crockford Base32 IDs, sharding, and lifecycle transitions.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use doctree_core::{
    CROCKFORD_ALPHABET, DatabaseBackend, DocConfig, DoctreeError, IdStrategy, Item, ItemKind,
    ItemStatus, Outline, OutlineNodeKind, RenderStyle, RenderTarget, WorkspaceConfig,
    allowed_transitions, can_transition, discover_root_with_env, generate_id, is_tombstone,
    is_valid_id_any_length, item_relative_path, mint_unique_id, prefix_of, shard_bucket, suffix_of,
    validate_id, validate_prefix, validate_shard_depth, validate_transition,
};
use serde_json::json;
use tempfile::tempdir;

const CANONICAL_PROBLEM_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-3F9A2K7M"
doc = "vision"
kind = "problem"
status = "active"
title = "Train Once, Freeze Forever"
statement = """
A model is optimized offline over a static dataset, then deployed as a fixed,
immutable function. Continuous adaptation in a changing world requires
retraining or fine-tuning, both of which induce catastrophic forgetting of
prior competencies."""
rationale = "Captures the core structural rigidity of offline monolithic tensor optimization."
tags = ["catastrophic-forgetting", "continual-learning", "offline-training"]

[authorship]
origin_author = "project-architect"
source_system = "human"

[[provenance]]
source_type = "legacy_markdown"
ref = "Project Vision Document.md"
excerpt_locator = "§1 / Bullet 1"
captured_at = "2026-12-29"
"#;

const CANONICAL_INVARIANT_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-7K2M9P4X"
doc = "vision"
kind = "invariant"
status = "active"
title = "Bounded Resource Homeostasis"
statement = """
The core must operate indefinitely within a fixed memory and compute envelope—
dynamically allocating capacity to absorb novel complexity while consolidating,
compressing, or pruning redundant structure."""
rationale = "Unbounded growth on finite hardware guarantees failure."
tags = ["homeostasis", "memory", "pruning"]

[review]
normative_hash = "sha256:a1f4c9028e3d5b7a11f89c3e2d0b4f6a8c1e3d5b7a9c2e4f6a8b0d2e4f6a8c1e"
reviewed_hash  = "sha256:a1f4c9028e3d5b7a11f89c3e2d0b4f6a8c1e3d5b7a9c2e4f6a8b0d2e4f6a8c1e"
ratified_by    = "@lead-architect"
ratified_at    = "2026-12-29"

[authorship]
origin_author = "@lead-architect"
contributors  = ["@systems-eng"]
source_system = "human"

[[provenance]]
source_type = "legacy_markdown"
ref = "Project Vision Document.md"
excerpt_locator = "§3 / Bullet 3"
captured_at = "2026-12-29"

[[links]]
relation = "justified_by"
target = "PV-5M8P2R6C"
target_hash = "sha256:4a9c0018f2b1443a90e2d1c4b5a6f7e8d9c0b1a2f3e4d5c6b7a8990011223344"
reviewed_by = "@lead-architect"
reviewed_at = "2026-12-29"

[[links]]
relation = "verified_by"
target = "PV-9R4T6W1N"
target_hash = "sha256:7d3e1120ab44c9e87f6d5c4b3a2e1f0d9c8b7a6f5e4d3c2b1a0f9e8d7c6b5a44"
reviewed_by = "@qa-lead"
reviewed_at = "2026-12-29"
note = "Verified under hard OS memory/VRAM ceiling in Endurance Burn."

[ext.hardware]
envelope = "fixed-memory-and-compute"
target_class = "commodity-cpu-gpu"
allow_unbounded_growth = false
"#;

const CANONICAL_DOD_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-9R4T6W1N"
doc = "vision"
kind = "verification"
status = "active"
title = "Homeostatic Indefinite Stability"
statement = """
Under prolonged, open-ended operation within a fixed memory and compute budget,
the core dynamically allocates capacity for new complexity and consolidates or
prunes unused structure—never diverging, saturating into rigidity, or exhausting
hardware resources."""
tags = ["black-box", "dod", "endurance"]

[authorship]
origin_author = "@qa-lead"
source_system = "human"

[[links]]
relation = "verifies"
target = "PV-7K2M9P4X"
target_hash = "sha256:a1f4c9028e3d5b7a11f89c3e2d0b4f6a8c1e3d5b7a9c2e4f6a8b0d2e4f6a8c1e"
reviewed_by = "@qa-lead"
reviewed_at = "2026-12-29"

[ext.verification]
scenario_name = "The Resource-Capped Endurance Burn"
protocol = """
Pin the core inside a hard OS memory/VRAM ceiling. Run a continuous,
non-repeating, adversarial stream (drifting distributions, corrupted bursts)
over an extended duration, then introduce a brand-new task at the end."""
pass_signal = """
Zero out-of-memory crashes or numerical divergence, stable memory below the cap,
and fresh-task learning speed at the end comparable to the beginning."""
failure_mode_caught = """
Unbounded capacity leaks, silent numerical drift, and structural ossification."""
telemetry = ["wall_clock_latency", "cpu_gpu_utilization", "memory_footprint"]
"#;

const CANONICAL_TOMBSTONE_TOML: &str = r#"#:schema ../../../.doctree/schemas/core-item.v1.schema.json
schema_version = "1.0"
id = "PV-1B5C8D2Q"
doc = "vision"
kind = "invariant"
status = "split"
title = "Legacy Combined Resource & Parallelism Clause"
statement = """
(Historical record retained for auditability.) Combined fixed-budget homeostasis
with SIMD/SIMT silicon-native parallelism in a single requirement."""
rationale = "Split so memory homeostasis and vector parallelism can be verified independently."

[authorship]
origin_author = "@lead-architect"
source_system = "human"

[lifecycle]
split_into = ["PV-7K2M9P4X", "PV-4N8Q1Z5W"]
superseded_by = ["PV-7K2M9P4X", "PV-4N8Q1Z5W"]
retired_reason = "Violated atomic-claim rule; split into two independently testable invariants."
"#;

const CANONICAL_OUTLINE_TOML: &str = r#"#:schema ../../.doctree/schemas/outline.v1.schema.json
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
id = "sec-invariants"
kind = "section"
title = "Hardware & Interaction Invariants"
number = true
render = { style = "bullet_list" }
items = ["PV-7K2M9P4X", "PV-4N8Q1Z5W"]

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
render = { style = "table", columns = ["title", "ext.verification.protocol", "ext.verification.pass_signal", "ext.verification.failure_mode_caught"] }
items = ["PV-9R4T6W1N"]
"#;

const REFERENCE_CONFIG_TOML: &str = r#"#:schema .doctree/schemas/config.v1.schema.json

[project]
name = "project-vision-specs"
schema_version = "1.0"

[id]
strategy = "crockford_base32"
length = 8

[storage]
shard_depth = 2
format_on_write = true
line_endings = "lf"

[hash]
algorithm = "sha256"
normative_fields = ["kind", "title", "statement", "normative_notes"]
unicode_normalization = "NFKC"

[documents.vision]
path = "docs/vision"
prefix = "PV"

[documents.dod]
path = "docs/dod"
prefix = "DOD"

[links.relations.verified_by]
inverse = "verifies"
acyclic = false
propagate_suspect = true
allowed_from = ["invariant", "requirement"]
allowed_to = ["verification"]

[links.relations.justified_by]
inverse = "justifies"
acyclic = true
propagate_suspect = true

[extensions.hardware]
schema = ".doctree/schemas/ext/hardware.schema.json"

[extensions.verification]
schema = ".doctree/schemas/ext/verification.schema.json"
normative_fields = ["protocol", "pass_signal"]

[database]
backend = "sqlite"
sqlite_path = ".cache/doctree.db"

[mcp]
read_only = false
worktree_root = ".worktrees"
branch_prefix = "doctree-agent/"
max_response_bytes = 65536
forbidden_fields = ["review.reviewed_hash", "review.ratified_by", "review.ratified_at"]

[render]
targets = ["markdown", "html"]
output_dir = "generated"
forbid_volatile_fields = true

[validation]
reject_orphans = true
reject_cycles = true
require_verification_for = ["invariant"]
forbid_links_to_tombstones = true

[[workspace.sources]]
alias = "core-arch"
path = "../core-arch-specs"
ref = "v1.0.0"
read_only = true
"#;

#[test]
fn canonical_spec_examples_deserialize_losslessly() {
    let problem: Item = toml::from_str(CANONICAL_PROBLEM_TOML).expect("parse problem item");
    assert_eq!(problem.id, "PV-3F9A2K7M");
    assert_eq!(problem.kind, ItemKind::Problem);
    assert_eq!(problem.status, ItemStatus::Active);
    assert_eq!(problem.tags.len(), 3);
    assert_eq!(problem.provenance.len(), 1);
    assert_eq!(
        problem.provenance[0].source_ref,
        "Project Vision Document.md"
    );
    assert!(problem.review.is_none());
    assert!(problem.ext.is_empty());

    let invariant: Item = toml::from_str(CANONICAL_INVARIANT_TOML).expect("parse invariant item");
    assert_eq!(invariant.id, "PV-7K2M9P4X");
    assert_eq!(invariant.kind, ItemKind::Invariant);
    let review = invariant.review.as_ref().expect("review section");
    assert_eq!(review.ratified_by.as_deref(), Some("@lead-architect"));
    assert_eq!(review.normative_hash, review.reviewed_hash);
    assert_eq!(invariant.authorship.contributors, vec!["@systems-eng"]);
    assert_eq!(invariant.links.len(), 2);
    assert_eq!(invariant.links[0].relation, "justified_by");
    assert_eq!(invariant.links[1].relation, "verified_by");
    assert_eq!(
        invariant.ext.get("hardware"),
        Some(&json!({
            "allow_unbounded_growth": false,
            "envelope": "fixed-memory-and-compute",
            "target_class": "commodity-cpu-gpu"
        }))
    );

    let dod: Item = toml::from_str(CANONICAL_DOD_TOML).expect("parse verification item");
    assert_eq!(dod.id, "PV-9R4T6W1N");
    assert_eq!(dod.kind, ItemKind::Verification);
    let ver_ext = dod.ext.get("verification").expect("verification extension");
    assert_eq!(
        ver_ext["scenario_name"],
        json!("The Resource-Capped Endurance Burn")
    );
    assert_eq!(
        ver_ext["telemetry"],
        json!([
            "wall_clock_latency",
            "cpu_gpu_utilization",
            "memory_footprint"
        ])
    );

    let tombstone: Item = toml::from_str(CANONICAL_TOMBSTONE_TOML).expect("parse tombstone item");
    assert_eq!(tombstone.id, "PV-1B5C8D2Q");
    assert_eq!(tombstone.status, ItemStatus::Split);
    assert!(is_tombstone(tombstone.status));
    let lc = tombstone.lifecycle.as_ref().expect("lifecycle section");
    assert_eq!(lc.split_into, vec!["PV-7K2M9P4X", "PV-4N8Q1Z5W"]);
    assert_eq!(lc.superseded_by, vec!["PV-7K2M9P4X", "PV-4N8Q1Z5W"]);
    assert!(lc.retired_reason.is_some());

    let outline: Outline = toml::from_str(CANONICAL_OUTLINE_TOML).expect("parse outline");
    assert_eq!(outline.doc, "vision");
    assert_eq!(outline.nodes.len(), 3);
    assert_eq!(
        outline.nodes[0].render.as_ref().map(|r| r.style),
        Some(RenderStyle::BulletList)
    );
    assert_eq!(outline.nodes[0].kind, OutlineNodeKind::Section);
    let sub = &outline.nodes[2].children[0];
    assert_eq!(sub.id, "sec-dod-matrix");
    assert_eq!(sub.kind, OutlineNodeKind::Subsection);
    let table = sub.render.as_ref().expect("table render hint");
    assert_eq!(table.style, RenderStyle::Table);
    assert_eq!(table.columns.len(), 4);
}

#[test]
fn unknown_fields_fail_loudly_at_parse_time() {
    let typo_statement = CANONICAL_PROBLEM_TOML.replace("statement =", "statemnt =");
    assert!(toml::from_str::<Item>(&typo_statement).is_err());

    let typo_author = CANONICAL_PROBLEM_TOML.replace("origin_author =", "auther =");
    assert!(toml::from_str::<Item>(&typo_author).is_err());

    let typo_review = CANONICAL_INVARIANT_TOML.replace("ratified_by", "ratifed_by");
    assert!(toml::from_str::<Item>(&typo_review).is_err());

    let typo_link = CANONICAL_INVARIANT_TOML.replace("target_hash =", "trg_hash =");
    assert!(toml::from_str::<Item>(&typo_link).is_err());

    let typo_lifecycle = CANONICAL_TOMBSTONE_TOML.replace("split_into =", "splt_into =");
    assert!(toml::from_str::<Item>(&typo_lifecycle).is_err());

    let typo_outline = CANONICAL_OUTLINE_TOML.replace("number = true", "numbr = true");
    assert!(toml::from_str::<Outline>(&typo_outline).is_err());

    let typo_config = REFERENCE_CONFIG_TOML.replace("shard_depth = 2", "shard_dpth = 2");
    assert!(WorkspaceConfig::from_toml_str(&typo_config, "doctree.toml").is_err());

    let typo_doc_cfg = "prefx = \"PV\"\n";
    assert!(DocConfig::from_toml_str(typo_doc_cfg, "doc.toml").is_err());

    let extra_meta = format!("{CANONICAL_PROBLEM_TOML}\n[meta]\nunknown_key = \"nope\"\n");
    assert!(toml::from_str::<Item>(&extra_meta).is_err());
}

#[test]
fn reference_config_and_doc_inheritance() {
    let cfg = WorkspaceConfig::from_toml_str(REFERENCE_CONFIG_TOML, "doctree.toml")
        .expect("parse reference config");
    assert_eq!(cfg.project.name, "project-vision-specs");
    assert_eq!(cfg.id.strategy, IdStrategy::CrockfordBase32);
    assert_eq!(cfg.id.length, 8);
    assert_eq!(cfg.storage.shard_depth, 2);
    assert_eq!(cfg.database.backend, DatabaseBackend::Sqlite);
    assert_eq!(cfg.extensions.len(), 2);
    assert_eq!(
        cfg.extensions["hardware"].normative_fields,
        Vec::<String>::new()
    );
    assert_eq!(
        cfg.extensions["verification"].normative_fields,
        vec!["protocol", "pass_signal"]
    );
    assert_eq!(cfg.workspace.sources.len(), 1);
    assert_eq!(cfg.workspace.sources[0].alias, "core-arch");
    assert_eq!(cfg.workspace.sources[0].git_ref.as_deref(), Some("v1.0.0"));
    assert!(cfg.workspace.sources[0].read_only);

    let doc_override = DocConfig::from_toml_str(
        r#"
prefix = "VIS"
allowed_kinds = ["problem", "invariant", "verification"]

[required_links]
invariant = ["verified_by"]

[render]
targets = ["markdown"]
output_dir = "out/vision"

[render.templates]
markdown = ".doctree/templates/vision.jinja"
"#,
        "doc.toml",
    )
    .expect("parse doc override");

    let effective = cfg
        .effective_doc_config("vision", Some(&doc_override))
        .expect("merge effective doc config");
    assert_eq!(effective.prefix, "VIS");
    assert_eq!(
        effective.allowed_kinds,
        Some(vec![
            ItemKind::Problem,
            ItemKind::Invariant,
            ItemKind::Verification
        ])
    );
    assert_eq!(
        effective.required_links,
        BTreeMap::from([(ItemKind::Invariant, vec!["verified_by".to_owned()])])
    );
    assert_eq!(effective.render.targets, vec![RenderTarget::Markdown]);
    assert_eq!(effective.render.output_dir, "out/vision");
    assert_eq!(
        effective
            .render
            .templates
            .get("markdown")
            .map(String::as_str),
        Some(".doctree/templates/vision.jinja")
    );

    let bad_doc = DocConfig::from_toml_str("prefix = \"bad\"\n", "doc.toml");
    assert!(matches!(bad_doc, Err(DoctreeError::InvalidPrefix { .. })));
    assert!(matches!(
        cfg.effective_doc_config("missing", None),
        Err(DoctreeError::DocumentNotFound { .. })
    ));
}

#[test]
fn discovery_precedence_cli_env_upward() {
    let tmp = tempdir().expect("tempdir");
    let root_upward = tmp.path().join("ws-upward");
    let nested = root_upward.join("docs/vision/items/7K");
    let root_env = tmp.path().join("ws-env");
    let root_cli = tmp.path().join("ws-cli");
    let alt_cfg_path = tmp.path().join("custom.toml");

    fs::create_dir_all(&nested).expect("mkdir nested");
    fs::create_dir_all(&root_env).expect("mkdir env");
    fs::create_dir_all(&root_cli).expect("mkdir cli");

    fs::write(root_upward.join("doctree.toml"), "").expect("write upward cfg");
    fs::write(root_env.join("doctree.toml"), "").expect("write env cfg");
    fs::write(root_cli.join("doctree.toml"), "").expect("write cli cfg");
    fs::write(&alt_cfg_path, "").expect("write alt cfg");

    // Tier 3: upward walk
    let found = discover_root_with_env(None, None, None, None, &nested).expect("upward walk");
    assert_eq!(found.root, root_upward);
    assert_eq!(found.config_path, root_upward.join("doctree.toml"));

    // Tier 2: DOCTREE_ROOT beats upward walk
    let found =
        discover_root_with_env(None, None, None, Some(&root_env), &nested).expect("env root wins");
    assert_eq!(found.root, root_env);
    assert_eq!(found.config_path, root_env.join("doctree.toml"));

    // Tier 2: DOCTREE_CONFIG beats DOCTREE_ROOT
    let found = discover_root_with_env(None, None, Some(&alt_cfg_path), Some(&root_env), &nested)
        .expect("env config wins");
    assert_eq!(found.root, root_env);
    assert_eq!(found.config_path, alt_cfg_path);

    // Tier 1: CLI --root beats env
    let found = discover_root_with_env(
        None,
        Some(&root_cli),
        Some(&alt_cfg_path),
        Some(&root_env),
        &nested,
    )
    .expect("cli root wins");
    assert_eq!(found.root, root_cli);
    assert_eq!(found.config_path, root_cli.join("doctree.toml"));

    // Tier 1: CLI --config beats CLI --root for config_path
    let found = discover_root_with_env(
        Some(&alt_cfg_path),
        None,
        Some(&root_env.join("doctree.toml")),
        Some(&root_env),
        &nested,
    )
    .expect("cli config wins");
    assert_eq!(found.root, tmp.path());
    assert_eq!(found.config_path, alt_cfg_path);

    // Missing explicit config errors loudly
    let missing = tmp.path().join("does-not-exist.toml");
    assert!(matches!(
        discover_root_with_env(Some(&missing), None, None, None, &nested),
        Err(DoctreeError::ConfigPathNotFound { .. })
    ));

    // Upward walk from empty tempdir fails with ConfigNotFound
    let isolated = tempdir().expect("isolated tempdir");
    assert!(matches!(
        discover_root_with_env(None, None, None, None, isolated.path()),
        Err(DoctreeError::ConfigNotFound { .. })
    ));
}

#[test]
fn crockford_base32_alphabet_validation_and_minting() {
    assert_eq!(CROCKFORD_ALPHABET.len(), 32);
    for forbidden in *b"ILOU" {
        assert!(!CROCKFORD_ALPHABET.contains(&forbidden));
        let bad_id = format!("PV-0000000{}", char::from(forbidden));
        assert!(validate_id(&bad_id, 8).is_err(), "must reject {bad_id}");
        assert!(!is_valid_id_any_length(&bad_id));
    }

    assert!(validate_prefix("PV").is_ok());
    assert!(validate_prefix("DOD").is_ok());
    assert!(validate_prefix("A1B2C3").is_ok());
    assert!(validate_prefix("P").is_err());
    assert!(validate_prefix("1PV").is_err());
    assert!(validate_prefix("pv").is_err());
    assert!(validate_prefix("ABCDEFG").is_err());

    assert!(validate_id("PV-7K2M9P4X", 8).is_ok());
    assert!(validate_id("PV-7K2M9P4X", 10).is_err());
    assert!(validate_id("PV-7K2M9", 6).is_err());
    assert!(validate_id("PV-7K2M9P4X", 5).is_err());
    assert!(validate_id("PV-7K2M9P4X", 13).is_err());
    assert!(validate_id("PV-7k2m9p4x", 8).is_err());

    assert_eq!(prefix_of("PV-7K2M9P4X"), Some("PV"));
    assert_eq!(suffix_of("PV-7K2M9P4X"), Some("7K2M9P4X"));

    let mut seen = BTreeSet::new();
    for _ in 0..200 {
        let id = generate_id("PV", 8).expect("generate id");
        assert!(validate_id(&id, 8).is_ok());
        for ch in ['I', 'L', 'O', 'U'] {
            assert!(!id.ends_with(ch));
            assert!(!suffix_of(&id).expect("suffix").contains(ch));
        }
        seen.insert(id);
    }
    assert_eq!(seen.len(), 200);

    let unique = mint_unique_id("PV", 8, &seen).expect("mint unique");
    assert!(!seen.contains(&unique));
    assert!(validate_id(&unique, 8).is_ok());
}

#[test]
fn shard_paths_for_depths_0_2_3() {
    let doc = Path::new("docs/vision");
    let id = "PV-7K2M9P4X";

    assert_eq!(
        item_relative_path(doc, id, 0).expect("depth 0"),
        PathBuf::from("docs/vision/items/PV-7K2M9P4X.toml")
    );
    assert_eq!(
        item_relative_path(doc, id, 2).expect("depth 2"),
        PathBuf::from("docs/vision/items/7K/PV-7K2M9P4X.toml")
    );
    assert_eq!(
        item_relative_path(doc, id, 3).expect("depth 3"),
        PathBuf::from("docs/vision/items/7K2/PV-7K2M9P4X.toml")
    );

    assert_eq!(shard_bucket(id, 0).expect("bucket 0"), None);
    assert_eq!(
        shard_bucket(id, 2).expect("bucket 2"),
        Some("7K".to_owned())
    );
    assert_eq!(
        shard_bucket(id, 3).expect("bucket 3"),
        Some("7K2".to_owned())
    );

    assert!(validate_shard_depth(1).is_err());
    assert!(validate_shard_depth(4).is_err());
    assert!(item_relative_path(doc, id, 1).is_err());
    assert!(item_relative_path(doc, "PV-INVALID!", 2).is_err());
}

#[test]
fn lifecycle_transition_matrix_matches_spec() {
    let all = [
        ItemStatus::Draft,
        ItemStatus::Proposed,
        ItemStatus::Active,
        ItemStatus::Deprecated,
        ItemStatus::Split,
        ItemStatus::Merged,
        ItemStatus::Retired,
    ];

    for from in all {
        for to in all {
            let expected = match from {
                ItemStatus::Draft => matches!(to, ItemStatus::Proposed | ItemStatus::Retired),
                ItemStatus::Proposed => {
                    matches!(
                        to,
                        ItemStatus::Active | ItemStatus::Draft | ItemStatus::Retired
                    )
                }
                ItemStatus::Active => matches!(
                    to,
                    ItemStatus::Deprecated
                        | ItemStatus::Split
                        | ItemStatus::Merged
                        | ItemStatus::Retired
                ),
                ItemStatus::Deprecated => matches!(to, ItemStatus::Retired | ItemStatus::Active),
                ItemStatus::Split | ItemStatus::Merged | ItemStatus::Retired => false,
            };
            assert_eq!(
                can_transition(from, to),
                expected,
                "transition {from} -> {to} mismatch"
            );
            assert_eq!(validate_transition(from, to).is_ok(), expected);
        }
    }

    assert_eq!(allowed_transitions(ItemStatus::Split), []);
    assert_eq!(allowed_transitions(ItemStatus::Merged), []);
    assert_eq!(allowed_transitions(ItemStatus::Retired), []);

    assert!(!is_tombstone(ItemStatus::Draft));
    assert!(!is_tombstone(ItemStatus::Proposed));
    assert!(!is_tombstone(ItemStatus::Active));
    assert!(!is_tombstone(ItemStatus::Deprecated));
    assert!(is_tombstone(ItemStatus::Split));
    assert!(is_tombstone(ItemStatus::Merged));
    assert!(is_tombstone(ItemStatus::Retired));
}

#[test]
fn item_roundtrip_serde_json_and_toml() {
    let item: Item = toml::from_str(CANONICAL_INVARIANT_TOML).expect("parse invariant");
    let json_val = serde_json::to_value(&item).expect("serialize item to json");
    let from_json: Item = serde_json::from_value(json_val).expect("deserialize item from json");
    assert_eq!(item, from_json);
}
