//! Workspace configuration (`doctree.toml`), discovery precedence, and `doc.toml` inheritance.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::DoctreeError;
use crate::id::{DEFAULT_ID_LENGTH, validate_id_length, validate_prefix, validate_shard_depth};
use crate::model::ItemKind;

/// Canonical workspace configuration filename.
pub const CONFIG_FILE_NAME: &str = "doctree.toml";

/// Canonical per-document override filename.
pub const DOC_CONFIG_FILE_NAME: &str = "doc.toml";

/// Environment variable overriding the path to `doctree.toml`.
pub const ENV_CONFIG: &str = "DOCTREE_CONFIG";

/// Environment variable overriding the workspace root directory.
pub const ENV_ROOT: &str = "DOCTREE_ROOT";

const fn default_true() -> bool {
    true
}

const fn default_id_length() -> usize {
    DEFAULT_ID_LENGTH
}

const fn default_shard_depth() -> usize {
    2
}

const fn default_max_response_bytes() -> usize {
    65_536
}

fn default_normative_fields() -> Vec<String> {
    vec![
        "kind".to_owned(),
        "title".to_owned(),
        "statement".to_owned(),
        "normative_notes".to_owned(),
    ]
}

fn default_sqlite_path() -> String {
    ".cache/doctree.db".to_owned()
}

fn default_worktree_root() -> String {
    ".worktrees".to_owned()
}

fn default_branch_prefix() -> String {
    "doctree-agent/".to_owned()
}

fn default_forbidden_fields() -> Vec<String> {
    vec![
        "review.reviewed_hash".to_owned(),
        "review.ratified_by".to_owned(),
        "review.ratified_at".to_owned(),
    ]
}

fn default_render_targets() -> Vec<RenderTarget> {
    vec![RenderTarget::Markdown, RenderTarget::Html]
}

fn default_output_dir() -> String {
    "generated".to_owned()
}

/// Top-level workspace configuration loaded from `doctree.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    /// Project identity and schema version.
    pub project: ProjectConfig,
    /// Permanent identifier strategy and length.
    #[serde(default)]
    pub id: IdConfig,
    /// Sharding and formatting options.
    #[serde(default)]
    pub storage: StorageConfig,
    /// Normative hashing policy.
    #[serde(default)]
    pub hash: HashConfig,
    /// Configured documents keyed by slug.
    #[serde(default)]
    pub documents: BTreeMap<String, DocumentEntry>,
    /// Link relation definitions and constraints.
    #[serde(default)]
    pub links: LinksConfig,
    /// Registered domain extension schemas keyed by namespace.
    #[serde(default)]
    pub extensions: BTreeMap<String, ExtensionConfig>,
    /// Read-model database configuration.
    #[serde(default)]
    pub database: DatabaseConfig,
    /// MCP server isolation and policy configuration.
    #[serde(default)]
    pub mcp: McpConfig,
    /// Document rendering configuration.
    #[serde(default)]
    pub render: RenderConfig,
    /// Validation policy toggles.
    #[serde(default)]
    pub validation: ValidationConfig,
    /// Optional Phase 4 multi-repo federation sources.
    #[serde(default)]
    pub workspace: WorkspaceFederationConfig,
}

impl WorkspaceConfig {
    /// Parses and semantically validates `doctree.toml` content.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::TomlParse`] for syntax or unknown-field errors, or
    /// validation errors for invalid ID length, shard depth, or document prefixes.
    pub fn from_toml_str(content: &str, path: impl AsRef<Path>) -> Result<Self, DoctreeError> {
        let config: Self = toml::from_str(content).map_err(|source| DoctreeError::TomlParse {
            path: path.as_ref().to_path_buf(),
            source,
        })?;
        config.validate()?;
        Ok(config)
    }

