//! `doctree index` — build, incrementally sync, or inspect the SQLite read model.

use doctree_store::StorageBackend;
use doctree_store_sqlite::{SyncMode, build_in_memory_at_ref, open_or_sync, rebuild_db};
use serde::Serialize;

use crate::util::{
    CliError, GlobalOpts, discover_db_context, discover_workspace_root, relative_path_posix,
};

/// Arguments for `doctree index`.
#[derive(Debug, Clone)]
pub struct IndexArgs {
    /// Force a full atomic rebuild of the SQLite database.
    pub rebuild: bool,
    /// Build an ephemeral in-memory index at a Git ref without writing to disk.
    pub git_ref: Option<String>,
}

#[derive(Debug, Serialize)]
struct IndexJsonOutput {
    ok: bool,
    mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    db_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    indexed_head_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    documents_total: Option<usize>,
    items_total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    items_added: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items_updated: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items_removed: Option<usize>,
    suspect_links: usize,
    unratified_items: usize,
}

const fn sync_mode_str(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::UpToDate => "up_to_date",
        SyncMode::Incremental => "incremental",
        SyncMode::Rebuilt => "rebuilt",
        SyncMode::InMemory => "in_memory",
    }
}

/// Runs `doctree index [--rebuild] [--ref <ref>]`.
///
/// # Errors
///
/// Returns [`CliError`] if conflicting flags are supplied, the workspace cannot
/// be discovered, or building/syncing the read model fails.
pub fn run(global: &GlobalOpts, args: &IndexArgs) -> Result<(), CliError> {
    if let Some(git_ref) = &args.git_ref {
        if args.rebuild {
            return Err(CliError::usage(
                "--rebuild cannot be combined with --ref (ref indexes are ephemeral in-memory)",
            ));
        }
        return run_in_memory(global, git_ref);
    }

    let (root, db_path) = discover_db_context(global)?;
    let summary = if args.rebuild {
        rebuild_db(&root, &db_path)?
    } else {
        open_or_sync(&root, &db_path)?.1
    };

    let display_db_path = if db_path.starts_with(&root) {
        relative_path_posix(&root, &db_path)
    } else {
        db_path.to_string_lossy().into_owned()
    };
    let mode = sync_mode_str(summary.mode);

    if global.json {
        let output = IndexJsonOutput {
            ok: true,
            mode,
            db_path: Some(display_db_path),
            git_ref: None,
            schema_version: None,
            indexed_head_sha: summary.indexed_head_sha,
            documents_total: Some(summary.documents_total),
            items_total: summary.items_total,
            items_added: Some(summary.items_added),
            items_updated: Some(summary.items_updated),
            items_removed: Some(summary.items_removed),
            suspect_links: summary.suspect_links,
            unratified_items: summary.unratified_items,
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "Index {mode} at {display_db_path}: {} document(s), {} item(s) (+{} ~{} -{}), {} suspect link(s), {} unratified.",
        summary.documents_total,
        summary.items_total,
        summary.items_added,
        summary.items_updated,
        summary.items_removed,
        summary.suspect_links,
        summary.unratified_items,
    );
    Ok(())
}

fn run_in_memory(global: &GlobalOpts, git_ref: &str) -> Result<(), CliError> {
    let root = discover_workspace_root(global)?;
    let backend = build_in_memory_at_ref(&root, git_ref)?;
    let meta = backend.meta_info()?;
    let coverage = backend.coverage_report(None)?;

    if global.json {
        let output = IndexJsonOutput {
            ok: true,
            mode: "in_memory",
            db_path: None,
            git_ref: Some(git_ref.to_owned()),
            schema_version: Some(meta.schema_version),
            indexed_head_sha: meta.indexed_head_sha,
            documents_total: None,
            items_total: coverage.total_items,
            items_added: None,
            items_updated: None,
            items_removed: None,
            suspect_links: coverage.suspect_link_count,
            unratified_items: coverage.unratified_count,
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "In-memory index at ref '{git_ref}' (schema v{}): {} item(s), {} suspect link(s), {} unratified.",
        meta.schema_version,
        coverage.total_items,
        coverage.suspect_link_count,
        coverage.unratified_count,
    );
    Ok(())
}
