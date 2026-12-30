//! Guard rejecting agent write patches targeting protected ratification or
//! configured forbidden fields (`[mcp].forbidden_fields` and link review sign-off).

use std::collections::BTreeSet;
use std::fmt;

use doctree_core::{ItemStatus, McpConfig, Provenance, WorkspaceConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lifecycle statuses permitted when AI agents create new items.
///
/// Restricts MCP creation tools strictly to non-ratified, non-terminal states
/// (`draft` or `proposed`). Ratified (`active`) and lifecycle-terminal
/// (`deprecated`, `split`, `merged`, `retired`) statuses are never permitted
/// via creation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentItemStatus {
    /// Work-in-progress item; omitted from default renders.
    Draft,
    /// Proposed item awaiting human review and ratification (default).
    #[default]
    Proposed,
}

impl AgentItemStatus {
    /// Converts into the core [`ItemStatus`].
    #[must_use]
    pub const fn into_item_status(self) -> ItemStatus {
        match self {
            Self::Draft => ItemStatus::Draft,
            Self::Proposed => ItemStatus::Proposed,
        }
    }

    /// Canonical lowercase string form used in TOML and JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Proposed => "proposed",
        }
    }
}

/// Returns `true` when `hash` matches `^sha256:[0-9a-f]{64}$`.
#[must_use]
pub fn is_valid_source_hash(hash: &str) -> bool {
    let Some(hex) = hash.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Validates a slice of external `[[provenance]]` entries supplied to MCP write tools.
///
/// Ensures every entry has a non-empty `source_type` and `ref`, and that any
/// supplied `source_hash` matches `^sha256:[0-9a-f]{64}$`.
///
/// # Errors
///
/// Returns a human-readable validation error describing the first invalid entry.
pub fn validate_provenance_entries(entries: &[Provenance]) -> Result<(), String> {
    for (idx, entry) in entries.iter().enumerate() {
        if entry.source_type.trim().is_empty() {
            return Err(format!("provenance[{idx}].source_type must not be empty"));
        }
        if entry.source_ref.trim().is_empty() {
            return Err(format!("provenance[{idx}].ref must not be empty"));
        }
        if let Some(hash) = &entry.source_hash
            && !is_valid_source_hash(hash)
        {
            return Err(format!(
                "provenance[{idx}].source_hash '{hash}' must match ^sha256:[0-9a-f]{{64}}$"
            ));
        }
    }
    Ok(())
}

/// Verifies that scaffolding a new document did not mutate `[mcp]`, `[validation]`,
/// existing `[documents.*]`, or existing `[links.relations.*]` entries.
///
/// # Errors
///
/// Returns a human-readable error if any protected config section or existing
/// document/relation entry changed.
pub fn verify_scaffold_preserves_security_policy(
    before: &WorkspaceConfig,
    after: &WorkspaceConfig,
) -> Result<(), String> {
    if after.mcp != before.mcp {
        return Err("propose_document must not modify [mcp] configuration".to_owned());
    }
    if after.validation != before.validation {
        return Err("propose_document must not modify [validation] configuration".to_owned());
    }
    for (slug, entry) in &before.documents {
        match after.documents.get(slug) {
            Some(updated) if updated == entry => {}
            _ => {
                return Err(format!(
                    "propose_document must not modify existing document '{slug}'"
                ));
            }
        }
    }
    for (relation, rule) in &before.links.relations {
        match after.links.relations.get(relation) {
            Some(updated) if updated == rule => {}
            _ => {
                return Err(format!(
                    "propose_document must not modify existing link relation '{relation}'"
                ));
            }
        }
    }
    Ok(())
}

/// Core item ratification fields always protected from MCP write mutations,
/// even if omitted from `doctree.toml`'s `[mcp].forbidden_fields`.
pub const CORE_PROTECTED_FIELDS: &[&str] = &[
    "review.reviewed_hash",
    "review.ratified_by",
    "review.ratified_at",
];

/// Link approval fields always protected from MCP write mutations.
pub const PROTECTED_LINK_FIELDS: &[&str] = &["reviewed_by", "reviewed_at", "target_hash"];

/// Details of a rejected patch targeting a protected or forbidden field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForbiddenFieldViolation {
    /// Dotted field path encountered in the patch payload.
    pub field: String,
    /// Rule or configured entry that rejected this field.
    pub rule: String,
}

impl fmt::Display for ForbiddenFieldViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mutation of forbidden field '{}' is rejected (protected by '{}')",
            self.field, self.rule
        )
    }
}

impl std::error::Error for ForbiddenFieldViolation {}

/// Enforces `config.mcp.forbidden_fields`, core ratification fields, and link
/// review sign-off fields on agent write patches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForbiddenFieldGuard {
    forbidden_fields: BTreeSet<String>,
}