    /// Loads, parses, and validates `doctree.toml` from disk.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::Io`], [`DoctreeError::TomlParse`], or semantic validation errors.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, DoctreeError> {
        let path = path.as_ref();
        let content = std::fs::read_to_string(path).map_err(|source| DoctreeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&content, path)
    }

    /// Performs semantic checks on parsed configuration values.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError`] if ID length, shard depth, document prefixes, or
    /// extension configuration are invalid.
    pub fn validate(&self) -> Result<(), DoctreeError> {
        validate_id_length(self.id.length)?;
        validate_shard_depth(self.storage.shard_depth)?;
        for (slug, entry) in &self.documents {
            validate_prefix(&entry.prefix)?;
            if slug.trim().is_empty() {
                return Err(DoctreeError::InvalidConfig {
                    message: "document slug cannot be empty".to_owned(),
                });
            }
            if entry.path.trim().is_empty() {
                return Err(DoctreeError::InvalidConfig {
                    message: format!("document '{slug}' has an empty path"),
                });
            }
        }
        for (domain, ext) in &self.extensions {
            if domain.trim().is_empty() {
                return Err(DoctreeError::InvalidConfig {
                    message: "extension domain name cannot be empty".to_owned(),
                });
            }
            if ext.schema.trim().is_empty() {
                return Err(DoctreeError::InvalidConfig {
                    message: format!("extension '{domain}' has an empty schema path"),
                });
            }
        }
        Ok(())
    }

    /// Merges workspace defaults with an optional per-document `doc.toml` override.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::DocumentNotFound`] if `slug` is missing, or
    /// [`DoctreeError::InvalidPrefix`] if an overridden prefix is invalid.
    pub fn effective_doc_config(
        &self,
        slug: &str,
        doc_override: Option<&DocConfig>,
    ) -> Result<EffectiveDocConfig, DoctreeError> {
        let entry = self
            .documents
            .get(slug)
            .ok_or_else(|| DoctreeError::DocumentNotFound {
                slug: slug.to_owned(),
            })?;

        let prefix = doc_override
            .and_then(|d| d.prefix.as_deref())
            .unwrap_or(&entry.prefix);
        validate_prefix(prefix)?;

        let profile = doc_override.and_then(|d| d.profile).or(entry.profile);
        let profile_defaults = profile
            .filter(|p| *p != DocumentProfile::Custom)
            .map(DocumentProfile::defaults);

        let allowed_kinds = doc_override
            .and_then(|d| d.allowed_kinds.clone())
            .or_else(|| {
                profile_defaults
                    .as_ref()
                    .and_then(|d| d.allowed_kinds.clone())
            });
        let require_verification_for = doc_override
            .and_then(|d| d.require_verification_for.clone())
            .or_else(|| {
                profile_defaults
                    .as_ref()
                    .and_then(|d| d.require_verification_for.clone())
            })
            .unwrap_or_else(|| self.validation.require_verification_for.clone());
        let required_links = doc_override
            .and_then(|d| d.required_links.clone())
            .unwrap_or_default();

        let mut render = self.render.clone();
        if let Some(render_override) = doc_override.and_then(|d| d.render.as_ref()) {
            if let Some(targets) = &render_override.targets {
                render.targets.clone_from(targets);
            }
            if let Some(output_dir) = &render_override.output_dir {
                render.output_dir.clone_from(output_dir);
            }
            for (name, path) in &render_override.templates {
                render.templates.insert(name.clone(), path.clone());
            }
        }

        Ok(EffectiveDocConfig {
            slug: slug.to_owned(),
            path: entry.path.clone(),
            prefix: prefix.to_owned(),
            profile,
            allowed_kinds,
            require_verification_for,
            required_links,
            render,
        })
    }
}

/// `[project]` metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    /// Human-readable workspace name.
    pub name: String,
    /// Config schema version (e.g., `"1.0"`).
    pub schema_version: String,
}

/// `[id]` generation and validation settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdConfig {
    /// ID generation strategy.
    #[serde(default)]
    pub strategy: IdStrategy,
    /// Suffix length for Crockford Base32 IDs (`6..=12`).
    #[serde(default = "default_id_length")]
    pub length: usize,
}

impl Default for IdConfig {
    fn default() -> Self {
        Self {
            strategy: IdStrategy::default(),
            length: default_id_length(),
        }
    }
}

/// Supported ID generation strategies.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IdStrategy {
    /// Random Crockford Base32 suffix (default).
    #[default]
    CrockfordBase32,
    /// Reserved for ULID strategy.
    Ulid,
    /// Reserved for monotonic integer strategy.
    Monotonic,
}

