//! `doctree ratify` — human-only ratification gate advancing `review.reviewed_hash`.

use doctree_core::{ReviewInfo, format_item_toml};
use serde::Serialize;

use crate::util::{
    CliError, GlobalOpts, discover_and_load, resolve_date, validate_signer, write_file,
};

/// Arguments for `doctree ratify`.
#[derive(Debug, Clone)]
pub struct RatifyArgs {
    /// Permanent ID of the item to ratify.
    pub id: String,
    /// Human signer identity (e.g., `@lead-architect`).
    pub signer: String,
    /// Optional explicit ratification date (`YYYY-MM-DD`); defaults to current UTC date.
    pub date: Option<String>,
}

#[derive(Debug, Serialize)]
struct RatifyReport {
    ok: bool,
    id: String,
    doc: String,
    path: String,
    normative_hash: String,
    reviewed_hash: String,
    ratified_by: String,
    ratified_at: String,
}

/// Runs `doctree ratify <id> --signer <actor> [--date <YYYY-MM-DD>]`.
///
/// Recomputes the item's canonical normative hash, records it in both
/// `review.normative_hash` and `review.reviewed_hash`, sets `review.ratified_by`
/// and `review.ratified_at`, and rewrites the canonically formatted TOML file
/// (preserving any leading `#:schema` directive).
///
/// # Errors
///
/// Returns [`CliError`] if signer/date validation fails, the workspace cannot be
/// loaded, the item ID is not found, or writing the file fails.
pub fn run(global: &GlobalOpts, args: &RatifyArgs) -> Result<(), CliError> {
    let signer = validate_signer(&args.signer)?;
    let date = resolve_date(args.date.as_deref())?;
    let ws = discover_and_load(global)?;

    let loaded = if let Some(slug) = &global.doc {
        let doc = ws
            .document(slug)
            .ok_or_else(|| CliError::usage(format!("document '{slug}' not found in workspace")))?;
        doc.item_by_id(&args.id).ok_or_else(|| {
            CliError::usage(format!("item '{}' not found in document '{slug}'", args.id))
        })?
    } else {
        ws.item(&args.id)
            .ok_or_else(|| CliError::usage(format!("item '{}' not found in workspace", args.id)))?
    };

    let normative_hash = loaded.normative_hash.clone();
    let mut item = loaded.item.clone();
    let review = item.review.get_or_insert_with(ReviewInfo::default);
    review.normative_hash = Some(normative_hash.clone());
    review.reviewed_hash = Some(normative_hash.clone());
    review.ratified_by = Some(signer.to_owned());
    review.ratified_at = Some(date.clone());

    let formatted = format_item_toml(&item, loaded.schema_directive.as_deref());
    write_file(&ws.root.join(&loaded.source_path), &formatted)?;

    let report = RatifyReport {
        ok: true,
        id: item.id,
        doc: loaded.doc.clone(),
        path: loaded.source_path_posix(),
        normative_hash: normative_hash.clone(),
        reviewed_hash: normative_hash,
        ratified_by: signer.to_owned(),
        ratified_at: date,
    };

    if global.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!(
        "Ratified {} ({}) by {} on {}",
        report.id, report.path, report.ratified_by, report.ratified_at
    );
    println!("  reviewed_hash: {}", report.reviewed_hash);
    Ok(())
}
