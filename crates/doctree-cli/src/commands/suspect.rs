//! `doctree suspect` — list suspect links from the SQLite read model.

use doctree_store::{StorageBackend, SuspectLinkRecord};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, open_backend};

/// Arguments for `doctree suspect`.
#[derive(Debug, Clone, Copy)]
pub struct SuspectArgs {
    /// Maximum number of suspect links to return.
    pub limit: usize,
    /// Starting offset for pagination.
    pub offset: usize,
}

#[derive(Debug, Serialize)]
struct SuspectJsonOutput<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc: Option<&'a str>,
    count: usize,
    limit: usize,
    offset: usize,
    suspect_links: &'a [SuspectLinkRecord],
}

/// Runs `doctree suspect [--doc <slug>] [--limit <n>] [--offset <n>]`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be opened/synced or the query fails.
pub fn run(global: &GlobalOpts, args: SuspectArgs) -> Result<(), CliError> {
    let backend = open_backend(global)?;
    let links = backend.list_suspect_links(global.doc.as_deref(), args.limit, args.offset)?;

    if global.json {
        let output = SuspectJsonOutput {
            ok: true,
            doc: global.doc.as_deref(),
            count: links.len(),
            limit: args.limit,
            offset: args.offset,
            suspect_links: &links,
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    if links.is_empty() {
        if let Some(doc) = &global.doc {
            println!("No suspect links found in document '{doc}'.");
        } else {
            println!("No suspect links found.");
        }
        return Ok(());
    }

    println!("Suspect links ({}):", links.len());
    for link in &links {
        println!(
            "  {} --[{}]--> {} (recorded {}, current {})",
            link.src_id, link.relation, link.dst_id, link.target_hash, link.current_target_hash
        );
    }
    Ok(())
}
