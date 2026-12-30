//! `doctree coverage` — report verification, orphan, suspect, and ratification metrics.

use doctree_store::StorageBackend;

use crate::util::{CliError, GlobalOpts, open_backend};

/// Runs `doctree coverage [--doc <slug>]`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be opened/synced or the query fails.
pub fn run(global: &GlobalOpts) -> Result<(), CliError> {
    let backend = open_backend(global)?;
    let report = backend.coverage_report(global.doc.as_deref())?;

    if global.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    match &report.doc {
        Some(doc) => println!("Coverage report for document '{doc}':"),
        None => println!("Coverage report for workspace:"),
    }
    println!("  Total items: {}", report.total_items);
    if !report.by_kind.is_empty() {
        let parts: Vec<String> = report
            .by_kind
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("  By kind: {}", parts.join(", "));
    }
    if !report.by_status.is_empty() {
        let parts: Vec<String> = report
            .by_status
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("  By status: {}", parts.join(", "));
    }
    println!("  Suspect links: {}", report.suspect_link_count);
    println!("  Unratified items: {}", report.unratified_count);
    println!(
        "  Missing verification: {}",
        report.missing_verification.len()
    );
    for id in &report.missing_verification {
        println!("    - {id}");
    }
    println!("  Orphan items: {}", report.orphan_items.len());
    for id in &report.orphan_items {
        println!("    - {id}");
    }
    Ok(())
}