/// `[storage]` layout and formatting settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    /// Prefix shard depth (`0`, `2`, or `3`).
    #[serde(default = "default_shard_depth")]
    pub shard_depth: usize,
    /// Whether write commands canonically format output TOML.
    #[serde(default = "default_true")]
    pub format_on_write: bool,
    /// Required line ending style.
    #[serde(default)]
    pub line_endings: LineEndings,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            shard_depth: default_shard_depth(),
            format_on_write: default_true(),
            line_endings: LineEndings::default(),
        }
    }
}

/// Supported line ending policies.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum LineEndings {
    /// Unix LF (`\n`).
    #[default]
    Lf,
}

/// `[hash]` canonical normative hashing settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HashConfig {
    /// Digest algorithm.
    #[serde(default)]
    pub algorithm: HashAlgorithm,
    /// Core fields included in the normative hash.
    #[serde(default = "default_normative_fields")]
    pub normative_fields: Vec<String>,
    /// Unicode normalization form applied before hashing.
    #[serde(default)]
    pub unicode_normalization: UnicodeNormalization,
}

impl Default for HashConfig {
    fn default() -> Self {
        Self {
            algorithm: HashAlgorithm::default(),
            normative_fields: default_normative_fields(),
            unicode_normalization: UnicodeNormalization::default(),
        }
    }
}

/// Supported hash algorithms.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum HashAlgorithm {
    /// SHA-256.
    #[default]
    Sha256,
}

/// Supported Unicode normalization forms.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub enum UnicodeNormalization {
    /// Unicode NFKC normalization.
    #[default]
    #[serde(rename = "NFKC")]
    Nfkc,
}

/// Authoring and validation profile for a document.
///
/// Profiles configure default `allowed_kinds`, per-document verification
/// coverage (`require_verification_for`), and suggested link relations without
/// changing the 10 core [`ItemKind`] variants.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DocumentProfile {
    /// Softer, directional vision and strategy authoring style.
    Vision,
    /// Crisp, testable EARS requirements and verification specification style.
    Requirements,
    /// System design, decisions, constraints, and architectural invariants.
    Architecture,
    /// Unrestricted custom profile inheriting workspace defaults verbatim.
    Custom,
}

/// Default authoring, validation, and link-relation guidance for a [`DocumentProfile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDefaults {
    /// Short human-readable summary of the profile's authoring style.
    pub description: &'static str,
    /// Default allowed item kinds (`None` means unrestricted).
    pub allowed_kinds: Option<Vec<ItemKind>>,
    /// Default item kinds requiring verification links (`None` means inherit workspace defaults).
    pub require_verification_for: Option<Vec<ItemKind>>,
    /// Suggested link relations keyed by relation name.
    pub suggested_relations: BTreeMap<String, LinkRelationRule>,
}

