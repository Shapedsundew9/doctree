//! Core JSON Schema export (`schemars`) and `[ext.*]` validation (`jsonschema`).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use schemars::schema_for;
use serde_json::Value;

use crate::config::WorkspaceConfig;
use crate::error::DoctreeError;
use crate::model::{Item, Outline};

/// Filename for the exported core item JSON Schema.
pub const CORE_ITEM_SCHEMA_FILE: &str = "core-item.v1.schema.json";

/// Filename for the exported outline manifest JSON Schema.
pub const OUTLINE_SCHEMA_FILE: &str = "outline.v1.schema.json";

/// Filename for the exported workspace configuration JSON Schema.
pub const CONFIG_SCHEMA_FILE: &str = "config.v1.schema.json";

/// Generates pretty-printed JSON for the core [`Item`] schema.
///
/// # Errors
///
/// Returns [`DoctreeError::SchemaSerialize`] if serialization fails.
pub fn core_item_schema_json() -> Result<String, DoctreeError> {
    let schema = schema_for!(Item);
    serialize_schema(CORE_ITEM_SCHEMA_FILE, &schema)
}

/// Generates pretty-printed JSON for the [`Outline`] schema.
///
/// # Errors
///
/// Returns [`DoctreeError::SchemaSerialize`] if serialization fails.
pub fn outline_schema_json() -> Result<String, DoctreeError> {
    let schema = schema_for!(Outline);
    serialize_schema(OUTLINE_SCHEMA_FILE, &schema)
}

/// Generates pretty-printed JSON for the [`WorkspaceConfig`] schema.
///
/// # Errors
///
/// Returns [`DoctreeError::SchemaSerialize`] if serialization fails.
pub fn config_schema_json() -> Result<String, DoctreeError> {
    let schema = schema_for!(WorkspaceConfig);
    serialize_schema(CONFIG_SCHEMA_FILE, &schema)
}

/// Exports `core-item.v1.schema.json`, `outline.v1.schema.json`, and
/// `config.v1.schema.json` into `dir` (creating the directory if needed).
///
/// # Errors
///
/// Returns [`DoctreeError::Io`] on filesystem errors or
/// [`DoctreeError::SchemaSerialize`] if schema serialization fails.
pub fn export_core_schemas(dir: impl AsRef<Path>) -> Result<Vec<PathBuf>, DoctreeError> {
    let dir = dir.as_ref();
    fs::create_dir_all(dir).map_err(|source| DoctreeError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    let outputs = [
        (CORE_ITEM_SCHEMA_FILE, core_item_schema_json()?),
        (OUTLINE_SCHEMA_FILE, outline_schema_json()?),
        (CONFIG_SCHEMA_FILE, config_schema_json()?),
    ];

    let mut written = Vec::with_capacity(outputs.len());
    for (filename, content) in outputs {
        let path = dir.join(filename);
        fs::write(&path, content).map_err(|source| DoctreeError::Io {
            path: path.clone(),
            source,
        })?;
        written.push(path);
    }

    Ok(written)
}

fn serialize_schema(name: &str, schema: &schemars::Schema) -> Result<String, DoctreeError> {
    let mut json =
        serde_json::to_string_pretty(schema).map_err(|source| DoctreeError::SchemaSerialize {
            schema: name.to_owned(),
            source,
        })?;
    json.push('\n');
    Ok(json)
}

/// Structured validation failure reported for an `[ext.<domain>]` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionValidationError {
    /// Extension namespace name (e.g., `"hardware"`).
    pub domain: String,
    /// Dotted or JSON-pointer-derived field path rooted at `ext.<domain>`.
    pub path: String,
    /// Human-readable validation failure description.
    pub message: String,
}

impl fmt::Display for ExtensionValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for ExtensionValidationError {}

/// Registry of compiled JSON Schema validators for registered `[extensions.<domain>]` namespaces.
pub struct ExtensionSchemaRegistry {
    validators: BTreeMap<String, jsonschema::Validator>,
}

impl fmt::Debug for ExtensionSchemaRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let domains: Vec<&str> = self.validators.keys().map(String::as_str).collect();
        f.debug_struct("ExtensionSchemaRegistry")
            .field("domains", &domains)
            .finish()
    }
}