impl ForbiddenFieldGuard {
    /// Builds a guard combining [`CORE_PROTECTED_FIELDS`],
    /// `links.{reviewed_by,reviewed_at,target_hash}`, and `config.forbidden_fields`.
    #[must_use]
    pub fn from_config(config: &McpConfig) -> Self {
        let mut forbidden_fields = BTreeSet::new();

        for field in CORE_PROTECTED_FIELDS {
            forbidden_fields.insert((*field).to_owned());
        }
        for field in PROTECTED_LINK_FIELDS {
            forbidden_fields.insert(format!("links.{field}"));
        }
        for field in &config.forbidden_fields {
            let trimmed = field.trim();
            if !trimmed.is_empty() {
                forbidden_fields.insert(normalize_field_path(trimmed));
            }
        }

        Self { forbidden_fields }
    }

    /// Returns the complete normalized set of protected field paths.
    #[must_use]
    pub fn forbidden_fields(&self) -> &BTreeSet<String> {
        &self.forbidden_fields
    }

    /// Validates a JSON patch object against all protected and forbidden fields.
    ///
    /// Rejects both nested JSON paths (e.g., `{"review": {"reviewed_hash": "..."}}`)
    /// and flat dotted paths (e.g., `{"review.reviewed_hash": "..."}`), as well as
    /// link sign-off fields inside `links` arrays (`reviewed_by`, `reviewed_at`,
    /// `target_hash`).
    ///
    /// # Errors
    ///
    /// Returns [`ForbiddenFieldViolation`] on the first offending field found
    /// (in deterministic sorted key order).
    pub fn check_patch(&self, patch: &Value) -> Result<(), ForbiddenFieldViolation> {
        let Some(obj) = patch.as_object() else {
            return Ok(());
        };
        for (key, value) in obj {
            self.check_value(key, value)?;
        }
        Ok(())
    }

    /// Validates a single dotted field path against the forbidden set.
    ///
    /// # Errors
    ///
    /// Returns [`ForbiddenFieldViolation`] if `field_path` equals or lies beneath
    /// any protected field rule.
    pub fn check_field_path(&self, field_path: &str) -> Result<(), ForbiddenFieldViolation> {
        let normalized = normalize_field_path(field_path);
        if let Some(rule) = self.match_rule(&normalized) {
            return Err(ForbiddenFieldViolation {
                field: field_path.to_owned(),
                rule: rule.to_owned(),
            });
        }
        Ok(())
    }

