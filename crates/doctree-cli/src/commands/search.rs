//! `doctree search` — full-text FTS5 search over indexed items.

use std::str::FromStr;

use doctree_core::{ItemKind, ItemStatus};
use doctree_store::{SearchQuery, StorageBackend};

use crate::util::{CliError, GlobalOpts, open_backend};

/// Arguments for `doctree search`.
#[derive(Debug, Clone)]
pub struct SearchArgs {
    /// Free-text search query string.
    pub query: String,
    /// Optional item kind filter.
    pub kind: Option<String>,
    /// Optional tag filters (items must match all listed tags).
    pub tags: Vec<String>,
    /// Optional lifecycle status filter.
    pub status: Option<String>,
    /// Maximum number of hits to return.
    pub limit: usize,
    /// Starting offset for pagination.
    pub offset: usize,
}

/// Runs `doctree search <query> [--kind <kind>] [--tag <tag>] [--status <status>] [--limit <n>] [--offset <n>]`.
///
/// # Errors
///
/// Returns [`CliError`] if filters are invalid, the workspace cannot be
/// opened/synced, or the search query fails.
pub fn run(global: &GlobalOpts, args: &SearchArgs) -> Result<(), CliError> {
    let kind = args
        .kind
        .as_deref()
        .map(ItemKind::from_str)
        .transpose()
        .map_err(CliError::usage)?;
    let status = args
        .status
        .as_deref()
        .map(ItemStatus::from_str)
        .transpose()
        .map_err(CliError::usage)?;

    let mut tags = args.tags.clone();
    tags.sort();
    tags.dedup();

    let query = SearchQuery {
        query: args.query.clone(),
        doc: global.doc.clone(),
        kind,
        status,
        tags,
        limit: args.limit,
        offset: args.offset,
    };

    let backend = open_backend(global)?;
    let page = backend.search_items(&query)?;

    if global.json {
        println!("{}", serde_json::to_string_pretty(&page)?);
        return Ok(());
    }

    if page.hits.is_empty() {
        println!("No matching items found.");
        return Ok(());
    }

    let start = page.offset + 1;
    let end = page.offset + page.hits.len();
    println!("Search results ({start}-{end} of {}):", page.total);
    for hit in &page.hits {
        let num_prefix = hit
            .display_num
            .as_deref()
            .map_or_else(String::new, |n| format!("{n} "));
        println!(
            "  {} [{}:{}] {}{}",
            hit.id, hit.doc, hit.kind, num_prefix, hit.title
        );
        if let Some(snippet) = &hit.snippet
            && !snippet.is_empty()
        {
            println!("    {snippet}");
        }
    }
    if let Some(next_offset) = page.next_offset {
        println!("  (more results available; rerun with --offset {next_offset})");
    }
    Ok(())
}
