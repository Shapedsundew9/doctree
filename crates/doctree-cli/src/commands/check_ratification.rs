//! `doctree check-ratification` — CI integrity gate for ratification fields.

use doctree_git::{RatificationViolation, check_ratification_integrity};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_workspace_config};

/// Arguments for `doctree check-ratification`.
#[derive(Debug, Clone)]
pub struct CheckRatificationArgs {
    /// Base Git ref to compare against `HEAD` (e.g., `main`).
    pub base: String,
}

#[derive(Debug, Serialize)]
struct CheckRatificationJsonOutput<'a> {
    ok: bool,
    base_ref: &'a str,
    head_ref: &'a str,
    branch: &'a str,
    is_agent_branch: bool,
    violation_count: usize,
    violations: &'a [RatificationViolation],
}

/// Runs `doctree check-ratification --base <ref>`.
///
/// Inspects `<base>..HEAD` via [`check_ratification_integrity`] using the
/// workspace's configured `mcp.branch_prefix` and `mcp.forbidden_fields`,
/// exiting non-zero with exact file/field/commit diagnostics when unauthorized
/// ratification modifications are detected.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be discovered/loaded, the Git
/// check fails, or any ratification violation is detected.
pub fn run(global: &GlobalOpts, args: &CheckRatificationArgs) -> Result<(), CliError> {
    let (root, config) = discover_workspace_config(global)?;
    let report = check_ratification_integrity(
        &root,
        &args.base,
        &config.mcp.branch_prefix,
        &config.mcp.forbidden_fields,
    )?;

    let ok = report.is_clean();

    if global.json {
        let output = CheckRatificationJsonOutput {
            ok,
            base_ref: &report.base_ref,
            head_ref: &report.head_ref,
            branch: &report.branch,
            is_agent_branch: report.is_agent_branch,
            violation_count: report.violations.len(),
            violations: &report.violations,
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
        if !ok {
            return Err(CliError::reported_failure());
        }
        return Ok(());
    }

    if ok {
        println!(
            "Ratification integrity check passed ({}..{}, branch '{}', 0 violations).",
            report.base_ref, report.head_ref, report.branch
        );
        return Ok(());
    }

    eprintln!(
        "Ratification integrity check failed ({} violation(s) on branch '{}', base '{}'):",
        report.violations.len(),
        report.branch,
        report.base_ref
    );
    for v in &report.violations {
        let commit_label = v.commit_sha.as_deref().unwrap_or("<branch-diff>");
        eprintln!(
            "  [{}] file={} field={} commit={}: {}",
            v.rule, v.file, v.field, commit_label, v.message
        );
    }
    Err(CliError::reported_failure())
}
