//! Pure, validated document scaffolding helpers shared by CLI and MCP write tools.
//!
//! Computes all file updates required to add a new document to a workspace
//! (`doctree.toml`, `<doc>/doc.toml`, `<doc>/outline.toml`, and `<doc>/items/`)
//! without touching disk, preserving comments, schema directives, `[mcp]`,
//! `[validation]`, and existing documents/relations verbatim.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, DocConfig, DocumentProfile, LinkRelationRule,
    WorkspaceConfig,
};
use crate::error::DoctreeError;
use crate::format::{format_basic_string, format_key};
use crate::hash::normalize_line_endings;
use crate::id::validate_prefix;
use crate::schema::OUTLINE_SCHEMA_FILE;
use crate::workspace::{ITEMS_DIR_NAME, OUTLINE_FILE_NAME, load_outline_from_str};

static SLUG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").expect("valid slug regex"));

/// Input parameters for scaffolding a new document in an existing workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDocumentRequest {
    /// Unique lowercase document slug matching `^[a-z0-9][a-z0-9_-]{0,63}$`.
    pub slug: String,
    /// Permanent neutral ID prefix matching `^[A-Z][A-Z0-9]{1,5}$` (unique across workspace).
    pub prefix: String,
    /// Optional human-readable document title (defaults to title-cased `slug`).
    pub title: Option<String>,
    /// Optional authoring and validation profile.
    pub profile: Option<DocumentProfile>,
    /// Optional workspace-relative document directory (defaults to `docs/<slug>`).
    pub path: Option<String>,
}

/// Validated, in-memory artifacts to write when adding a new document to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentScaffoldPlan {
    /// Validated document slug.
    pub slug: String,
    /// Validated uppercase ID prefix.
    pub prefix: String,
    /// Resolved human-readable document title.
    pub title: String,
    /// Optional resolved document profile.
    pub profile: Option<DocumentProfile>,
    /// Normalized workspace-relative POSIX path to the document directory (e.g., `docs/vision`).
    pub rel_path: String,
    /// Updated `doctree.toml` contents preserving existing comments, schema directive, and tables.
    pub updated_config_toml: String,
    /// Generated `<rel_path>/doc.toml` contents.
    pub doc_toml: String,
    /// Generated `<rel_path>/outline.toml` contents (with relative `#:schema` and `nodes = []`).
    pub outline_toml: String,
    /// Workspace-relative POSIX path to `doc.toml`.
    pub doc_toml_path: String,
    /// Workspace-relative POSIX path to `outline.toml`.
    pub outline_toml_path: String,
    /// Workspace-relative POSIX path to `items/`.
    pub items_dir_path: String,
    /// Relation names newly added to `[links.relations]` from profile defaults.
    pub added_relations: Vec<String>,
}

/// Validates a document slug against `^[a-z0-9][a-z0-9_-]{0,63}$`.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidConfig`] if `slug` is empty, too long, or
/// contains characters outside lowercase ASCII letters, digits, `-`, and `_`.
pub fn validate_document_slug(slug: &str) -> Result<(), DoctreeError> {
    if SLUG_RE.is_match(slug) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidConfig {
            message: format!(
                "invalid document slug '{slug}': expected 1-64 characters matching ^[a-z0-9][a-z0-9_-]*$"
            ),
        })
    }
}

