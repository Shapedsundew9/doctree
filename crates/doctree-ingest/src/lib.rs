//! Deterministic, pure-Rust mechanical document preprocessor for `doctree` ingestion.
//!
//! Converts HTML and Markdown source documents into structured, section-chunked
//! intermediate representations with boilerplate stripped, inline SVG and Mermaid
//! diagrams extracted, and canonical SHA-256 source hashes computed.

mod error;
mod html;
mod markdown;
mod model;
mod slice;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

pub use error::IngestError;
pub use model::{
    DiagramBlock, DiagramFormat, ExtractedBlock, ExtractedDocument, ExtractedSection,
    ExtractionStats, SectionSlice, SectionSummary, SourceFormat,
};
pub use slice::slice_section;

/// Extracts a source document from disk.
///
/// The canonical `source_hash` is computed over the exact raw bytes read from
/// `path`. When `format` is [`SourceFormat::Auto`], detection inspects the file
/// extension first and falls back to content sniffing.
///
/// # Errors
///
/// Returns [`IngestError::Io`] if the file cannot be read, or
/// [`IngestError::InvalidUtf8`] if its bytes are not valid UTF-8.
pub fn extract_file(path: &Path, format: SourceFormat) -> Result<ExtractedDocument, IngestError> {
    let display_path = to_posix_display(path);
    let raw = fs::read(path).map_err(|source| IngestError::Io {
        path: display_path.clone(),
        source,
    })?;
    let content = String::from_utf8(raw).map_err(|source| IngestError::InvalidUtf8 {
        path: display_path.clone(),
        source,
    })?;
    Ok(extract_str(&display_path, &content, format))
}

/// Extracts a source document from an in-memory UTF-8 string.
#[must_use]
pub fn extract_str(source_path: &str, content: &str, format: SourceFormat) -> ExtractedDocument {
    let raw_bytes = content.len();
    let source_hash = sha256_prefixed(content.as_bytes());
    let resolved = resolve_format(source_path, content, format);

    match resolved {
        SourceFormat::Html => {
            html::extract_html(source_path.to_string(), source_hash, raw_bytes, content)
        }
        SourceFormat::Markdown | SourceFormat::Auto => {
            markdown::extract_markdown(source_path.to_string(), source_hash, raw_bytes, content)
        }
    }
}

/// Resolves [`SourceFormat::Auto`] using the file extension and content sniffing.
#[must_use]
pub fn resolve_format(source_path: &str, content: &str, requested: SourceFormat) -> SourceFormat {
    match requested {
        SourceFormat::Html | SourceFormat::Markdown => return requested,
        SourceFormat::Auto => {}
    }

    if let Some(ext) = Path::new(source_path).extension().and_then(|e| e.to_str()) {
        match ext.to_ascii_lowercase().as_str() {
            "html" | "htm" => return SourceFormat::Html,
            "md" | "markdown" | "mdown" | "mkd" => return SourceFormat::Markdown,
            _ => {}
        }
    }

    sniff_format(content)
}

fn sniff_format(content: &str) -> SourceFormat {
    let trimmed = content.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    let head_len = trimmed.floor_char_boundary(trimmed.len().min(512));
    let head = trimmed[..head_len].to_ascii_lowercase();

    if head.starts_with("<!doctype html")
        || head.starts_with("<html")
        || head.starts_with("<head")
        || head.starts_with("<body")
        || head.starts_with("<main")
        || head.starts_with("<article")
        || head.starts_with("<section")
    {
        SourceFormat::Html
    } else {
        SourceFormat::Markdown
    }
}

/// Computes `sha256:<64-lowercase-hex>` over raw bytes.
#[must_use]
pub fn sha256_prefixed(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn to_posix_display(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.replace('\\', "/")
}
