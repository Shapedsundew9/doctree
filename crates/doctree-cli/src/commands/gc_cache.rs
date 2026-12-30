//! `doctree gc-cache` — purge stale SQLite caches and prune agent worktrees.

use std::fs;
use std::path::Path;

use doctree_git::{GitError, SessionConfig, WorktreeManager};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_workspace_config, path_to_posix};

/// Arguments for `doctree gc-cache`.
#[derive(Debug, Clone, Copy)]
pub struct GcCacheArgs {
    /// Also remove the active SQLite database (plus `-wal`/`-shm`) and all agent worktrees.
    pub all: bool,
}

#[derive(Debug, Serialize)]
struct GcCacheReport {
    ok: bool,
    all: bool,
    removed_cache_files: Vec<String>,
    pruned_worktrees: Vec<String>,
}

/// Runs `doctree gc-cache [--all]`.
///
/// Purges stale `.cache/doctree.db.tmp.*` files (and `.cache/doctree.db`,
/// `-wal`, `-shm` when `--all` is passed) and prunes finished/stale agent
/// worktrees via [`WorktreeManager::prune_sessions`].
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be discovered/loaded, cache
/// cleanup fails, or worktree pruning fails (outside of non-Git directories).
pub fn run(global: &GlobalOpts, args: GcCacheArgs) -> Result<(), CliError> {
    let (root, config) = discover_workspace_config(global)?;
    let db_path = root.join(&config.database.sqlite_path);
    let mut removed_cache_files = purge_cache_files(&root, &db_path, args.all)?;
    removed_cache_files.sort();

    let session_cfg = SessionConfig {
        worktrees_dir: config.mcp.worktree_root,
        branch_prefix: config.mcp.branch_prefix,
        ..SessionConfig::default()
    };
    let manager = WorktreeManager::new(&root, session_cfg);
    let pruned_worktrees = match manager.prune_sessions(args.all) {
        Ok(pruned) => pruned,
        Err(GitError::NotARepository { .. }) => Vec::new(),
        Err(err) => return Err(CliError::from(err)),
    };

    let report = GcCacheReport {
        ok: true,
        all: args.all,
        removed_cache_files,
        pruned_worktrees,
    };

    if global.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!(
        "Garbage collection complete: removed {} cache file(s), pruned {} worktree(s).",
        report.removed_cache_files.len(),
        report.pruned_worktrees.len()
    );
    for file in &report.removed_cache_files {
        println!("  cache: {file}");
    }
    for session in &report.pruned_worktrees {
        println!("  worktree: {session}");
    }
    Ok(())
}

fn purge_cache_files(root: &Path, db_path: &Path, all: bool) -> Result<Vec<String>, CliError> {
    let Some(cache_dir) = db_path.parent() else {
        return Ok(Vec::new());
    };
    if !cache_dir.is_dir() {
        return Ok(Vec::new());
    }
    let Some(db_name) = db_path.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };

    let tmp_prefix = format!("{db_name}.tmp.");
    let wal_name = format!("{db_name}-wal");
    let shm_name = format!("{db_name}-shm");

    let mut removed = Vec::new();
    let entries = fs::read_dir(cache_dir).map_err(|err| {
        CliError::usage(format!(
            "failed to read cache directory '{}': {err}",
            cache_dir.display()
        ))
    })?;

    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            CliError::usage(format!(
                "failed to read cache entry in '{}': {err}",
                cache_dir.display()
            ))
        })?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        let is_tmp = name.starts_with(&tmp_prefix);
        let is_active_db = all && (name == db_name || name == wal_name || name == shm_name);

        if is_tmp || is_active_db {
            fs::remove_file(&path).map_err(|err| {
                CliError::usage(format!("failed to remove '{}': {err}", path.display()))
            })?;
            let display = path.strip_prefix(root).unwrap_or(&path);
            removed.push(path_to_posix(display));
        }
    }

    if all && cache_dir != root && fs::read_dir(cache_dir).is_ok_and(|mut it| it.next().is_none()) {
        let _ = fs::remove_dir(cache_dir);
    }

    Ok(removed)
}