/// Validates and normalizes a workspace-relative document directory path.
///
/// Rejects empty paths, null bytes, absolute paths, Windows drive prefixes,
/// parent-directory (`..`) traversal segments, and reserved workspace metadata
/// directories (`.git`, `.doctree`, `.worktrees`, `.cache`).
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidConfig`] if `raw` fails any safety check.
pub fn normalize_relative_doc_path(raw: &str) -> Result<String, DoctreeError> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(DoctreeError::InvalidConfig {
            message: "document path must not be empty".to_owned(),
        });
    }
    if raw.contains('\0') {
        return Err(DoctreeError::InvalidConfig {
            message: format!("invalid document path '{raw}': null bytes are not allowed"),
        });
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(DoctreeError::InvalidConfig {
            message: format!("invalid document path '{raw}': absolute paths are not allowed"),
        });
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(DoctreeError::InvalidConfig {
            message: format!(
                "invalid document path '{raw}': Windows drive prefixes are not allowed"
            ),
        });
    }

    let replaced = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(DoctreeError::InvalidConfig {
                message: format!(
                    "invalid document path '{raw}': parent directory traversal ('..') is not allowed"
                ),
            });
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(DoctreeError::InvalidConfig {
            message: format!("invalid document path '{raw}': path resolves to workspace root"),
        });
    }
    if matches!(parts[0], ".git" | ".doctree" | ".worktrees" | ".cache") {
        return Err(DoctreeError::InvalidConfig {
            message: format!(
                "invalid document path '{raw}': reserved directory '{}' is not allowed",
                parts[0]
            ),
        });
    }
    Ok(parts.join("/"))
}

/// Converts a kebab-case or `snake_case` slug into a title-cased display name.
#[must_use]
pub fn title_case_slug(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut s = first.to_uppercase().collect::<String>();
                    s.push_str(chars.as_str());
                    s
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Validates `request` against `raw_config_toml` and computes all files needed to
/// scaffold the new document without performing any disk I/O.
///
/// Guarantees:
/// - `slug` matches `^[a-z0-9][a-z0-9_-]{0,63}$` and is not already configured in `[documents]`.
/// - `prefix` matches `^[A-Z][A-Z0-9]{1,5}$` and is unique across all configured documents.
/// - `rel_path` is a safe workspace-relative POSIX path (rejecting empty paths, null bytes,
///   absolute paths, Windows drive prefixes, `..` traversal, and reserved directories) and
///   does not collide with an existing document path.
/// - Appends `[documents.<slug>]` and only profile-suggested `[links.relations.<name>]`
///   entries that are not already defined in `[links.relations]`.
/// - Leaves `[mcp]`, `[validation]`, existing `[documents.*]`, existing `[links.relations.*]`,
///   comments, and leading `#:schema` directives untouched.
/// - Emits valid `doc.toml` and `outline.toml` (with computed relative `#:schema` directive
///   and explicit `nodes = []`) and re-validates all generated TOML in memory.
///
/// # Errors
///
/// Returns [`DoctreeError`] if the existing config is invalid, any request field
/// fails validation or uniqueness checks, or the updated TOML fails re-parsing.
pub fn plan_document_scaffold(
    raw_config_toml: &str,
    request: &NewDocumentRequest,
) -> Result<DocumentScaffoldPlan, DoctreeError> {
    let config = WorkspaceConfig::from_toml_str(raw_config_toml, CONFIG_FILE_NAME)?;

    validate_document_slug(&request.slug)?;
    validate_prefix(&request.prefix)?;

    if config.documents.contains_key(&request.slug) {
        return Err(DoctreeError::InvalidConfig {
            message: format!("document '{}' already exists in doctree.toml", request.slug),
        });
    }

    for (existing_slug, entry) in &config.documents {
        if entry.prefix == request.prefix {
            return Err(DoctreeError::InvalidConfig {
                message: format!(
                    "prefix '{}' is already used by document '{existing_slug}'",
                    request.prefix
                ),
            });
        }
    }

    let raw_path = request
        .path
        .clone()
        .unwrap_or_else(|| format!("docs/{}", request.slug));
    let rel_path = normalize_relative_doc_path(&raw_path)?;

    for (existing_slug, entry) in &config.documents {
        let existing_norm = normalize_relative_doc_path(&entry.path)
            .unwrap_or_else(|_| entry.path.replace('\\', "/").trim_matches('/').to_owned());
        if existing_norm == rel_path {
            return Err(DoctreeError::InvalidConfig {
                message: format!(
                    "document path '{rel_path}' is already used by document '{existing_slug}'"
                ),
            });
        }
    }

    let title = match &request.title {
        Some(raw_title) => {
            let trimmed = raw_title.trim();
            if trimmed.is_empty() {
                return Err(DoctreeError::InvalidConfig {
                    message: "document title must not be empty".to_owned(),
                });
            }
            trimmed.to_owned()
        }
        None => title_case_slug(&request.slug),
    };

    let new_relations = collect_missing_profile_relations(&config, request.profile);
    let added_relations: Vec<String> = new_relations.keys().cloned().collect();

    let updated_config_toml = build_updated_config_toml(
        raw_config_toml,
        &request.slug,
        &rel_path,
        &request.prefix,
        request.profile,
        &new_relations,
    );

    // Re-parse and semantically validate the updated doctree.toml to guarantee
    // compatibility with strict serde rules (e.g., reject inline-table conflicts).
    let updated_config = WorkspaceConfig::from_toml_str(&updated_config_toml, CONFIG_FILE_NAME)?;
    debug_assert_eq!(updated_config.mcp, config.mcp);
    debug_assert_eq!(updated_config.validation, config.validation);

    let doc_toml_path = format!("{rel_path}/{DOC_CONFIG_FILE_NAME}");
    let outline_toml_path = format!("{rel_path}/{OUTLINE_FILE_NAME}");
    let items_dir_path = format!("{rel_path}/{ITEMS_DIR_NAME}");

    let doc_toml = build_doc_toml(&request.prefix, request.profile);
    DocConfig::from_toml_str(&doc_toml, Path::new(&doc_toml_path))?;

    let schema_directive = relative_schema_directive(&rel_path, OUTLINE_SCHEMA_FILE);
    let outline_toml = build_empty_outline_toml(
        &schema_directive,
        &config.project.schema_version,
        &request.slug,
        &title,
    );
    load_outline_from_str(Path::new(&outline_toml_path), &outline_toml)?;

    Ok(DocumentScaffoldPlan {
        slug: request.slug.clone(),
        prefix: request.prefix.clone(),
        title,
        profile: request.profile,
        rel_path,
        updated_config_toml,
        doc_toml,
        outline_toml,
        doc_toml_path,
        outline_toml_path,
        items_dir_path,
        added_relations,
    })
}

