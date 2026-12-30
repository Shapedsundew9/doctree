//! Point-in-time workspace loader reading blobs directly from the Git object database.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use doctree_core::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, DocConfig, ExtensionSchemaRegistry, ITEMS_DIR_NAME,
    LoadedDocument, LoadedWorkspace, NumberedOutline, OUTLINE_FILE_NAME, WorkspaceConfig,
    load_item_from_str, load_outline_from_str,
};
use gix::objs::tree::EntryKind;
use rayon::prelude::*;
use serde_json::Value;

use crate::{GitError, discover_repo, join_repo_path, normalize_posix_path, resolve_commit};

/// Loads a complete [`LoadedWorkspace`] directly from the Git object database at `git_ref`
/// without mutating the working tree.
///
/// Supports branches, lightweight and annotated tags, full or abbreviated SHAs,
/// and revspecs such as `HEAD` or `HEAD~1`.
///
/// # Errors
///
/// Returns [`GitError`] if no Git repository is found, `git_ref` cannot be resolved,
/// required workspace files (`doctree.toml`, extension schemas, `outline.toml`) are
/// missing or invalid UTF-8, or `doctree-core` fails to parse/compile any file or schema.
pub fn load_workspace_at_ref(repo_root: &Path, git_ref: &str) -> Result<LoadedWorkspace, GitError> {
    let (repo, repo_prefix) = discover_repo(repo_root)?;
    let commit = resolve_commit(&repo, git_ref)?;
    let tree = commit.tree().map_err(|err| GitError::ObjectRead {
        oid: commit.id().to_string(),
        message: err.to_string(),
    })?;

    let config_repo_path = join_repo_path(&repo_prefix, CONFIG_FILE_NAME);
    let config_raw = read_blob_utf8(&tree, git_ref, &config_repo_path)?;
    let config = WorkspaceConfig::from_toml_str(&config_raw, Path::new(CONFIG_FILE_NAME))?;

    let mut schema_values = BTreeMap::new();
    for (domain, ext_cfg) in &config.extensions {
        let schema_repo_path = join_repo_path(&repo_prefix, &ext_cfg.schema);
        let schema_raw = read_blob_utf8(&tree, git_ref, &schema_repo_path)?;
        let value: Value =
            serde_json::from_str(&schema_raw).map_err(|source| GitError::SchemaJson {
                path: schema_repo_path,
                source,
            })?;
        schema_values.insert(domain.clone(), value);
    }
    let extension_schemas = ExtensionSchemaRegistry::from_schemas(schema_values)?;

    let mut documents = BTreeMap::new();
    for (slug, entry) in &config.documents {
        let doc_ws_posix = normalize_posix_path(&entry.path);
        let doc_rel_path = PathBuf::from(&doc_ws_posix);

        let doc_cfg_repo_path = join_repo_path(
            &repo_prefix,
            &format!("{doc_ws_posix}/{DOC_CONFIG_FILE_NAME}"),
        );
        let doc_config = match read_blob_opt(&tree, git_ref, &doc_cfg_repo_path)? {
            Some(raw) => Some(DocConfig::from_toml_str(
                &raw,
                doc_rel_path.join(DOC_CONFIG_FILE_NAME),
            )?),
            None => None,
        };
        let effective_config = config.effective_doc_config(slug, doc_config.as_ref())?;

        let outline_ws_posix = format!("{doc_ws_posix}/{OUTLINE_FILE_NAME}");
        let outline_rel_path = PathBuf::from(&outline_ws_posix);
        let outline_repo_path = join_repo_path(&repo_prefix, &outline_ws_posix);
        let outline_raw = read_blob_utf8(&tree, git_ref, &outline_repo_path)?;
        let (outline, outline_schema_directive) =
            load_outline_from_str(&outline_rel_path, &outline_raw)?;

        let items_ws_posix = format!("{doc_ws_posix}/{ITEMS_DIR_NAME}");
        let items_repo_path = join_repo_path(&repo_prefix, &items_ws_posix);
        let mut raw_items = Vec::new();
        if let Some(items_entry) = tree
            .lookup_entry_by_path(Path::new(&items_repo_path))
            .map_err(|err| GitError::ObjectRead {
                oid: tree.id().to_string(),
                message: err.to_string(),
            })?
            && items_entry.mode().kind() == EntryKind::Tree
        {
            let items_tree =
                repo.find_tree(items_entry.object_id())
                    .map_err(|err| GitError::ObjectRead {
                        oid: items_entry.object_id().to_string(),
                        message: err.to_string(),
                    })?;
            collect_toml_blobs(&repo, &items_tree, git_ref, &items_ws_posix, &mut raw_items)?;
        }

        // Parse TOML and compute canonical normative hashes in parallel once blobs are loaded.
        let mut items = raw_items
            .into_par_iter()
            .map(|(ws_path, raw)| {
                load_item_from_str(slug.clone(), PathBuf::from(ws_path), raw, &config)
            })
            .collect::<Result<Vec<_>, _>>()?;
        items.sort_by_key(doctree_core::LoadedItem::source_path_posix);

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
        repo_root.to_path_buf(),
        repo_root.join(CONFIG_FILE_NAME),
        config,
        documents,
        extension_schemas,
    ))
}