fn build_suggested_relations(
    include_verification: bool,
    include_traceability: bool,
) -> BTreeMap<String, LinkRelationRule> {
    let mut relations = BTreeMap::new();
    if include_traceability {
        relations.insert(
            "refines".to_owned(),
            LinkRelationRule {
                inverse: Some("refined_by".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
        relations.insert(
            "refined_by".to_owned(),
            LinkRelationRule {
                inverse: Some("refines".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
        relations.insert(
            "derives_from".to_owned(),
            LinkRelationRule {
                inverse: Some("derived_by".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
        relations.insert(
            "derived_by".to_owned(),
            LinkRelationRule {
                inverse: Some("derives_from".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
        relations.insert(
            "justified_by".to_owned(),
            LinkRelationRule {
                inverse: Some("justifies".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
        relations.insert(
            "justifies".to_owned(),
            LinkRelationRule {
                inverse: Some("justified_by".to_owned()),
                acyclic: true,
                propagate_suspect: true,
                allowed_from: Vec::new(),
                allowed_to: Vec::new(),
            },
        );
    }
    if include_verification {
        relations.insert(
            "verified_by".to_owned(),
            LinkRelationRule {
                inverse: Some("verifies".to_owned()),
                acyclic: false,
                propagate_suspect: true,
                allowed_from: vec![ItemKind::Invariant, ItemKind::Requirement],
                allowed_to: vec![ItemKind::Verification],
            },
        );
        relations.insert(
            "verifies".to_owned(),
            LinkRelationRule {
                inverse: Some("verified_by".to_owned()),
                acyclic: false,
                propagate_suspect: true,
                allowed_from: vec![ItemKind::Verification],
                allowed_to: vec![ItemKind::Invariant, ItemKind::Requirement],
            },
        );
    }
    relations
}

impl DocumentProfile {
    /// Canonical lowercase string form used in TOML, JSON, CLI, and MCP.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vision => "vision",
            Self::Requirements => "requirements",
            Self::Architecture => "architecture",
            Self::Custom => "custom",
        }
    }

    /// Returns the default authoring, validation, and link-relation settings for this profile.
    #[must_use]
    pub fn defaults(self) -> ProfileDefaults {
        match self {
            Self::Vision => ProfileDefaults {
                description: "Softer, directional vision and strategy authoring style",
                allowed_kinds: Some(vec![
                    ItemKind::Problem,
                    ItemKind::Goal,
                    ItemKind::Principle,
                    ItemKind::Constraint,
                    ItemKind::Rationale,
                    ItemKind::Decision,
                    ItemKind::Note,
                ]),
                require_verification_for: Some(Vec::new()),
                suggested_relations: build_suggested_relations(false, true),
            },
            Self::Requirements => ProfileDefaults {
                description: "Crisp, testable EARS requirements and verification specification style",
                allowed_kinds: Some(vec![
                    ItemKind::Requirement,
                    ItemKind::Invariant,
                    ItemKind::Constraint,
                    ItemKind::Verification,
                    ItemKind::Rationale,
                    ItemKind::Note,
                ]),
                require_verification_for: Some(vec![ItemKind::Invariant, ItemKind::Requirement]),
                suggested_relations: build_suggested_relations(true, true),
            },
            Self::Architecture => ProfileDefaults {
                description: "System design, decisions, constraints, and architectural invariants",
                allowed_kinds: Some(vec![
                    ItemKind::Problem,
                    ItemKind::Goal,
                    ItemKind::Principle,
                    ItemKind::Invariant,
                    ItemKind::Requirement,
                    ItemKind::Constraint,
                    ItemKind::Rationale,
                    ItemKind::Decision,
                    ItemKind::Verification,
                    ItemKind::Note,
                ]),
                require_verification_for: Some(vec![ItemKind::Invariant]),
                suggested_relations: build_suggested_relations(true, true),
            },
            Self::Custom => ProfileDefaults {
                description: "Unrestricted custom profile inheriting workspace defaults verbatim",
                allowed_kinds: None,
                require_verification_for: None,
                suggested_relations: BTreeMap::new(),
            },
        }
    }
}

impl fmt::Display for DocumentProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DocumentProfile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "vision" => Ok(Self::Vision),
            "requirements" => Ok(Self::Requirements),
            "architecture" => Ok(Self::Architecture),
            "custom" => Ok(Self::Custom),
            other => Err(format!(
                "unknown document profile '{other}' (expected one of: vision, requirements, architecture, custom)"
            )),
        }
    }
}

/// Entry under `[documents.<slug>]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentEntry {
    /// Workspace-relative path to the document directory.
    pub path: String,
    /// Permanent neutral ID prefix matching `^[A-Z][A-Z0-9]{1,5}$`.
    pub prefix: String,
    /// Optional document authoring and validation profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<DocumentProfile>,
}

/// `[links]` relation registry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinksConfig {
    /// Relation definitions keyed by relation name.
    #[serde(default)]
    pub relations: BTreeMap<String, LinkRelationRule>,
}

/// Governance rule for a named link relation (`[links.relations.<name>]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkRelationRule {
    /// Optional inverse relation name (e.g., `"verifies"` for `"verified_by"`).
    #[serde(default)]
    pub inverse: Option<String>,
    /// Whether cycles in this relation are forbidden.
    #[serde(default)]
    pub acyclic: bool,
    /// Whether target hash drift flags links of this relation as suspect.
    #[serde(default = "default_true")]
    pub propagate_suspect: bool,
    /// Allowed source item kinds (empty means any kind).
    #[serde(default)]
    pub allowed_from: Vec<ItemKind>,
    /// Allowed target item kinds (empty means any kind).
    #[serde(default)]
    pub allowed_to: Vec<ItemKind>,
}

impl Default for LinkRelationRule {
    fn default() -> Self {
        Self {
            inverse: None,
            acyclic: false,
            propagate_suspect: default_true(),
            allowed_from: Vec::new(),
            allowed_to: Vec::new(),
        }
    }
}

/// Registered extension namespace (`[extensions.<domain>]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionConfig {
    /// Workspace-relative path to the domain JSON Schema.
    pub schema: String,
    /// Dotted field paths inside this extension included in the normative hash.
    #[serde(default)]
    pub normative_fields: Vec<String>,
}

/// `[database]` transient read-model configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    /// Storage backend implementation.
    #[serde(default)]
    pub backend: DatabaseBackend,
    /// Workspace-relative path to the disposable SQLite database file.
    #[serde(default = "default_sqlite_path")]
    pub sqlite_path: String,
    /// Optional environment variable holding a PostgreSQL connection URL (Phase 4).
    #[serde(default)]
    pub postgres_url_env: Option<String>,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            backend: DatabaseBackend::default(),
            sqlite_path: default_sqlite_path(),
            postgres_url_env: None,
        }
    }
}

/// Supported database backends.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseBackend {
    /// Embedded SQLite + FTS5 (default).
    #[default]
    Sqlite,
    /// Reserved for Phase 4 PostgreSQL scale-out.
    Postgres,
}

/// `[mcp]` server isolation and policy configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// Disables all write tools when `true`.
    #[serde(default)]
    pub read_only: bool,
    /// Workspace-relative directory holding isolated agent worktrees.
    #[serde(default = "default_worktree_root")]
    pub worktree_root: String,
    /// Git branch prefix for agent proposal branches.
    #[serde(default = "default_branch_prefix")]
    pub branch_prefix: String,
    /// Maximum JSON response size in bytes.
    #[serde(default = "default_max_response_bytes")]
    pub max_response_bytes: usize,
    /// Dotted fields forbidden from MCP write mutations.
    #[serde(default = "default_forbidden_fields")]
    pub forbidden_fields: Vec<String>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            read_only: false,
            worktree_root: default_worktree_root(),
            branch_prefix: default_branch_prefix(),
            max_response_bytes: default_max_response_bytes(),
            forbidden_fields: default_forbidden_fields(),
        }
    }
}

