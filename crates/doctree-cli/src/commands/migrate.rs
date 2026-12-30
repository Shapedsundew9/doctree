//! `doctree migrate` — run idempotent workspace schema migrations.

use doctree_core::{MigrationReport, migrate_workspace};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_workspace_root};

/// Arguments for `doctree migrate`.
#[derive(Debug, Clone)]
pub struct MigrateArgs {
    /// Target schema version (e.g., `"1.0"`).
    pub to: String,
    /// Preview migrations without modifying files on disk.
    pub dry_run: bool,
}

#[derive(Debug, Serialize)]
struct MigrateJsonOutput {
    ok: bool,
    #[serde(flatten)]
    report: MigrationReport,
}

/// Runs `doctree migrate --to <version> [--dry-run]`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be discovered or migration fails.
pub fn run(global: &GlobalOpts, args: &MigrateArgs) -> Result<(), CliError> {
    let root = discover_workspace_root(global)?;
    let report = migrate_workspace(&root, &args.to, args.dry_run)?;

    if global.json {
        let output = MigrateJsonOutput { ok: true, report };
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    let mode = if report.dry_run { " (dry-run)" } else { "" };
    if report.items_migrated == 0 && report.files_changed.is_empty() {
        println!(
            "Workspace already at schema version '{}'{mode} ({} item(s) checked, 0 changes).",
            report.target_version, report.items_checked
        );
        return Ok(());
    }

    println!(
        "Migration to '{}'{mode}: {} item(s) checked, {} migrated, {} file(s) changed:",
        report.target_version,
        report.items_checked,
        report.items_migrated,
        report.files_changed.len()
    );
    for file in &report.files_changed {
        println!("  {file}");
    }
    Ok(())
}
