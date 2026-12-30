//! `doctree render` — deterministic Markdown and standalone HTML compiler.

use std::fs;
use std::path::Path;

use doctree_core::RenderTarget;
use doctree_render::{RenderOptions, render_document};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, discover_and_load, path_to_posix, write_file};

/// Arguments for `doctree render`.
#[derive(Debug, Clone)]
pub struct RenderArgs {
    /// Compare rendered bytes against files on disk without writing.
    pub check: bool,
    /// Include `draft` items in rendered output.
    pub include_drafts: bool,
    /// Optional explicit render targets (e.g., `markdown`, `html`).
    pub targets: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
struct RenderFileResult {
    doc: String,
    target: &'static str,
    path: String,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct RenderReport {
    ok: bool,
    mode: &'static str,
    files: Vec<RenderFileResult>,
}

/// Runs `doctree render [--check] [--include-drafts] [--targets markdown,html]`.
///
/// # Errors
///
/// Returns [`CliError`] if target parsing fails, workspace loading or rendering
/// fails, or `--check` detects missing/drifted output files.
pub fn run(global: &GlobalOpts, args: &RenderArgs) -> Result<(), CliError> {
    let ws = discover_and_load(global)?;
    let explicit_targets = args.targets.as_deref().map(parse_targets).transpose()?;

    let docs: Vec<_> = if let Some(slug) = &global.doc {
        let doc = ws
            .document(slug)
            .ok_or_else(|| CliError::usage(format!("document '{slug}' not found in workspace")))?;
        vec![doc]
    } else {
        ws.documents.values().collect()
    };

    let render_opts = RenderOptions {
        include_drafts: args.include_drafts,
    };

    let mut results = Vec::new();
    let mut drifted = false;

    for doc in docs {
        let targets = explicit_targets
            .as_deref()
            .unwrap_or(&doc.config.render.targets);

        for &target in targets {
            let rendered = render_document(&ws, &doc.slug, target, &render_opts)?;
            let (target_name, ext) = match target {
                RenderTarget::Markdown => ("markdown", "md"),
                RenderTarget::Html => ("html", "html"),
            };

            let rel_path =
                Path::new(&doc.config.render.output_dir).join(format!("{}.{ext}", doc.slug));
            let abs_path = ws.root.join(&rel_path);
            let rel_posix = path_to_posix(&rel_path);

            let status = if args.check {
                match fs::read(&abs_path) {
                    Ok(existing) if existing == rendered.as_bytes() => "up_to_date",
                    Ok(_) => {
                        drifted = true;
                        "drifted"
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        drifted = true;
                        "missing"
                    }
                    Err(err) => {
                        return Err(CliError::usage(format!(
                            "failed to read '{}': {err}",
                            abs_path.display()
                        )));
                    }
                }
            } else {
                let unchanged =
                    fs::read(&abs_path).is_ok_and(|existing| existing == rendered.as_bytes());
                if unchanged {
                    "unchanged"
                } else {
                    write_file(&abs_path, &rendered)?;
                    "written"
                }
            };

            results.push(RenderFileResult {
                doc: doc.slug.clone(),
                target: target_name,
                path: rel_posix,
                status,
            });
        }
    }

    let ok = !args.check || !drifted;
    let mode = if args.check { "check" } else { "write" };
    emit_render_report(global, args.check, ok, mode, results)
}

fn emit_render_report(
    global: &GlobalOpts,
    is_check: bool,
    ok: bool,
    mode: &'static str,
    results: Vec<RenderFileResult>,
) -> Result<(), CliError> {
    if global.json {
        let report = RenderReport {
            ok,
            mode,
            files: results,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !ok {
            return Err(CliError::reported_failure());
        }
        return Ok(());
    }

    if is_check {
        if ok {
            println!("All {} rendered artifacts are up to date.", results.len());
        } else {
            eprintln!("Render drift detected:");
            for file in results
                .iter()
                .filter(|f| f.status == "drifted" || f.status == "missing")
            {
                eprintln!("  {} ({})", file.path, file.status);
            }
            return Err(CliError::reported_failure());
        }
    } else {
        println!("Rendered {} artifact(s):", results.len());
        for file in &results {
            println!("  {} ({})", file.path, file.status);
        }
    }

    Ok(())
}

fn parse_targets(raw: &[String]) -> Result<Vec<RenderTarget>, CliError> {
    let mut out = Vec::new();
    for value in raw {
        let target = match value.trim().to_ascii_lowercase().as_str() {
            "markdown" | "md" => RenderTarget::Markdown,
            "html" => RenderTarget::Html,
            other => {
                return Err(CliError::usage(format!(
                    "unsupported render target '{other}'; expected 'markdown' or 'html'"
                )));
            }
        };
        if !out.contains(&target) {
            out.push(target);
        }
    }
    if out.is_empty() {
        return Err(CliError::usage(
            "at least one render target must be specified",
        ));
    }
    Ok(out)
}