/// `[render]` compilation targets and output directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderConfig {
    /// Output targets to generate.
    #[serde(default = "default_render_targets")]
    pub targets: Vec<RenderTarget>,
    /// Workspace-relative output directory for compiled documents.
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
    /// Disallow volatile metadata (timestamps, paths, rowids) in rendered outputs.
    #[serde(default = "default_true")]
    pub forbid_volatile_fields: bool,
    /// Optional template overrides keyed by target name or role.
    #[serde(default)]
    pub templates: BTreeMap<String, String>,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            targets: default_render_targets(),
            output_dir: default_output_dir(),
            forbid_volatile_fields: default_true(),
            templates: BTreeMap::new(),
        }
    }
}

/// Supported compiler output targets.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RenderTarget {
    /// Deterministic Markdown output.
    Markdown,
    /// Standalone offline HTML output.
    Html,
}

/// `[validation]` workspace integrity checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationConfig {
    /// Reject active items omitted from `outline.toml`.
    #[serde(default = "default_true")]
    pub reject_orphans: bool,
    /// Reject cycles in relations marked `acyclic = true`.
    #[serde(default = "default_true")]
    pub reject_cycles: bool,
    /// Item kinds that must carry at least one verification link.
    #[serde(default)]
    pub require_verification_for: Vec<ItemKind>,
    /// Reject links targeting tombstone items (`split`, `merged`, `retired`).
    #[serde(default = "default_true")]
    pub forbid_links_to_tombstones: bool,
}

impl Default for ValidationConfig {
    fn default() -> Self {
        Self {
            reject_orphans: default_true(),
            reject_cycles: default_true(),
            require_verification_for: Vec::new(),
            forbid_links_to_tombstones: default_true(),
        }
    }
}

/// Optional `[workspace]` table holding Phase 4 federation sources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceFederationConfig {
    /// External read-only repositories (`[[workspace.sources]]`).
    #[serde(default)]
    pub sources: Vec<WorkspaceSource>,
}