    fn check_value(&self, path: &str, value: &Value) -> Result<(), ForbiddenFieldViolation> {
        let normalized = normalize_field_path(path);

        if let Some(rule) = self.match_rule(&normalized) {
            return Err(ForbiddenFieldViolation {
                field: path.to_owned(),
                rule: rule.to_owned(),
            });
        }

        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let child_path = format!("{path}.{key}");
                    self.check_value(&child_path, child)?;
                }
            }
            Value::Array(items) => {
                for (idx, item) in items.iter().enumerate() {
                    if let Value::Object(map) = item {
                        for (key, child) in map {
                            let child_path = format!("{path}[{idx}].{key}");
                            self.check_value(&child_path, child)?;
                        }
                    }
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn match_rule(&self, normalized_path: &str) -> Option<&str> {
        for rule in &self.forbidden_fields {
            if normalized_path == rule {
                return Some(rule.as_str());
            }
            // Reject patches replacing an entire parent table when a child is protected?
            // Wait: allow `patch: { "review": {} }` or `patch: { "links": [...] }` as long
            // as no forbidden child key is present inside. Only reject if `normalized_path`
            // is the rule itself OR a descendant of `rule` (e.g., rule="review" blocks
            // "review.reviewed_hash").
            if let Some(rest) = normalized_path.strip_prefix(rule.as_str())
                && rest.starts_with('.')
            {
                return Some(rule.as_str());
            }
        }
        None
    }
}

/// Normalizes array index notation (`links[0].reviewed_by`, `links.*.reviewed_by`)
/// into canonical dotted paths (`links.reviewed_by`) for deterministic rule matching.
fn normalize_field_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '[' {
            for inner in chars.by_ref() {
                if inner == ']' {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }

    out.split('.')
        .filter(|seg| !seg.is_empty() && *seg != "*")
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_guard() -> ForbiddenFieldGuard {
        ForbiddenFieldGuard::from_config(&McpConfig::default())
    }

    #[test]
    fn rejects_nested_and_flat_ratification_fields() {
        let guard = default_guard();

        for patch in [
            serde_json::json!({ "review": { "reviewed_hash": "sha256:abc" } }),
            serde_json::json!({ "review": { "ratified_by": "@agent" } }),
            serde_json::json!({ "review": { "ratified_at": "2026-12-30" } }),
            serde_json::json!({ "review": { "reviewed_hash": null } }),
            serde_json::json!({ "review.reviewed_hash": "sha256:abc" }),
            serde_json::json!({ "review.ratified_by": "@agent" }),
            serde_json::json!({ "review.ratified_at": "2026-12-30" }),
        ] {
            assert!(
                guard.check_patch(&patch).is_err(),
                "expected reject: {patch}"
            );
        }
    }

    #[test]
    fn rejects_link_approval_fields_in_arrays_and_flat_paths() {
        let guard = default_guard();

        for patch in [
            serde_json::json!({ "links": [{ "relation": "verifies", "target": "PV-00000000", "reviewed_by": "@me" }] }),
            serde_json::json!({ "links": [{ "relation": "verifies", "target": "PV-00000000", "reviewed_at": "2026-12-30" }] }),
            serde_json::json!({ "links": [{ "relation": "verifies", "target": "PV-00000000", "target_hash": "sha256:abc" }] }),
            serde_json::json!({ "links.reviewed_by": "@me" }),
            serde_json::json!({ "links[0].target_hash": "sha256:abc" }),
        ] {
            assert!(
                guard.check_patch(&patch).is_err(),
                "expected reject: {patch}"
            );
        }
    }

    #[test]
    fn respects_custom_forbidden_fields_and_allows_safe_patches() {
        let cfg = McpConfig {
            forbidden_fields: vec![
                "review.reviewed_hash".to_owned(),
                "authorship.origin_author".to_owned(),
                "ext.security".to_owned(),
            ],
            ..McpConfig::default()
        };
        let guard = ForbiddenFieldGuard::from_config(&cfg);

        assert!(
            guard
                .check_patch(&serde_json::json!({ "authorship": { "origin_author": "@spoof" } }))
                .is_err()
        );
        assert!(
            guard
                .check_patch(&serde_json::json!({ "ext": { "security": { "tier": "high" } } }))
                .is_err()
        );
        // Core ratification fields remain protected even when omitted from config.
        assert!(
            guard
                .check_patch(&serde_json::json!({ "review": { "ratified_by": "@spoof" } }))
                .is_err()
        );

        assert!(
            guard
                .check_patch(&serde_json::json!({
                    "title": "Updated Title",
                    "statement": "Updated normative statement.",
                    "rationale": "Clarifies scope.",
                    "tags": ["safe"],
                    "ext": { "hardware": { "envelope": "bounded" } }
                }))
                .is_ok()
        );
    }

    #[test]
    fn agent_item_status_allows_only_draft_and_proposed() {
        let draft: AgentItemStatus =
            serde_json::from_value(serde_json::json!("draft")).expect("draft allowed");
        assert_eq!(draft.into_item_status(), ItemStatus::Draft);
        assert_eq!(draft.as_str(), "draft");

        let proposed: AgentItemStatus =
            serde_json::from_value(serde_json::json!("proposed")).expect("proposed allowed");
        assert_eq!(proposed.into_item_status(), ItemStatus::Proposed);
        assert_eq!(proposed.as_str(), "proposed");
        assert_eq!(AgentItemStatus::default(), AgentItemStatus::Proposed);

        for forbidden in ["active", "deprecated", "split", "merged", "retired"] {
            assert!(
                serde_json::from_value::<AgentItemStatus>(serde_json::json!(forbidden)).is_err(),
                "status '{forbidden}' must be rejected for item creation"
            );
        }
    }

    #[test]
    fn provenance_validation_checks_required_fields_and_sha256_format() {
        let valid_hash = format!("sha256:{}", "a".repeat(64));
        assert!(is_valid_source_hash(&valid_hash));
        assert!(!is_valid_source_hash("sha256:abc"));
        assert!(!is_valid_source_hash(&format!("sha256:{}", "A".repeat(64))));
        assert!(!is_valid_source_hash(&"a".repeat(64)));
        assert!(!is_valid_source_hash(&format!(
            "sha256:{}g",
            "a".repeat(63)
        )));

        let ok = vec![
            Provenance {
                source_type: "legacy_html".to_owned(),
                source_ref: "docs/spec.html".to_owned(),
                source_hash: Some(valid_hash.clone()),
                excerpt_locator: Some("§01 / Table 1".to_owned()),
                captured_at: Some("2026-12-30".to_owned()),
            },
            Provenance {
                source_type: "adr".to_owned(),
                source_ref: "ADR-0001".to_owned(),
                source_hash: None,
                excerpt_locator: None,
                captured_at: None,
            },
        ];
        assert!(validate_provenance_entries(&ok).is_ok());

        for bad in [
            Provenance {
                source_type: "   ".to_owned(),
                source_ref: "docs/spec.html".to_owned(),
                source_hash: None,
                excerpt_locator: None,
                captured_at: None,
            },
            Provenance {
                source_type: "legacy_html".to_owned(),
                source_ref: String::new(),
                source_hash: None,
                excerpt_locator: None,
                captured_at: None,
            },
            Provenance {
                source_type: "legacy_html".to_owned(),
                source_ref: "docs/spec.html".to_owned(),
                source_hash: Some("sha256:DEAD".to_owned()),
                excerpt_locator: None,
                captured_at: None,
            },
        ] {
            assert!(
                validate_provenance_entries(&[bad]).is_err(),
                "expected provenance entry to fail validation"
            );
        }
    }
}
