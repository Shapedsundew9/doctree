//! Deterministic workspace loader for disk and in-memory Git blob sources.
//!
//! Reads `doctree.toml`, optional per-document `doc.toml`, `outline.toml`,
//! registered `[extensions.*]` JSON Schemas, and all `*.toml` item files under
//! each document's `items/` directory in deterministic sorted order.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, DocConfig, EffectiveDocConfig, WorkspaceConfig,
};
use crate::error::DoctreeError;
use crate::format::extract_schema_directive;
use crate::hash::compute_normative_hash;
use crate::model::{Item, Outline};
use crate::outline::{NumberedOutline, compute_numbered_outline};
use crate::schema::ExtensionSchemaRegistry;

/// Canonical outline manifest filename inside each document directory.
pub const OUTLINE_FILE_NAME: &str = "outline.toml";

/// Canonical items directory name inside each document directory.
pub const ITEMS_DIR_NAME: &str = "items";

/// Fully loaded and numbered `doctree` workspace.
#[derive(Debug)]
pub struct LoadedWorkspace {
    /// Workspace root directory.
    pub root: PathBuf,
    /// Resolved path to `doctree.toml`.
    pub config_path: PathBuf,
    /// Parsed and validated workspace configuration.
    pub config: WorkspaceConfig,
    /// Loaded documents keyed deterministically by document slug.
    pub documents: BTreeMap<String, LoadedDocument>,
    /// Compiled JSON Schema validators for registered `[extensions.*]` namespaces.
    pub extension_schemas: ExtensionSchemaRegistry,
}

impl LoadedWorkspace {
    /// Assembles a [`LoadedWorkspace`] from already-parsed components and
    /// computes each document's [`NumberedOutline`].
    ///
    /// This constructor allows callers such as Milestone 2's `doctree-git` to
    /// build a workspace directly from in-memory Git blobs without disk I/O.
    #[must_use]
    pub fn from_parts(
        root: PathBuf,
        config_path: PathBuf,
        config: WorkspaceConfig,
        mut documents: BTreeMap<String, LoadedDocument>,
        extension_schemas: ExtensionSchemaRegistry,
    ) -> Self {
        for doc in documents.values_mut() {
            doc.items.sort_by_key(|a| path_to_posix(&a.source_path));
        }

        let mut all_items: BTreeMap<String, Item> = BTreeMap::new();
        for doc in documents.values() {
            for loaded in &doc.items {
                all_items
                    .entry(loaded.item.id.clone())
                    .or_insert_with(|| loaded.item.clone());
            }
        }

        for doc in documents.values_mut() {
            doc.numbered_outline = compute_numbered_outline(&doc.outline, &all_items);
        }

        Self {
            root,
            config_path,
            config,
            documents,
            extension_schemas,
        }
    }

    /// Returns all loaded items across all documents in deterministic order
    /// (sorted by document slug, then workspace-relative source path).
    #[must_use]
    pub fn all_items(&self) -> Vec<&LoadedItem> {
        let mut out = Vec::new();
        for doc in self.documents.values() {
            out.extend(doc.items.iter());
        }
        out
    }

    /// Returns a deterministic map from item ID to the first loaded item with that ID.
    #[must_use]
    pub fn loaded_items_by_id(&self) -> BTreeMap<String, &LoadedItem> {
        let mut map = BTreeMap::new();
        for loaded in self.all_items() {
            map.entry(loaded.item.id.clone()).or_insert(loaded);
        }
        map
    }

    /// Returns a deterministic map from item ID to cloned [`Item`] values.
    #[must_use]
    pub fn items_by_id(&self) -> BTreeMap<String, Item> {
        let mut map = BTreeMap::new();
        for loaded in self.all_items() {
            map.entry(loaded.item.id.clone())
                .or_insert_with(|| loaded.item.clone());
        }
        map
    }

    /// Looks up a loaded item by permanent ID across all documents.
    #[must_use]
    pub fn item(&self, id: &str) -> Option<&LoadedItem> {
        self.documents.values().find_map(|doc| doc.item_by_id(id))
    }

    /// Returns a loaded document by slug.
    #[must_use]
    pub fn document(&self, slug: &str) -> Option<&LoadedDocument> {
        self.documents.get(slug)
    }
}

