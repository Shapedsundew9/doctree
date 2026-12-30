//! `doctree init <dir>` — scaffold a new `doctree` workspace.

use std::fs;
use std::path::Path;

use doctree_core::{export_core_schemas, validate_prefix};
use serde::Serialize;

use crate::templates::{
    HARDWARE_EXT_SCHEMA, VERIFICATION_EXT_SCHEMA, default_config_toml, default_doc_toml,
    default_outline_toml,
};
use crate::util::{CliError, GlobalOpts, config_file_name, path_to_posix, write_file};

/// Arguments for `doctree init`.
#[derive(Debug, Clone)]
pub struct InitArgs {
    /// Target directory to initialize.
    pub dir: std::path::PathBuf,
    /// Optional project name (defaults to directory name).
    pub name: Option<String>,
    /// Optional initial document slug (defaults to global `--doc` or `"vision"`).
    pub doc_slug: Option<String>,
    /// Optional document ID prefix (defaults to `"PV"`).
    pub prefix: String,
}

#[derive(Debug, Serialize)]
struct InitReport {
    ok: bool,
    root: String,
    config: String,
    doc: String,
    prefix: String,
    created: Vec<String>,
}

/// Runs `doctree init`.
///
/// # Errors
///
/// Returns [`CliError`] if the workspace already contains `doctree.toml`, the
/// prefix/slug is invalid, or filesystem operations fail.
pub fn run(global: &GlobalOpts, args: &InitArgs) -> Result<(), CliError> {
    let dir = &args.dir;
    let config_path = dir.join(config_file_name());
    if config_path.exists() {
        return Err(CliError::usage(format!(
            "workspace already initialized: '{}' already exists",
            config_path.display()
        )));
    }

    let doc_slug = args
        .doc_slug
        .as_deref()
        .or(global.doc.as_deref())
        .unwrap_or("vision");
    if doc_slug.trim().is_empty() || doc_slug.contains('/') || doc_slug.contains('\\') {
        return Err(CliError::usage(format!(
            "invalid document slug '{doc_slug}'"
        )));
    }

    validate_prefix(&args.prefix)?;

    fs::create_dir_all(dir).map_err(|err| {
        CliError::usage(format!(
            "failed to create directory '{}': {err}",
            dir.display()
        ))
    })?;

    let project_name = args.name.clone().unwrap_or_else(|| {
        dir.file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("doctree-workspace")
            .to_owned()
    });

    let mut created = Vec::new();

    write_file(
        &config_path,
        &default_config_toml(&project_name, doc_slug, &args.prefix),
    )?;
    created.push(config_file_name().to_owned());

    let schemas_dir = dir.join(".doctree/schemas");
    let exported = export_core_schemas(&schemas_dir)?;
    for path in exported {
        created.push(rel_or_posix(dir, &path));
    }

    let hw_schema = schemas_dir.join("ext/hardware.schema.json");
    write_file(&hw_schema, HARDWARE_EXT_SCHEMA)?;
    created.push(rel_or_posix(dir, &hw_schema));

    let ver_schema = schemas_dir.join("ext/verification.schema.json");
    write_file(&ver_schema, VERIFICATION_EXT_SCHEMA)?;
    created.push(rel_or_posix(dir, &ver_schema));

    let doc_dir = dir.join("docs").join(doc_slug);
    let doc_toml_path = doc_dir.join("doc.toml");
    write_file(&doc_toml_path, &default_doc_toml(&args.prefix))?;
    created.push(rel_or_posix(dir, &doc_toml_path));

    let outline_title = format!("{} Document", title_case(doc_slug));
    let outline_path = doc_dir.join("outline.toml");
    write_file(
        &outline_path,
        &default_outline_toml(doc_slug, &outline_title),
    )?;
    created.push(rel_or_posix(dir, &outline_path));

    let items_dir = doc_dir.join("items");
    fs::create_dir_all(&items_dir).map_err(|err| {
        CliError::usage(format!(
            "failed to create directory '{}': {err}",
            items_dir.display()
        ))
    })?;
    created.push(rel_or_posix(dir, &items_dir));

    created.sort();

    if global.json {
        let report = InitReport {
            ok: true,
            root: path_to_posix(dir),
            config: config_file_name().to_owned(),
            doc: doc_slug.to_owned(),
            prefix: args.prefix.clone(),
            created,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Initialized doctree workspace '{}' (doc: {doc_slug}, prefix: {})",
            dir.display(),
            args.prefix
        );
        for rel in &created {
            println!("  created {rel}");
        }
    }

    Ok(())
}

fn rel_or_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map_or_else(|_| path_to_posix(path), path_to_posix)
}

fn title_case(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut s = first.to_uppercase().collect::<String>();
                    s.push_str(chars.as_str());
                    s
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
