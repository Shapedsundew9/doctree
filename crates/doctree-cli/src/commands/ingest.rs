//! `doctree ingest extract <file>` — mechanically preprocess HTML or Markdown sources.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::str::FromStr;

use doctree_ingest::{
    ExtractedDocument, ExtractionStats, SectionSummary, SourceFormat, extract_file,
};
use serde::Serialize;

use crate::util::{CliError, GlobalOpts, write_file};

/// Arguments for `doctree ingest extract`.
#[derive(Debug, Clone)]
pub struct ExtractArgs {
    /// Input HTML or Markdown source file.
    pub file: PathBuf,
    /// Input format override (`auto`, `html`, `markdown`).
    pub format: String,
    /// Optional single `section_id` to extract.
    pub section: Option<String>,
    /// Print only the section table of contents and byte-reduction statistics.
    pub toc: bool,
    /// Optional output file path (writes to stdout when omitted).
    pub out: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct TocOutput<'a> {
    source_path: &'a str,
    format: SourceFormat,
    title: Option<&'a str>,
    source_hash: &'a str,
    stats: &'a ExtractionStats,
    sections: Vec<SectionSummary>,
}

/// Runs `doctree ingest extract <file>` without requiring an active workspace.
///
/// # Errors
///
/// Returns [`CliError`] if the format is invalid, `--toc` and `--section` are
/// combined, the file cannot be read or decoded, the requested section is not
/// found, or writing `--out` fails.
pub fn run_extract(global: &GlobalOpts, args: &ExtractArgs) -> Result<(), CliError> {
    if args.toc && args.section.is_some() {
        return Err(CliError::usage(
            "--toc and --section cannot be used together",
        ));
    }

    let format = SourceFormat::from_str(&args.format).map_err(CliError::usage)?;
    let doc = extract_file(&args.file, format)?;

    let rendered = if args.toc {
        render_toc(&doc, global.json)?
    } else if let Some(section_id) = &args.section {
        let section = doc.find_section(section_id).ok_or_else(|| {
            CliError::usage(format!(
                "section '{section_id}' not found in '{}'",
                doc.source_path
            ))
        })?;
        if global.json {
            let mut json = serde_json::to_string_pretty(section)?;
            json.push('\n');
            json
        } else {
            ensure_trailing_newline(section.rendered_markdown.clone())
        }
    } else if global.json {
        let mut json = serde_json::to_string_pretty(&doc)?;
        json.push('\n');
        json
    } else {
        let combined = doc
            .sections
            .iter()
            .map(|s| s.rendered_markdown.trim_end())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        ensure_trailing_newline(combined)
    };

    if let Some(out_path) = &args.out {
        write_file(out_path, &rendered)?;
    } else {
        print!("{rendered}");
    }

    Ok(())
}

fn render_toc(doc: &ExtractedDocument, as_json: bool) -> Result<String, CliError> {
    if as_json {
        let payload = TocOutput {
            source_path: &doc.source_path,
            format: doc.format,
            title: doc.title.as_deref(),
            source_hash: &doc.source_hash,
            stats: &doc.stats,
            sections: doc.section_summaries(),
        };
        let mut json = serde_json::to_string_pretty(&payload)?;
        json.push('\n');
        return Ok(json);
    }

    let mut out = String::new();
    let _ = writeln!(out, "Source: {}", doc.source_path);
    let _ = writeln!(out, "Format: {}", doc.format.as_str());
    if let Some(title) = &doc.title {
        let _ = writeln!(out, "Title: {title}");
    }
    let _ = writeln!(out, "Hash: {}", doc.source_hash);
    let _ = writeln!(
        out,
        "Size: {} -> {} bytes ({:.1}% reduction)",
        doc.stats.raw_bytes, doc.stats.extracted_bytes, doc.stats.reduction_pct
    );
    let _ = writeln!(
        out,
        "Counts: {} sections, {} tables, {} code blocks, {} diagrams, {} images",
        doc.stats.section_count,
        doc.stats.table_count,
        doc.stats.code_block_count,
        doc.stats.diagram_count,
        doc.stats.image_count
    );
    out.push_str("\nSections:\n");
    for section in &doc.sections {
        let _ = writeln!(
            out,
            "  {}  [h{}] {} ({} bytes; {}t/{}c/{}d/{}i)",
            section.section_id,
            section.level,
            section.heading,
            section.approx_bytes,
            section.table_count,
            section.code_block_count,
            section.diagram_count,
            section.image_count
        );
    }
    Ok(out)
}

fn ensure_trailing_newline(mut s: String) -> String {
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s
}