/// Loaded document directory containing config overrides, outline, and items.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedDocument {
    /// Document slug configured in `doctree.toml`.
    pub slug: String,
    /// Workspace-relative path to the document directory (e.g., `docs/vision`).
    pub path: PathBuf,
    /// Effective document configuration after applying `doc.toml` inheritance.
    pub config: EffectiveDocConfig,
    /// Raw optional `doc.toml` override if present.
    pub doc_config: Option<DocConfig>,
    /// Workspace-relative path to `outline.toml`.
    pub outline_path: PathBuf,
    /// Raw UTF-8 contents of `outline.toml`.
    pub outline_raw: String,
    /// Leading `#:schema ...` directive from `outline.toml`, if present.
    pub outline_schema_directive: Option<String>,
    /// Parsed pure hierarchy manifest.
    pub outline: Outline,
    /// Computed display numbering and reverse placement index.
    pub numbered_outline: NumberedOutline,
    /// Loaded item files sorted deterministically by workspace-relative `source_path`.
    ///
    /// Stored as a `Vec` rather than keyed by `item.id` so duplicate IDs are
    /// preserved for the validator to detect and report.
    pub items: Vec<LoadedItem>,
}

impl LoadedDocument {
    /// Looks up the first loaded item matching `id` in this document.
    #[must_use]
    pub fn item_by_id(&self, id: &str) -> Option<&LoadedItem> {
        self.items.iter().find(|loaded| loaded.item.id == id)
    }

    /// Returns a deterministic map from item ID to the first matching [`LoadedItem`].
    #[must_use]
    pub fn items_by_id(&self) -> BTreeMap<String, &LoadedItem> {
        let mut map = BTreeMap::new();
        for loaded in &self.items {
            map.entry(loaded.item.id.clone()).or_insert(loaded);
        }
        map
    }
}

/// Loaded atomic specification item with source metadata and computed hash.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedItem {
    /// Slug of the document directory from which this item was loaded.
    pub doc: String,
    /// Workspace-relative source path (e.g., `docs/vision/items/3F/PV-3F9A2K7M.toml`).
    pub source_path: PathBuf,
    /// Raw UTF-8 TOML text as loaded.
    pub raw: String,
    /// Leading `#:schema ...` directive on line 1, if present.
    pub schema_directive: Option<String>,
    /// Strictly parsed item AST.
    pub item: Item,
    /// Canonical SHA-256 normative hash computed under workspace configuration.
    pub normative_hash: String,
}

impl LoadedItem {
    /// Returns the workspace-relative source path normalized with `/` separators.
    #[must_use]
    pub fn source_path_posix(&self) -> String {
        path_to_posix(&self.source_path)
    }
}

/// Parses an atomic item from in-memory UTF-8 TOML text and computes its normative hash.
///
/// # Errors
///
/// Returns [`DoctreeError::TomlParse`] if the TOML syntax or schema (including
/// unknown fields) is invalid.
pub fn load_item_from_str(
    doc: impl Into<String>,
    source_path: impl Into<PathBuf>,
    raw: String,
    config: &WorkspaceConfig,
) -> Result<LoadedItem, DoctreeError> {
    let source_path = source_path.into();
    let item: Item = toml::from_str(&raw).map_err(|source| DoctreeError::TomlParse {
        path: source_path.clone(),
        source,
    })?;
    let schema_directive = extract_schema_directive(&raw).map(str::to_owned);
    let normative_hash = compute_normative_hash(&item, config);

    Ok(LoadedItem {
        doc: doc.into(),
        source_path,
        raw,
        schema_directive,
        item,
        normative_hash,
    })
}

/// Parses an `outline.toml` manifest from in-memory UTF-8 TOML text.
///
/// Returns `(outline, schema_directive)`.
///
/// # Errors
///
/// Returns [`DoctreeError::TomlParse`] if the TOML syntax or schema (including
/// unknown fields) is invalid.
pub fn load_outline_from_str(
    source_path: impl AsRef<Path>,
    raw: &str,
) -> Result<(Outline, Option<String>), DoctreeError> {
    let outline: Outline = toml::from_str(raw).map_err(|source| DoctreeError::TomlParse {
        path: source_path.as_ref().to_path_buf(),
        source,
    })?;
    let directive = extract_schema_directive(raw).map(str::to_owned);
    Ok((outline, directive))
}

/// Loads a workspace rooted at `root` using `<root>/doctree.toml`.
///
/// # Errors
///
/// Returns [`DoctreeError`] if reading or parsing configuration, extension
/// schemas, `doc.toml`, `outline.toml`, or any item TOML file fails.
pub fn load_workspace(root: impl AsRef<Path>) -> Result<LoadedWorkspace, DoctreeError> {
    let root = root.as_ref();
    let config_path = root.join(CONFIG_FILE_NAME);
    load_workspace_with_config(root, config_path)
}