impl ExtensionSchemaRegistry {
    /// Creates an empty registry with no registered extension domains.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            validators: BTreeMap::new(),
        }
    }

    /// Loads and compiles every extension schema configured in `config.extensions`
    /// relative to `workspace_root`.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::Io`], [`DoctreeError::SchemaJson`], or
    /// [`DoctreeError::SchemaCompile`] if any configured schema cannot be read,
    /// parsed as JSON, or compiled.
    pub fn load(workspace_root: &Path, config: &WorkspaceConfig) -> Result<Self, DoctreeError> {
        let mut validators = BTreeMap::new();

        for (domain, ext_cfg) in &config.extensions {
            let schema_path = workspace_root.join(&ext_cfg.schema);
            let raw = fs::read_to_string(&schema_path).map_err(|source| DoctreeError::Io {
                path: schema_path.clone(),
                source,
            })?;
            let schema_value: Value =
                serde_json::from_str(&raw).map_err(|source| DoctreeError::SchemaJson {
                    path: schema_path.clone(),
                    source,
                })?;
            let validator = jsonschema::validator_for(&schema_value).map_err(|err| {
                DoctreeError::SchemaCompile {
                    domain: domain.clone(),
                    path: schema_path.clone(),
                    message: err.to_string(),
                }
            })?;
            validators.insert(domain.clone(), validator);
        }

        Ok(Self { validators })
    }

    /// Compiles an extension schema registry from in-memory JSON Schema values.
    ///
    /// # Errors
    ///
    /// Returns [`DoctreeError::SchemaCompile`] if any schema fails to compile.
    pub fn from_schemas(schemas: BTreeMap<String, Value>) -> Result<Self, DoctreeError> {
        let mut validators = BTreeMap::new();

        for (domain, schema_value) in schemas {
            let validator = jsonschema::validator_for(&schema_value).map_err(|err| {
                DoctreeError::SchemaCompile {
                    domain: domain.clone(),
                    path: PathBuf::from(format!("<memory:{domain}>")),
                    message: err.to_string(),
                }
            })?;
            validators.insert(domain, validator);
        }

        Ok(Self { validators })
    }

    /// Returns `true` if `domain` is registered in this registry.
    #[must_use]
    pub fn is_registered(&self, domain: &str) -> bool {
        self.validators.contains_key(domain)
    }

    /// Iterates over registered extension domain names in deterministic sorted order.
    pub fn registered_domains(&self) -> impl Iterator<Item = &str> {
        self.validators.keys().map(String::as_str)
    }

    /// Validates a single `[ext.<domain>]` payload against its compiled schema.
    ///
    /// Rejects unregistered domains with a clear error rooted at `ext.<domain>`.
    ///
    /// # Errors
    ///
    /// Returns a deterministically sorted list of [`ExtensionValidationError`] values.
    pub fn validate_domain(
        &self,
        domain: &str,
        payload: &Value,
    ) -> Result<(), Vec<ExtensionValidationError>> {
        let Some(validator) = self.validators.get(domain) else {
            return Err(vec![ExtensionValidationError {
                domain: domain.to_owned(),
                path: format!("ext.{domain}"),
                message: format!(
                    "unregistered extension namespace '{domain}'; register [extensions.{domain}] in doctree.toml"
                ),
            }]);
        };

        let mut errors: Vec<ExtensionValidationError> = validator
            .iter_errors(payload)
            .map(|err| ExtensionValidationError {
                domain: domain.to_owned(),
                path: format_instance_path(domain, &err.instance_path().to_string()),
                message: err.to_string(),
            })
            .collect();

        if errors.is_empty() {
            Ok(())
        } else {
            errors.sort_by(|a, b| {
                (a.domain.as_str(), a.path.as_str(), a.message.as_str()).cmp(&(
                    b.domain.as_str(),
                    b.path.as_str(),
                    b.message.as_str(),
                ))
            });
            Err(errors)
        }
    }

    /// Validates all `[ext.*]` payloads attached to `item`.
    ///
    /// # Errors
    ///
    /// Returns all collected [`ExtensionValidationError`] values across all
    /// domains, sorted deterministically by `(domain, path, message)`.
    pub fn validate_item_extensions(
        &self,
        item: &Item,
    ) -> Result<(), Vec<ExtensionValidationError>> {
        let mut all_errors = Vec::new();
        for (domain, payload) in &item.ext {
            if let Err(errs) = self.validate_domain(domain, payload) {
                all_errors.extend(errs);
            }
        }

        if all_errors.is_empty() {
            Ok(())
        } else {
            all_errors.sort_by(|a, b| {
                (a.domain.as_str(), a.path.as_str(), a.message.as_str()).cmp(&(
                    b.domain.as_str(),
                    b.path.as_str(),
                    b.message.as_str(),
                ))
            });
            Err(all_errors)
        }
    }
}

fn format_instance_path(domain: &str, json_pointer: &str) -> String {
    if json_pointer.is_empty() {
        return format!("ext.{domain}");
    }
    let suffix = json_pointer
        .trim_start_matches('/')
        .split('/')
        .map(|seg| seg.replace("~1", "/").replace("~0", "~"))
        .collect::<Vec<_>>()
        .join(".");
    format!("ext.{domain}.{suffix}")
}
