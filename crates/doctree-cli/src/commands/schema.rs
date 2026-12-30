//! `doctree schema export` — regenerate core JSON Schemas from Rust types.

use std::path::PathBuf;

use doctree_core::export_core_schemas;
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_workspace_root, path_to_posix};

#[derive(Debug, Serialize)]
struct SchemaExportReport {
    ok: bool,
    output_dir: String,
    files: Vec<String>,
}

/// Runs `doctree schema export [--out <dir>]`.
///
/// # Errors
///
/// Returns [`CliError`] if the output directory cannot be resolved or schema
/// export fails.
pub fn run_export(global: &GlobalOpts, out: Option<PathBuf>) -> Result<(), CliError> {
    let out_dir = match out {
        Some(dir) => dir,
        None => discover_workspace_root(global)?.join(".doctree/schemas"),
    };

    let written = export_core_schemas(&out_dir)?;
    let files: Vec<String> = written.iter().map(|p| path_to_posix(p)).collect();

    if global.json {
        let report = SchemaExportReport {
            ok: true,
            output_dir: path_to_posix(&out_dir),
            files,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Exported {} core JSON schemas to {}:",
            files.len(),
            out_dir.display()
        );
        for file in &files {
            println!("  {file}");
        }
    }

    Ok(())
}
