//! `doctree validate` — run full workspace integrity and coverage validation.

use doctree_core::{Diagnostic, SuspectLink, UnratifiedItem, ValidateOptions, validate_workspace};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_and_load};

/// Arguments for `doctree validate`.
#[derive(Debug, Clone, Copy)]
pub struct ValidateArgs {
    /// Treat `review.normative_hash` mismatches as errors.
    pub strict: bool,
    /// Enforce `validation.require_verification_for` coverage policy.
    pub check_coverage: bool,
}

#[derive(Debug, Serialize)]
struct ValidateJsonOutput<'a> {
    ok: bool,
    error_count: usize,
    warning_count: usize,
    diagnostics: &'a [Diagnostic],
    suspect_links: &'a [SuspectLink],
    unratified_items: &'a [UnratifiedItem],
}

/// Runs `doctree validate [--strict] [--check-coverage]`.
///
/// # Errors
///
/// Returns [`CliError`] if loading fails or any validation errors are reported.
pub fn run(global: &GlobalOpts, args: ValidateArgs) -> Result<(), CliError> {
    let ws = discover_and_load(global)?;
    let report = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: args.strict,
            check_coverage: args.check_coverage,
        },
    );

    let ok = report.is_valid();
    let error_count = report.error_count();
    let warning_count = report.warning_count();

    if global.json {
        let output = ValidateJsonOutput {
            ok,
            error_count,
            warning_count,
            diagnostics: &report.diagnostics,
            suspect_links: &report.suspect_links,
            unratified_items: &report.unratified_items,
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
        if !ok {
            return Err(CliError::reported_failure());
        }
        return Ok(());
    }

    for diag in &report.diagnostics {
        eprintln!("{diag}");
    }

    if !report.suspect_links.is_empty() {
        eprintln!("Suspect links ({}):", report.suspect_links.len());
        for link in &report.suspect_links {
            eprintln!(
                "  {} --[{}]--> {} (recorded {}, current {})",
                link.source_id,
                link.relation,
                link.target_id,
                link.recorded_hash,
                link.current_target_hash
            );
        }
    }

    if !report.unratified_items.is_empty() {
        eprintln!(
            "Unratified active items ({}):",
            report.unratified_items.len()
        );
        for item in &report.unratified_items {
            eprintln!(
                "  {} ({}): current {}, reviewed {}",
                item.item_id,
                item.file,
                item.normative_hash,
                item.reviewed_hash.as_deref().unwrap_or("<none>")
            );
        }
    }

    if ok {
        println!(
            "Validation passed ({error_count} errors, {warning_count} warnings, {} suspect links, {} unratified).",
            report.suspect_links.len(),
            report.unratified_items.len()
        );
        Ok(())
    } else {
        eprintln!("Validation failed ({error_count} errors, {warning_count} warnings).");
        Err(CliError::reported_failure())
    }
}