/// Loads a workspace rooted at `root` using an explicit `config_path`.
///
/// If `config_path` is relative, it is resolved relative to `root`.
///
/// # Errors
///
/// Returns [`DoctreeError`] if reading or parsing configuration, extension
/// schemas, `doc.toml`, `outline.toml`, or any item TOML file fails.
pub fn load_workspace_with_config(
    root: impl AsRef<Path>,
    config_path: impl AsRef<Path>,
) -> Result<LoadedWorkspace, DoctreeError> {
    let root = root.as_ref().to_path_buf();
    let config_path_ref = config_path.as_ref();
    let resolved_config_path = if config_path_ref.is_absolute() {
        config_path_ref.to_path_buf()
    } else {
        root.join(config_path_ref)
    };

    let config = WorkspaceConfig::load(&resolved_config_path)?;
    let extension_schemas = ExtensionSchemaRegistry::load(&root, &config)?;

    let mut documents = BTreeMap::new();
    for (slug, entry) in &config.documents {
        let doc_rel_path = PathBuf::from(&entry.path);
        let doc_abs_path = root.join(&doc_rel_path);

        let doc_config_path = doc_abs_path.join(DOC_CONFIG_FILE_NAME);
        let doc_config = if doc_config_path.exists() {
            Some(DocConfig::load(&doc_config_path)?)
        } else {
            None
        };

        let effective_config = config.effective_doc_config(slug, doc_config.as_ref())?;

        let outline_rel_path = doc_rel_path.join(OUTLINE_FILE_NAME);
        let outline_abs_path = doc_abs_path.join(OUTLINE_FILE_NAME);
        let outline_raw =
            fs::read_to_string(&outline_abs_path).map_err(|source| DoctreeError::Io {
                path: outline_abs_path.clone(),
                source,
            })?;
        let (outline, outline_schema_directive) =
            load_outline_from_str(&outline_rel_path, &outline_raw)?;

        let items_abs_dir = doc_abs_path.join(ITEMS_DIR_NAME);
        let mut item_paths = Vec::new();
        if items_abs_dir.exists() {
            collect_toml_files(&items_abs_dir, &root, &mut item_paths)?;
            item_paths.sort_by_key(|a| path_to_posix(a));
        }

        let mut items = Vec::with_capacity(item_paths.len());
        for rel_path in item_paths {
            let abs_path = root.join(&rel_path);
            let raw = fs::read_to_string(&abs_path).map_err(|source| DoctreeError::Io {
                path: abs_path,
                source,
            })?;
            let loaded_item = load_item_from_str(slug.clone(), rel_path, raw, &config)?;
            items.push(loaded_item);
        }

        let placeholder_outline = NumberedOutline {
            doc: outline.doc.clone(),
            title: outline.title.clone(),
            nodes: Vec::new(),
            placements: BTreeMap::new(),
        };

        documents.insert(
            slug.clone(),
            LoadedDocument {
                slug: slug.clone(),
                path: doc_rel_path,
                config: effective_config,
                doc_config,
                outline_path: outline_rel_path,
                outline_raw,
                outline_schema_directive,
                outline,
                numbered_outline: placeholder_outline,
                items,
            },
        );
    }

    Ok(LoadedWorkspace::from_parts(
        root,
        resolved_config_path,
        config,
        documents,
        extension_schemas,
    ))
}

fn collect_toml_files(
    dir: &Path,
    workspace_root: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<(), DoctreeError> {
    let read_dir = fs::read_dir(dir).map_err(|source| DoctreeError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    let mut entries = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|source| DoctreeError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        entries.push(entry.path());
    }
    entries.sort_by_key(|a| path_to_posix(a));

    for path in entries {
        if path.is_dir() {
            collect_toml_files(&path, workspace_root, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("toml") {
            let rel = path.strip_prefix(workspace_root).unwrap_or(&path);
            out.push(rel.to_path_buf());
        }
    }

    Ok(())
}

/// Formats a path with POSIX `/` separators for deterministic sorting and diagnostics.
#[must_use]
pub(crate) fn path_to_posix(path: &Path) -> String {
    let s = path.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        s.into_owned()
    } else {
        s.replace(std::path::MAIN_SEPARATOR, "/")
    }
}