/// External repository entry for Phase 4 multi-repo federation (`[[workspace.sources]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSource {
    /// Short alias used in cross-repo references.
    pub alias: String,
    /// Local or relative path to the external repository.
    pub path: String,
    /// Optional pinned Git ref (tag, branch, or SHA).
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// Whether the federated source is read-only.
    #[serde(default = "default_true")]
    pub read_only: bool,
}

/// Per-document configuration overrides stored in `<doc>/doc.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocConfig {
    /// Optional override for the document's authoring and validation profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<DocumentProfile>,
    /// Optional override for the document's ID prefix.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Optional allow-list of item kinds permitted in this document.
    #[serde(default)]
    pub allowed_kinds: Option<Vec<ItemKind>>,
    /// Optional override for item kinds requiring verification links in this document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_verification_for: Option<Vec<ItemKind>>,
    /// Optional per-kind required link relation names.
    #[serde(default)]
    pub required_links: Option<BTreeMap<ItemKind, Vec<String>>>,
    /// Optional document-local render overrides.
    #[serde(default)]
    pub render: Option<DocRenderOverrides>,
}

impl DocConfig {
    /// Parses `doc.toml` content strictly.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::TomlParse`] for syntax or unknown-field errors, or
    /// [`DoctreeError::InvalidPrefix`] if an overridden prefix is invalid.
    pub fn from_toml_str(content: &str, path: impl AsRef<Path>) -> Result<Self, DoctreeError> {
        let doc: Self = toml::from_str(content).map_err(|source| DoctreeError::TomlParse {
            path: path.as_ref().to_path_buf(),
            source,
        })?;
        if let Some(prefix) = &doc.prefix {
            validate_prefix(prefix)?;
        }
        Ok(doc)
    }

    /// Loads and parses `doc.toml` from disk.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::Io`], [`DoctreeError::TomlParse`], or [`DoctreeError::InvalidPrefix`].
    pub fn load(path: impl AsRef<Path>) -> Result<Self, DoctreeError> {
        let path = path.as_ref();
        let content = std::fs::read_to_string(path).map_err(|source| DoctreeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&content, path)
    }
}

/// Document-local render overrides under `[render]` in `doc.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocRenderOverrides {
    /// Optional target override.
    #[serde(default)]
    pub targets: Option<Vec<RenderTarget>>,
    /// Optional output directory override.
    #[serde(default)]
    pub output_dir: Option<String>,
    /// Template overrides merged on top of workspace templates.
    #[serde(default)]
    pub templates: BTreeMap<String, String>,
}

/// Effective configuration for a document after applying `doc.toml` inheritance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveDocConfig {
    /// Document slug.
    pub slug: String,
    /// Workspace-relative document path.
    pub path: String,
    /// Effective ID prefix (validated).
    pub prefix: String,
    /// Effective document profile (`None` when neither `doctree.toml` nor `doc.toml` sets one).
    pub profile: Option<DocumentProfile>,
    /// Optional allow-list of item kinds (`None` means unrestricted).
    pub allowed_kinds: Option<Vec<ItemKind>>,
    /// Effective item kinds requiring verification links in this document.
    pub require_verification_for: Vec<ItemKind>,
    /// Required link relation names keyed by source item kind.
    pub required_links: BTreeMap<ItemKind, Vec<String>>,
    /// Effective render configuration with document overrides applied.
    pub render: RenderConfig,
}

/// Result of workspace root and config discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredWorkspace {
    /// Workspace root directory.
    pub root: PathBuf,
    /// Resolved path to `doctree.toml`.
    pub config_path: PathBuf,
}

fn resolve_path(base: &Path, candidate: &Path) -> PathBuf {
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base.join(candidate)
    }
}

fn read_non_empty_env(name: &str) -> Result<Option<PathBuf>, DoctreeError> {
    match std::env::var_os(name) {
        None => Ok(None),
        Some(val) if val.is_empty() => Ok(None),
        Some(val) => {
            let s = val.into_string().map_err(|_| DoctreeError::EnvVar {
                var: name.to_owned(),
                message: "value is not valid UTF-8".to_owned(),
            })?;
            Ok(Some(PathBuf::from(s)))
        }
    }
}

