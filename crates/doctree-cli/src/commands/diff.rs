//! `doctree diff` — semantic diff between two Git refs (`<base>..<head>`).

use doctree_git::{RefDiffReport, diff_refs};

use crate::util::{CliError, GlobalOpts, discover_workspace_root};

/// Arguments for `doctree diff`.
#[derive(Debug, Clone)]
pub struct DiffArgs {
    /// Git ref range in `<base>..<head>` syntax.
    pub range: String,
}

/// Runs `doctree diff <base>..<head>`.
///
/// # Errors
///
/// Returns [`CliError`] if the range syntax is invalid, the workspace cannot be
/// discovered, or Git ref loading/diffing fails.
pub fn run(global: &GlobalOpts, args: &DiffArgs) -> Result<(), CliError> {
    let (base_ref, head_ref) = parse_ref_range(&args.range)?;
    let root = discover_workspace_root(global)?;
    let report = diff_refs(&root, base_ref, head_ref)?;

    if global.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    print_human_report(&report);
    Ok(())
}

fn parse_ref_range(range: &str) -> Result<(&str, &str), CliError> {
    let Some((base, head)) = range.split_once("..") else {
        return Err(CliError::usage(format!(
            "invalid diff range '{range}'; expected '<base>..<head>'"
        )));
    };
    if base.is_empty() || head.is_empty() || head.contains("..") {
        return Err(CliError::usage(format!(
            "invalid diff range '{range}'; expected '<base>..<head>'"
        )));
    }
    Ok((base, head))
}

fn print_human_report(report: &RefDiffReport) {
    let has_changes = !report.added.is_empty()
        || !report.removed.is_empty()
        || !report.modified_normative.is_empty()
        || !report.modified_cosmetic.is_empty()
        || !report.status_changed.is_empty()
        || !report.tombstoned.is_empty()
        || !report.links_added.is_empty()
        || !report.links_removed.is_empty();

    println!("Diff {}..{}", report.base_ref, report.head_ref);
    if !has_changes {
        println!("No semantic changes.");
        return;
    }

    println!(
        "Summary: +{} added, -{} removed, {} normative, {} cosmetic, {} status changed, {} tombstoned, +{} link(s), -{} link(s).",
        report.added.len(),
        report.removed.len(),
        report.modified_normative.len(),
        report.modified_cosmetic.len(),
        report.status_changed.len(),
        report.tombstoned.len(),
        report.links_added.len(),
        report.links_removed.len(),
    );

    print_summaries("Added", '+', &report.added);
    print_summaries("Removed", '-', &report.removed);
    print_field_changes("Normatively modified", &report.modified_normative);
    print_field_changes("Cosmetically modified", &report.modified_cosmetic);
    print_status_changes("Status changed", '!', &report.status_changed);
    print_status_changes("Tombstoned", '*', &report.tombstoned);
    print_links("Links added", '+', &report.links_added);
    print_links("Links removed", '-', &report.links_removed);
}

fn print_summaries(label: &str, marker: char, items: &[doctree_git::ItemRefSummary]) {
    if items.is_empty() {
        return;
    }
    println!("{label} ({}):", items.len());
    for item in items {
        println!(
            "  {marker} {} ({}, {}) {}",
            item.id, item.kind, item.status, item.title
        );
    }
}

fn print_field_changes(label: &str, changes: &[doctree_git::ItemChange]) {
    if changes.is_empty() {
        return;
    }
    println!("{label} ({}):", changes.len());
    for change in changes {
        println!(
            "  ~ {} {} (fields: {})",
            change.id,
            change.title,
            change.changed_fields.join(", ")
        );
    }
}

fn print_status_changes(label: &str, marker: char, changes: &[doctree_git::ItemChange]) {
    if changes.is_empty() {
        return;
    }
    println!("{label} ({}):", changes.len());
    for change in changes {
        println!(
            "  {marker} {} {}: {} -> {}",
            change.id, change.title, change.base_status, change.head_status
        );
    }
}

fn print_links(label: &str, marker: char, links: &[doctree_git::LinkChange]) {
    if links.is_empty() {
        return;
    }
    println!("{label} ({}):", links.len());
    for link in links {
        println!(
            "  {marker} {} --[{}]--> {}",
            link.src_id, link.relation, link.dst_id
        );
    }
}
