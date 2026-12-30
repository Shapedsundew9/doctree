//! `doctree approve-link` — human-only gate approving a traceability link edge.

use doctree_core::format_item_toml;
use serde::Serialize;

use crate::util::{
    CliError, GlobalOpts, discover_and_load, resolve_date, validate_signer, write_file,
};

/// Arguments for `doctree approve-link`.
#[derive(Debug, Clone)]
pub struct ApproveLinkArgs {
    /// Permanent ID of the source item owning the `[[links]]` edge.
    pub src: String,
    /// Relation name on the link edge (e.g., `verifies`, `verified_by`).
    pub relation: String,
    /// Permanent ID of the destination target item.
    pub dst: String,
    /// Human reviewer identity (e.g., `@qa-lead`).
    pub signer: String,
    /// Optional explicit approval date (`YYYY-MM-DD`); defaults to current UTC date.
    pub date: Option<String>,
}

#[derive(Debug, Serialize)]
struct ApproveLinkReport {
    ok: bool,
    src: String,
    relation: String,
    dst: String,
    path: String,
    target_hash: String,
    reviewed_by: String,
    reviewed_at: String,
    edges_updated: usize,
}

/// Runs `doctree approve-link <src> <relation> <dst> --signer <actor> [--date <YYYY-MM-DD>]`.
///
/// Advances `target_hash` to the destination item's current canonical
/// `normative_hash`, sets `reviewed_by` and `reviewed_at` on the matching
/// `[[links]]` edge(s) of `<src>`, and rewrites `<src>` canonically (preserving
/// any leading `#:schema` directive).
///
/// # Errors
///
/// Returns [`CliError`] if signer/date validation fails, the workspace cannot be
/// loaded, `<src>` or `<dst>` is missing, no matching edge exists, or writing
/// fails.
pub fn run(global: &GlobalOpts, args: &ApproveLinkArgs) -> Result<(), CliError> {
    let signer = validate_signer(&args.signer)?;
    let date = resolve_date(args.date.as_deref())?;
    let ws = discover_and_load(global)?;

    let src = if let Some(slug) = &global.doc {
        let doc = ws
            .document(slug)
            .ok_or_else(|| CliError::usage(format!("document '{slug}' not found in workspace")))?;
        doc.item_by_id(&args.src).ok_or_else(|| {
            CliError::usage(format!(
                "source item '{}' not found in document '{slug}'",
                args.src
            ))
        })?
    } else {
        ws.item(&args.src).ok_or_else(|| {
            CliError::usage(format!("source item '{}' not found in workspace", args.src))
        })?
    };

    let dst = ws.item(&args.dst).ok_or_else(|| {
        CliError::usage(format!(
            "destination item '{}' not found in workspace",
            args.dst
        ))
    })?;

    let target_hash = dst.normative_hash.clone();
    let mut item = src.item.clone();
    let mut edges_updated = 0usize;

    for link in &mut item.links {
        if link.relation == args.relation && link.target == args.dst {
            link.target_hash = Some(target_hash.clone());
            link.reviewed_by = Some(signer.to_owned());
            link.reviewed_at = Some(date.clone());
            edges_updated += 1;
        }
    }

    if edges_updated == 0 {
        return Err(CliError::usage(format!(
            "link '{}' --[{}]--> '{}' not found",
            args.src, args.relation, args.dst
        )));
    }

    let formatted = format_item_toml(&item, src.schema_directive.as_deref());
    write_file(&ws.root.join(&src.source_path), &formatted)?;

    let report = ApproveLinkReport {
        ok: true,
        src: src.item.id.clone(),
        relation: args.relation.clone(),
        dst: dst.item.id.clone(),
        path: src.source_path_posix(),
        target_hash,
        reviewed_by: signer.to_owned(),
        reviewed_at: date,
        edges_updated,
    };

    if global.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!(
        "Approved link {} --[{}]--> {} ({}) by {} on {}",
        report.src,
        report.relation,
        report.dst,
        report.path,
        report.reviewed_by,
        report.reviewed_at
    );
    println!("  target_hash: {}", report.target_hash);
    Ok(())
}
