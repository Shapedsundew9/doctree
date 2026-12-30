//! `doctree fmt` — canonical TOML formatter and optional normative hash refresher.

use doctree_core::{ReviewInfo, format_item_toml};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_and_load, write_file};

/// Arguments for `doctree fmt`.
#[derive(Debug, Clone, Copy)]
pub struct FmtArgs {
    /// Report formatting/hash drift and exit non-zero without writing files.
    pub check: bool,
    /// Recalculate `review.normative_hash` without touching `review.reviewed_hash`.
    pub update_hashes: bool,
}

#[derive(Debug, Serialize)]
struct FmtReport {
    ok: bool,
    mode: &'static str,
    checked: usize,
    changed_files: Vec<String>,
    updated_hashes: Vec<String>,
}

/// Runs `doctree fmt [--check] [--update-hashes]`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace fails to load, `--doc` is unknown,
/// files cannot be written, or `--check` detects drift.
pub fn run(global: &GlobalOpts, args: FmtArgs) -> Result<(), CliError> {
    let ws = discover_and_load(global)?;

    let docs: Vec<_> = if let Some(slug) = &global.doc {
        let doc = ws
            .document(slug)
            .ok_or_else(|| CliError::usage(format!("document '{slug}' not found in workspace")))?;
        vec![doc]
    } else {
        ws.documents.values().collect()
    };

    let mut checked = 0usize;
    let mut changed_files = Vec::new();
    let mut updated_hashes = Vec::new();

    for doc in docs {
        for loaded in &doc.items {
            checked += 1;
            let mut item = loaded.item.clone();
            let mut hash_updated = false;

            if args.update_hashes {
                let current_recorded = item
                    .review
                    .as_ref()
                    .and_then(|r| r.normative_hash.as_deref());
                if current_recorded != Some(loaded.normative_hash.as_str()) {
                    let review = item.review.get_or_insert_with(ReviewInfo::default);
                    review.normative_hash = Some(loaded.normative_hash.clone());
                    hash_updated = true;
                }
            }

            let formatted = format_item_toml(&item, loaded.schema_directive.as_deref());
            if formatted != loaded.raw {
                let rel = loaded.source_path_posix();
                changed_files.push(rel.clone());
                if hash_updated {
                    updated_hashes.push(rel);
                }
                if !args.check {
                    write_file(&ws.root.join(&loaded.source_path), &formatted)?;
                }
            }
        }
    }

    let ok = !args.check || changed_files.is_empty();
    let mode = if args.check { "check" } else { "write" };

    if global.json {
        let report = FmtReport {
            ok,
            mode,
            checked,
            changed_files,
            updated_hashes,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !ok {
            return Err(CliError::reported_failure());
        }
        return Ok(());
    }

    if args.check {
        if changed_files.is_empty() {
            println!("All {checked} item files are canonically formatted.");
        } else {
            eprintln!(
                "Formatting drift detected in {} of {checked} item files:",
                changed_files.len()
            );
            for file in &changed_files {
                eprintln!("  {file}");
            }
            return Err(CliError::reported_failure());
        }
    } else if changed_files.is_empty() {
        println!("All {checked} item files are already canonically formatted.");
    } else {
        println!(
            "Formatted {} of {checked} item files ({} hash(es) updated):",
            changed_files.len(),
            updated_hashes.len()
        );
        for file in &changed_files {
            println!("  {file}");
        }
    }

    Ok(())
}