fn collect_missing_profile_relations(
    config: &WorkspaceConfig,
    profile: Option<DocumentProfile>,
) -> BTreeMap<String, LinkRelationRule> {
    let Some(profile) = profile else {
        return BTreeMap::new();
    };
    profile
        .defaults()
        .suggested_relations
        .into_iter()
        .filter(|(name, _)| !config.links.relations.contains_key(name))
        .collect()
}

fn build_updated_config_toml(
    raw_config_toml: &str,
    slug: &str,
    rel_path: &str,
    prefix: &str,
    profile: Option<DocumentProfile>,
    new_relations: &BTreeMap<String, LinkRelationRule>,
) -> String {
    let mut out = normalize_line_endings(raw_config_toml);
    if !out.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.ends_with("\n\n") {
            out.push('\n');
        }
    }

    let _ = writeln!(out, "[documents.{}]", format_key(slug));
    let _ = writeln!(out, "path = {}", format_basic_string(rel_path));
    let _ = writeln!(out, "prefix = {}", format_basic_string(prefix));
    if let Some(p) = profile {
        let _ = writeln!(out, "profile = {}", format_basic_string(p.as_str()));
    }

    for (rel_name, rule) in new_relations {
        out.push('\n');
        write_link_relation_toml(&mut out, rel_name, rule);
    }

    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
    out
}

fn write_link_relation_toml(out: &mut String, rel_name: &str, rule: &LinkRelationRule) {
    let _ = writeln!(out, "[links.relations.{}]", format_key(rel_name));
    if let Some(inverse) = &rule.inverse {
        let _ = writeln!(out, "inverse = {}", format_basic_string(inverse));
    }
    let _ = writeln!(out, "acyclic = {}", rule.acyclic);
    let _ = writeln!(out, "propagate_suspect = {}", rule.propagate_suspect);
    if !rule.allowed_from.is_empty() {
        let kinds: Vec<String> = rule
            .allowed_from
            .iter()
            .map(|k| format_basic_string(k.as_str()))
            .collect();
        let _ = writeln!(out, "allowed_from = [{}]", kinds.join(", "));
    }
    if !rule.allowed_to.is_empty() {
        let kinds: Vec<String> = rule
            .allowed_to
            .iter()
            .map(|k| format_basic_string(k.as_str()))
            .collect();
        let _ = writeln!(out, "allowed_to = [{}]", kinds.join(", "));
    }
}

fn build_doc_toml(prefix: &str, profile: Option<DocumentProfile>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "prefix = {}", format_basic_string(prefix));
    if let Some(p) = profile {
        let _ = writeln!(out, "profile = {}", format_basic_string(p.as_str()));
    }
    out
}

fn build_empty_outline_toml(
    schema_directive: &str,
    schema_version: &str,
    slug: &str,
    title: &str,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{schema_directive}");
    let _ = writeln!(
        out,
        "schema_version = {}",
        format_basic_string(schema_version)
    );
    let _ = writeln!(out, "doc = {}", format_basic_string(slug));
    let _ = writeln!(out, "title = {}", format_basic_string(title));
    out.push_str("nodes = []\n");
    out
}

