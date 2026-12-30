//! `doctree new` — mint a unique Crockford Base32 ID and write a new item file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;

use doctree_core::{
    Authorship, CORE_ITEM_SCHEMA_FILE, Item, ItemKind, ItemStatus, OUTLINE_SCHEMA_FILE,
    OutlineNode, ReviewInfo, compute_normative_hash, format_item_toml, format_outline_toml,
    item_relative_path, mint_unique_id,
};
use serde::Serialize;

use crate::util::{
    CliError, GlobalOpts, discover_and_load, path_to_posix, relative_path_posix, write_file,
};

/// Arguments for `doctree new`.
#[derive(Debug, Clone)]
pub struct NewArgs {
    /// Semantic item kind (e.g., `invariant`, `requirement`, `verification`).
    pub kind: String,
    /// Concise item title.
    pub title: String,
    /// Normative claim statement.
    pub statement: String,
    /// Immutable origin author identity.
    pub author: String,
    /// Optional initial lifecycle status (defaults to `draft`).
    pub status: String,
    /// Optional outline node ID to append the new item ID to.
    pub section: Option<String>,
    /// Optional non-normative rationale.
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    pub notes: Option<String>,
    /// Optional tags.
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
struct NewItemReport {
    ok: bool,
    id: String,
    doc: String,
    kind: String,
    status: String,
    path: String,
    normative_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<String>,
}

/// Runs `doctree new`.
///
/// # Errors
///
/// Returns [`CliError`] if `--doc` is missing or unknown, inputs are invalid,
/// the requested `--section` does not exist, or writing files fails.
pub fn run(global: &GlobalOpts, args: &NewArgs) -> Result<(), CliError> {
    let doc_slug = global
        .doc
        .as_deref()
        .ok_or_else(|| CliError::usage("--doc <slug> is required for `doctree new`"))?;

    let kind = ItemKind::from_str(&args.kind).map_err(CliError::usage)?;
    let status = ItemStatus::from_str(&args.status).map_err(CliError::usage)?;

    let ws = discover_and_load(global)?;
    let doc = ws
        .document(doc_slug)
        .ok_or_else(|| CliError::usage(format!("document '{doc_slug}' not found in workspace")))?;

    if let Some(allowed) = &doc.config.allowed_kinds
        && !allowed.contains(&kind)
    {
        return Err(CliError::usage(format!(
            "item kind '{kind}' is not allowed in document '{doc_slug}'"
        )));
    }

    let existing_ids: BTreeSet<String> = ws
        .all_items()
        .into_iter()
        .map(|loaded| loaded.item.id.clone())
        .collect();

    let id = mint_unique_id(&doc.config.prefix, ws.config.id.length, &existing_ids)?;

    let mut tags = args.tags.clone();
    tags.sort();
    tags.dedup();

    let mut item = Item {
        schema_version: ws.config.project.schema_version.clone(),
        id: id.clone(),
        doc: doc_slug.to_owned(),
        kind,
        status,
        title: args.title.clone(),
        statement: args.statement.clone(),
        normative_notes: None,
        rationale: args.rationale.clone(),
        notes: args.notes.clone(),
        tags,
        review: None,
        authorship: Authorship {
            origin_author: args.author.clone(),
            contributors: Vec::new(),
            source_system: Some("human".to_owned()),
        },
        provenance: Vec::new(),
        links: Vec::new(),
        lifecycle: None,
        meta: None,
        ext: BTreeMap::new(),
    };

    let normative_hash = compute_normative_hash(&item, &ws.config);
    item.review = Some(ReviewInfo {
        normative_hash: Some(normative_hash.clone()),
        reviewed_hash: None,
        ratified_by: None,
        ratified_at: None,
    });

    // If --section is specified, validate and prepare updated outline before writing the item.
    let updated_outline = match &args.section {
        Some(section_id) => Some(prepare_outline_update(doc, section_id, &id, doc_slug)?),
        None => None,
    };

    let rel_item_path = item_relative_path(&doc.config.path, &id, ws.config.storage.shard_depth)?;
    let rel_item_dir = rel_item_path.parent().unwrap_or_else(|| Path::new(""));
    let item_schema_rel = relative_path_posix(
        rel_item_dir,
        Path::new(&format!(".doctree/schemas/{CORE_ITEM_SCHEMA_FILE}")),
    );
    let schema_directive = format!("#:schema {item_schema_rel}");
    let formatted_item = format_item_toml(&item, Some(&schema_directive));

    write_file(&ws.root.join(&rel_item_path), &formatted_item)?;
    if let Some(outline_toml) = updated_outline {
        write_file(&ws.root.join(&doc.outline_path), &outline_toml)?;
    }

    let rel_posix = path_to_posix(&rel_item_path);
    emit_new_report(
        global,
        &NewItemReport {
            ok: true,
            id,
            doc: doc_slug.to_owned(),
            kind: kind.as_str().to_owned(),
            status: status.as_str().to_owned(),
            path: rel_posix,
            normative_hash,
            section: args.section.clone(),
        },
    )
}

fn prepare_outline_update(
    doc: &doctree_core::LoadedDocument,
    section_id: &str,
    item_id: &str,
    doc_slug: &str,
) -> Result<String, CliError> {
    let mut outline = doc.outline.clone();
    if !append_item_to_section(&mut outline.nodes, section_id, item_id) {
        return Err(CliError::usage(format!(
            "outline section '{section_id}' not found in document '{doc_slug}'"
        )));
    }
    let directive = doc.outline_schema_directive.clone().unwrap_or_else(|| {
        let outline_dir = doc.outline_path.parent().unwrap_or_else(|| Path::new(""));
        let schema_rel = relative_path_posix(
            outline_dir,
            Path::new(&format!(".doctree/schemas/{OUTLINE_SCHEMA_FILE}")),
        );
        format!("#:schema {schema_rel}")
    });
    Ok(format_outline_toml(&outline, Some(&directive)))
}

fn emit_new_report(global: &GlobalOpts, report: &NewItemReport) -> Result<(), CliError> {
    if global.json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        println!("Created {} at {}", report.id, report.path);
        println!("  normative_hash: {}", report.normative_hash);
        if let Some(section_id) = &report.section {
            println!("  appended to outline section: {section_id}");
        }
    }
    Ok(())
}

fn append_item_to_section(nodes: &mut [OutlineNode], section_id: &str, item_id: &str) -> bool {
    for node in nodes {
        if node.id == section_id {
            if !node.items.iter().any(|existing| existing == item_id) {
                node.items.push(item_id.to_owned());
            }
            return true;
        }
        if append_item_to_section(&mut node.children, section_id, item_id) {
            return true;
        }
    }
    false
}
