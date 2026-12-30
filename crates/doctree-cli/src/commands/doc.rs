//! `doctree doc new <slug>` — scaffold a new document inside an existing workspace.

use std::fs;
use std::path::Path;
use std::str::FromStr;

use doctree_core::{
    DocumentProfile, NewDocumentRequest, ValidateOptions, discover_root,
    load_workspace_with_config, plan_document_scaffold, validate_workspace,
};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, write_file};

/// Arguments for `doctree doc new`.
#[derive(Debug, Clone)]
pub struct DocNewArgs {
    /// Unique lowercase document slug.
    pub slug: String,
    /// Required permanent neutral ID prefix (`^[A-Z][A-Z0-9]{1,5}$`).
    pub prefix: String,
    /// Optional human-readable document title (defaults to title-cased slug).
    pub title: Option<String>,
    /// Optional authoring and validation profile.
    pub profile: Option<String>,
    /// Optional workspace-relative document directory (defaults to `docs/<slug>`).
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
struct DocNewReport {
    ok: bool,
    slug: String,
    prefix: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<DocumentProfile>,
    path: String,
    doc_toml: String,
    outline_toml: String,
    items_dir: String,
    added_relations: Vec<String>,
}

/// Runs `doctree doc new <slug>`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace cannot be discovered, inputs fail
/// validation/uniqueness/path-safety checks, target files already exist, I/O
/// fails, or post-scaffold workspace validation reports errors.
pub fn run_new(global: &GlobalOpts, args: &DocNewArgs) -> Result<(), CliError> {
    let profile = match args.profile.as_deref() {
        Some(raw) => Some(DocumentProfile::from_str(raw).map_err(CliError::usage)?),
        None => None,
    };

    let cwd = std::env::current_dir()
        .map_err(|err| CliError::usage(format!("failed to read current directory: {err}")))?;
    let discovered = discover_root(global.config.as_deref(), global.root.as_deref(), &cwd)?;
    let raw_config = fs::read_to_string(&discovered.config_path).map_err(|err| {
        CliError::usage(format!(
            "failed to read '{}': {err}",
            discovered.config_path.display()
        ))
    })?;

    let plan = plan_document_scaffold(
        &raw_config,
        &NewDocumentRequest {
            slug: args.slug.clone(),
            prefix: args.prefix.clone(),
            title: args.title.clone(),
            profile,
            path: args.path.clone(),
        },
    )?;

    ensure_confined_destination(&discovered.root, &plan.rel_path)?;

    let doc_toml_abs = discovered.root.join(&plan.doc_toml_path);
    let outline_toml_abs = discovered.root.join(&plan.outline_toml_path);
    let items_dir_abs = discovered.root.join(&plan.items_dir_path);

    if doc_toml_abs.exists() {
        return Err(CliError::usage(format!(
            "refusing to overwrite existing file '{}'",
            plan.doc_toml_path
        )));
    }
    if outline_toml_abs.exists() {
        return Err(CliError::usage(format!(
            "refusing to overwrite existing file '{}'",
            plan.outline_toml_path
        )));
    }

    write_file(&doc_toml_abs, &plan.doc_toml)?;
    write_file(&outline_toml_abs, &plan.outline_toml)?;
    fs::create_dir_all(&items_dir_abs).map_err(|err| {
        CliError::usage(format!(
            "failed to create directory '{}': {err}",
            items_dir_abs.display()
        ))
    })?;
    write_file(&discovered.config_path, &plan.updated_config_toml)?;

    let ws = load_workspace_with_config(&discovered.root, &discovered.config_path)?;
    let validation = validate_workspace(
        &ws,
        &ValidateOptions {
            strict: false,
            check_coverage: false,
        },
    );
    if !validation.is_valid() {
        let messages: Vec<String> = validation
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect();
        return Err(CliError::usage(format!(
            "workspace validation failed after scaffolding '{}':\n{}",
            plan.slug,
            messages.join("\n")
        )));
    }

    let report = DocNewReport {
        ok: true,
        slug: plan.slug,
        prefix: plan.prefix,
        title: plan.title,
        profile: plan.profile,
        path: plan.rel_path,
        doc_toml: plan.doc_toml_path,
        outline_toml: plan.outline_toml_path,
        items_dir: plan.items_dir_path,
        added_relations: plan.added_relations,
    };

    emit_doc_new_report(global, &report)
}

fn emit_doc_new_report(global: &GlobalOpts, report: &DocNewReport) -> Result<(), CliError> {
    if global.json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        println!(
            "Created document '{}' (prefix: {}, path: {})",
            report.slug, report.prefix, report.path
        );
        if let Some(p) = report.profile {
            println!("  profile: {}", p.as_str());
        }
        println!("  created {}", report.doc_toml);
        println!("  created {}", report.outline_toml);
        println!("  created {}/", report.items_dir);
        if !report.added_relations.is_empty() {
            println!(
                "  added link relations: {}",
                report.added_relations.join(", ")
            );
        }
    }

    Ok(())
}

fn ensure_confined_destination(root: &Path, rel_path: &str) -> Result<(), CliError> {
    let canonical_root = fs::canonicalize(root).map_err(|err| {
        CliError::usage(format!(
            "failed to resolve workspace root '{}': {err}",
            root.display()
        ))
    })?;

    let mut current = root.to_path_buf();
    for segment in rel_path.split('/') {
        current.push(segment);
        if current.exists() {
            let resolved = fs::canonicalize(&current).map_err(|err| {
                CliError::usage(format!(
                    "failed to resolve destination '{}': {err}",
                    current.display()
                ))
            })?;
            if !resolved.starts_with(&canonical_root) {
                return Err(CliError::usage(format!(
                    "document path '{rel_path}' escapes workspace root"
                )));
            }
        }
    }
    Ok(())
}