fn relative_schema_directive(doc_rel_path: &str, schema_file: &str) -> String {
    let depth = doc_rel_path.split('/').filter(|s| !s.is_empty()).count();
    let mut prefix = String::new();
    for _ in 0..depth {
        prefix.push_str("../");
    }
    format!("#:schema {prefix}.doctree/schemas/{schema_file}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_CONFIG: &str = r#"#:schema .doctree/schemas/config.v1.schema.json
# Workspace config comment preserved

[project]
name = "demo"
schema_version = "1.0"

[documents.vision]
path = "docs/vision"
prefix = "PV"

[links.relations.justified_by]
inverse = "justifies"
acyclic = true
propagate_suspect = true

[mcp]
read_only = true
forbidden_fields = ["review.reviewed_hash", "review.ratified_by", "review.ratified_at"]

[validation]
reject_orphans = true
reject_cycles = true
require_verification_for = ["invariant"]
forbid_links_to_tombstones = true
"#;

    #[test]
    fn plans_profiled_document_and_preserves_existing_sections() {
        let req = NewDocumentRequest {
            slug: "architecture".to_owned(),
            prefix: "ARCH".to_owned(),
            title: Some("System \"Architecture\"".to_owned()),
            profile: Some(DocumentProfile::Architecture),
            path: Some("spec/architecture".to_owned()),
        };

        let plan = plan_document_scaffold(BASE_CONFIG, &req).expect("plan should succeed");
        assert_eq!(plan.rel_path, "spec/architecture");
        assert_eq!(plan.doc_toml_path, "spec/architecture/doc.toml");
        assert_eq!(plan.outline_toml_path, "spec/architecture/outline.toml");
        assert_eq!(plan.items_dir_path, "spec/architecture/items");
        assert!(!plan.added_relations.contains(&"justified_by".to_owned()));
        assert!(plan.added_relations.contains(&"verified_by".to_owned()));
        assert!(plan.added_relations.contains(&"verifies".to_owned()));
        assert!(plan.added_relations.contains(&"refines".to_owned()));
        assert!(plan.added_relations.contains(&"justifies".to_owned()));

        assert!(
            plan.updated_config_toml
                .starts_with("#:schema .doctree/schemas/config.v1.schema.json\n")
        );
        assert!(
            plan.updated_config_toml
                .contains("# Workspace config comment preserved")
        );
        assert!(
            plan.updated_config_toml
                .contains("[documents.architecture]")
        );
        assert!(
            plan.updated_config_toml
                .contains("profile = \"architecture\"")
        );
        assert!(plan.updated_config_toml.contains("read_only = true"));

        let parsed_before = WorkspaceConfig::from_toml_str(BASE_CONFIG, "doctree.toml").unwrap();
        let parsed_after =
            WorkspaceConfig::from_toml_str(&plan.updated_config_toml, "doctree.toml").unwrap();
        assert_eq!(parsed_after.mcp, parsed_before.mcp);
        assert_eq!(parsed_after.validation, parsed_before.validation);
        assert_eq!(
            parsed_after.documents.get("vision"),
            parsed_before.documents.get("vision")
        );
        assert_eq!(
            parsed_after.links.relations.get("justified_by"),
            parsed_before.links.relations.get("justified_by")
        );

        assert_eq!(
            plan.doc_toml,
            "prefix = \"ARCH\"\nprofile = \"architecture\"\n"
        );
        assert!(
            plan.outline_toml
                .starts_with("#:schema ../../.doctree/schemas/outline.v1.schema.json\n")
        );
        assert!(plan.outline_toml.contains("nodes = []\n"));
        assert!(
            plan.outline_toml
                .contains("title = \"System \\\"Architecture\\\"\"")
        );
    }

    #[test]
    fn default_path_title_and_custom_profile_work() {
        let req = NewDocumentRequest {
            slug: "api-notes".to_owned(),
            prefix: "AN".to_owned(),
            title: None,
            profile: Some(DocumentProfile::Custom),
            path: None,
        };
        let plan = plan_document_scaffold(BASE_CONFIG, &req).expect("plan should succeed");
        assert_eq!(plan.title, "Api Notes");
        assert_eq!(plan.rel_path, "docs/api-notes");
        assert_eq!(plan.added_relations, Vec::<String>::new());
        assert_eq!(plan.doc_toml, "prefix = \"AN\"\nprofile = \"custom\"\n");
    }

    #[test]
    fn rejects_invalid_slug_prefix_duplicate_and_unsafe_paths() {
        let cases = vec![
            NewDocumentRequest {
                slug: "vision".to_owned(),
                prefix: "VX".to_owned(),
                title: None,
                profile: None,
                path: None,
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "PV".to_owned(),
                title: None,
                profile: None,
                path: None,
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "bad".to_owned(),
                title: None,
                profile: None,
                path: None,
            },
            NewDocumentRequest {
                slug: "../escape".to_owned(),
                prefix: "ES".to_owned(),
                title: None,
                profile: None,
                path: None,
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some("../escape".to_owned()),
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some("/abs/path".to_owned()),
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some("C:\\windows\\doc".to_owned()),
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some("docs/bad\0path".to_owned()),
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some(".git/hooks".to_owned()),
            },
            NewDocumentRequest {
                slug: "other".to_owned(),
                prefix: "OT".to_owned(),
                title: None,
                profile: None,
                path: Some("docs/vision".to_owned()),
            },
        ];

        for req in cases {
            assert!(
                plan_document_scaffold(BASE_CONFIG, &req).is_err(),
                "expected error for request: {req:?}"
            );
        }
    }
}