fn read_blob_opt(
    tree: &gix::Tree<'_>,
    git_ref: &str,
    repo_rel_path: &str,
) -> Result<Option<String>, GitError> {
    let Some(entry) = tree
        .lookup_entry_by_path(Path::new(repo_rel_path))
        .map_err(|err| GitError::ObjectRead {
            oid: tree.id().to_string(),
            message: err.to_string(),
        })?
    else {
        return Ok(None);
    };

    if entry.mode().kind() == EntryKind::Tree {
        return Ok(None);
    }

    let obj = entry.object().map_err(|err| GitError::ObjectRead {
        oid: entry.object_id().to_string(),
        message: err.to_string(),
    })?;
    let bytes = obj.into_blob().take_data();
    let text = String::from_utf8(bytes).map_err(|_| GitError::InvalidUtf8 {
        git_ref: git_ref.to_owned(),
        path: repo_rel_path.to_owned(),
    })?;
    Ok(Some(text))
}

fn read_blob_utf8(
    tree: &gix::Tree<'_>,
    git_ref: &str,
    repo_rel_path: &str,
) -> Result<String, GitError> {
    read_blob_opt(tree, git_ref, repo_rel_path)?.ok_or_else(|| GitError::MissingTreeEntry {
        git_ref: git_ref.to_owned(),
        path: repo_rel_path.to_owned(),
    })
}

fn collect_toml_blobs(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
    git_ref: &str,
    ws_prefix: &str,
    out: &mut Vec<(String, String)>,
) -> Result<(), GitError> {
    let decoded = tree.decode().map_err(|err| GitError::ObjectRead {
        oid: tree.id().to_string(),
        message: err.to_string(),
    })?;

    for entry in decoded.entries {
        let name =
            std::str::from_utf8(entry.filename.as_ref()).map_err(|_| GitError::InvalidUtf8 {
                git_ref: git_ref.to_owned(),
                path: ws_prefix.to_owned(),
            })?;
        let child_ws_path = format!("{ws_prefix}/{name}");
        if entry.mode.kind() == EntryKind::Tree {
            let child_tree =
                repo.find_tree(entry.oid.to_owned())
                    .map_err(|err| GitError::ObjectRead {
                        oid: entry.oid.to_string(),
                        message: err.to_string(),
                    })?;
            collect_toml_blobs(repo, &child_tree, git_ref, &child_ws_path, out)?;
        } else if Path::new(name).extension().and_then(|ext| ext.to_str()) == Some("toml") {
            let mut blob =
                repo.find_blob(entry.oid.to_owned())
                    .map_err(|err| GitError::ObjectRead {
                        oid: entry.oid.to_string(),
                        message: err.to_string(),
                    })?;
            let text = String::from_utf8(blob.take_data()).map_err(|_| GitError::InvalidUtf8 {
                git_ref: git_ref.to_owned(),
                path: child_ws_path.clone(),
            })?;
            out.push((child_ws_path, text));
        }
    }

    Ok(())
}
