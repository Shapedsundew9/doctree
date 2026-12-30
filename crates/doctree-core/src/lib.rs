//! Core schema, AST, IDs, canonical hashing, formatting, and validation for `doctree`.

pub mod config;
pub mod error;
pub mod format;
pub mod hash;
pub mod id;
pub mod lifecycle;
pub mod migrate;
pub mod model;
pub mod outline;
pub mod scaffold;
pub mod schema;
pub mod validate;
pub mod workspace;

pub use config::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, DatabaseBackend, DatabaseConfig, DiscoveredWorkspace,
    DocConfig, DocRenderOverrides, DocumentEntry, DocumentProfile, ENV_CONFIG, ENV_ROOT,
    EffectiveDocConfig, ExtensionConfig, HashAlgorithm, HashConfig, IdConfig, IdStrategy,
    LineEndings, LinkRelationRule, LinksConfig, McpConfig, ProfileDefaults, ProjectConfig,
    RenderConfig, RenderTarget, StorageConfig, UnicodeNormalization, ValidationConfig,
    WorkspaceConfig, WorkspaceFederationConfig, WorkspaceSource, discover_root,
    discover_root_with_env,
};
pub use error::DoctreeError;
pub use format::{extract_schema_directive, format_item_toml, format_outline_toml};
pub use hash::{
    NORMATIVE_HASH_DOMAIN, NORMATIVE_HASH_PREFIX, compute_normative_hash,
    normalize_normative_string, normative_preimage,
};
pub use id::{
    CROCKFORD_ALPHABET, DEFAULT_ID_LENGTH, MAX_ID_LENGTH, MIN_ID_LENGTH, generate_id, id_regex,
    is_valid_id_any_length, item_relative_path, mint_unique_id, prefix_of, shard_bucket, suffix_of,
    validate_id, validate_id_length, validate_prefix, validate_shard_depth,
};
pub use lifecycle::{allowed_transitions, can_transition, is_tombstone, validate_transition};
pub use migrate::{
    BASE_SCHEMA_VERSION, MIGRATION_STEPS, MigrationReport, MigrationStep, MigrationStepFn,
    migrate_workspace,
};
pub use model::{
    Authorship, ExtMap, Item, ItemKind, ItemStatus, Lifecycle, Link, Meta, Outline, OutlineNode,
    OutlineNodeKind, Provenance, RenderHint, RenderStyle, ReviewInfo,
};
pub use outline::{NumberedNode, NumberedOutline, OutlinePlacement, compute_numbered_outline};
pub use scaffold::{
    DocumentScaffoldPlan, NewDocumentRequest, normalize_relative_doc_path, plan_document_scaffold,
    title_case_slug, validate_document_slug,
};
pub use schema::{
    CONFIG_SCHEMA_FILE, CORE_ITEM_SCHEMA_FILE, ExtensionSchemaRegistry, ExtensionValidationError,
    OUTLINE_SCHEMA_FILE, config_schema_json, core_item_schema_json, export_core_schemas,
    outline_schema_json,
};
pub use validate::{
    Diagnostic, Severity, SuspectLink, UnratifiedItem, ValidateOptions, ValidationReport,
    validate_workspace,
};
pub use workspace::{
    ITEMS_DIR_NAME, LoadedDocument, LoadedItem, LoadedWorkspace, OUTLINE_FILE_NAME,
    load_item_from_str, load_outline_from_str, load_workspace, load_workspace_with_config,
};
