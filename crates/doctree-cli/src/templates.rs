//! Default starter templates written by `doctree init`.

/// Example JSON Schema for `[ext.hardware]` payloads.
pub const HARDWARE_EXT_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "Hardware Extension",
  "description": "Resource envelope and hardware target constraints for [ext.hardware].",
  "type": "object",
  "required": ["envelope", "target_class", "allow_unbounded_growth"],
  "properties": {
    "envelope": {
      "type": "string",
      "minLength": 1
    },
    "target_class": {
      "type": "string",
      "minLength": 1
    },
    "allow_unbounded_growth": {
      "type": "boolean"
    }
  },
  "additionalProperties": false
}
"#;

/// Example JSON Schema for `[ext.verification]` payloads.
pub const VERIFICATION_EXT_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "Verification Extension",
  "description": "Black-box verification scenario metadata for [ext.verification].",
  "type": "object",
  "required": ["scenario_name", "protocol", "pass_signal", "failure_mode_caught"],
  "properties": {
    "scenario_name": {
      "type": "string",
      "minLength": 1
    },
    "protocol": {
      "type": "string",
      "minLength": 1
    },
    "pass_signal": {
      "type": "string",
      "minLength": 1
    },
    "failure_mode_caught": {
      "type": "string",
      "minLength": 1
    },
    "telemetry": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "additionalProperties": false
}
"#;

/// Generates a starter `doctree.toml` workspace configuration.
#[must_use]
pub fn default_config_toml(project_name: &str, doc_slug: &str, prefix: &str) -> String {
    format!(
        r#"#:schema .doctree/schemas/config.v1.schema.json

[project]
name = "{project_name}"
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

[documents.{doc_slug}]
path = "docs/{doc_slug}"
prefix = "{prefix}"

[links.relations.verified_by]
inverse = "verifies"
acyclic = false
propagate_suspect = true
allowed_from = ["invariant", "requirement"]
allowed_to = ["verification"]

[links.relations.verifies]
inverse = "verified_by"
acyclic = false
propagate_suspect = true
allowed_from = ["verification"]
allowed_to = ["invariant", "requirement"]

[links.relations.justified_by]
inverse = "justifies"
acyclic = true
propagate_suspect = true

[extensions.hardware]
schema = ".doctree/schemas/ext/hardware.schema.json"
normative_fields = ["envelope", "target_class", "allow_unbounded_growth"]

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
"#
    )
}

/// Generates a starter per-document `doc.toml`.
#[must_use]
pub fn default_doc_toml(prefix: &str) -> String {
    format!("prefix = \"{prefix}\"\n")
}

/// Generates a starter `outline.toml` manifest for a document.
#[must_use]
pub fn default_outline_toml(doc_slug: &str, title: &str) -> String {
    format!(
        r#"#:schema ../../.doctree/schemas/outline.v1.schema.json
schema_version = "1.0"
doc = "{doc_slug}"
title = "{title}"

[[nodes]]
id = "sec-overview"
kind = "section"
title = "Overview"
number = true
render = {{ style = "bullet_list" }}
"#
    )
}