/// Discovers the workspace root and config path using Spec §6 precedence:
///
/// 1. Explicit CLI flags (`explicit_config` / `explicit_root`)
/// 2. Environment variables (`DOCTREE_CONFIG` / `DOCTREE_ROOT`)
/// 3. Upward directory walk from `cwd` for `doctree.toml`
///
/// # Errors
///
/// Returns [`DoctreeError::ConfigPathNotFound`] if an explicit or environment path does not exist,
/// [`DoctreeError::EnvVar`] if an environment override is not valid UTF-8, or
/// [`DoctreeError::ConfigNotFound`] if the upward walk finds no `doctree.toml`.
pub fn discover_root(
    explicit_config: Option<&Path>,
    explicit_root: Option<&Path>,
    cwd: &Path,
) -> Result<DiscoveredWorkspace, DoctreeError> {
    let env_config = if explicit_config.is_none() && explicit_root.is_none() {
        read_non_empty_env(ENV_CONFIG)?
    } else {
        None
    };
    let env_root = if explicit_config.is_none() && explicit_root.is_none() && env_config.is_none() {
        read_non_empty_env(ENV_ROOT)?
    } else {
        None
    };
    discover_root_with_env(
        explicit_config,
        explicit_root,
        env_config.as_deref(),
        env_root.as_deref(),
        cwd,
    )
}

/// Pure discovery helper accepting environment override values explicitly.
///
/// Precedence:
/// 1. `explicit_config` / `explicit_root`
/// 2. `env_config` / `env_root`
/// 3. Upward directory walk from `cwd` for `doctree.toml`
///
/// # Errors
///
/// Returns [`DoctreeError::ConfigPathNotFound`] if an explicit or environment path does not exist,
/// or [`DoctreeError::ConfigNotFound`] if the upward walk finds no `doctree.toml`.
pub fn discover_root_with_env(
    explicit_config: Option<&Path>,
    explicit_root: Option<&Path>,
    env_config: Option<&Path>,
    env_root: Option<&Path>,
    cwd: &Path,
) -> Result<DiscoveredWorkspace, DoctreeError> {
    // Tier 1: explicit CLI arguments
    if let Some(cfg) = explicit_config {
        let config_path = resolve_path(cwd, cfg);
        if !config_path.is_file() {
            return Err(DoctreeError::ConfigPathNotFound { path: config_path });
        }
        let root = match explicit_root {
            Some(r) => resolve_path(cwd, r),
            None => config_path
                .parent()
                .map_or_else(|| cwd.to_path_buf(), Path::to_path_buf),
        };
        return Ok(DiscoveredWorkspace { root, config_path });
    }
    if let Some(r) = explicit_root {
        let root = resolve_path(cwd, r);
        let config_path = root.join(CONFIG_FILE_NAME);
        if !config_path.is_file() {
            return Err(DoctreeError::ConfigPathNotFound { path: config_path });
        }
        return Ok(DiscoveredWorkspace { root, config_path });
    }

    // Tier 2: environment variables
    if let Some(cfg) = env_config {
        let config_path = resolve_path(cwd, cfg);
        if !config_path.is_file() {
            return Err(DoctreeError::ConfigPathNotFound { path: config_path });
        }
        let root = match env_root {
            Some(r) => resolve_path(cwd, r),
            None => config_path
                .parent()
                .map_or_else(|| cwd.to_path_buf(), Path::to_path_buf),
        };
        return Ok(DiscoveredWorkspace { root, config_path });
    }
    if let Some(r) = env_root {
        let root = resolve_path(cwd, r);
        let config_path = root.join(CONFIG_FILE_NAME);
        if !config_path.is_file() {
            return Err(DoctreeError::ConfigPathNotFound { path: config_path });
        }
        return Ok(DiscoveredWorkspace { root, config_path });
    }

    // Tier 3: upward directory walk
    for ancestor in cwd.ancestors() {
        let candidate = ancestor.join(CONFIG_FILE_NAME);
        if candidate.is_file() {
            return Ok(DiscoveredWorkspace {
                root: ancestor.to_path_buf(),
                config_path: candidate,
            });
        }
    }

    Err(DoctreeError::ConfigNotFound {
        start_dir: cwd.to_path_buf(),
    })
}
