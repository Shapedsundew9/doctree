//! Read-only source document extraction MCP tools (`prepare_source_document`,
//! `read_source_section`) backed by `doctree-ingest`.
//!
//! Both tools are registered in **both** read-only and read-write server modes.
//! Every input path is strictly confined to the canonical workspace root,
//! excluding internal metadata directories (`.git/`, `.cache/`, `.worktrees/`)
//! and enforcing a 16 MiB raw input size ceiling.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use doctree_ingest::{
    DiagramBlock, ExtractedBlock, ExtractedDocument, ExtractedSection, SectionSlice, SourceFormat,
    extract_file, slice_section,
};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::envelope::{serialized_len, wrap_envelope};
use crate::server::{DoctreeMcpServer, McpServerError};

/// Maximum raw source file size accepted by ingestion tools (16 MiB).
pub const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;

/// Workspace-internal directory names forbidden as source inputs.
const FORBIDDEN_INTERNAL_DIRS: &[&str] = &[".git", ".cache", ".worktrees"];

/// Maximum number of available `section_id`s echoed in a missing-section error hint.
const MAX_SECTION_HINT_COUNT: usize = 50;

/// Extra byte headroom reserved for numeric width growth of `bytes_returned` / `next_offset`
/// when computing an initial slice budget.
const FRAMING_DIGIT_HEADROOM: usize = 16;

/// Source format hint accepted by `prepare_source_document` and `read_source_section`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormatParam {
    /// Detect HTML vs Markdown from file extension, falling back to content sniffing.
    #[default]
    Auto,
    /// Parse strictly as HTML5.
    Html,
    /// Parse strictly as CommonMark / GFM Markdown.
    Markdown,
}

impl From<SourceFormatParam> for SourceFormat {
    fn from(value: SourceFormatParam) -> Self {
        match value {
            SourceFormatParam::Auto => Self::Auto,
            SourceFormatParam::Html => Self::Html,
            SourceFormatParam::Markdown => Self::Markdown,
        }
    }
}

/// Parameters for `prepare_source_document`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PrepareSourceDocumentParams {
    /// Workspace-relative POSIX path to an HTML or Markdown source document.
    pub path: String,
    /// Optional format override (`auto`, `html`, or `markdown`; defaults to `auto`).
    #[serde(default)]
    pub format: Option<SourceFormatParam>,
}

/// Parameters for `read_source_section`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReadSourceSectionParams {
    /// Workspace-relative POSIX path to an HTML or Markdown source document.
    pub path: String,
    /// Deterministic section identifier returned by `prepare_source_document`.
    pub section_id: String,
    /// Optional format override (`auto`, `html`, or `markdown`; defaults to `auto`).
    #[serde(default)]
    pub format: Option<SourceFormatParam>,
    /// Starting UTF-8 byte offset within the section's normalized Markdown (defaults to `0`).
    #[serde(default)]
    pub offset: Option<usize>,
    /// Maximum Markdown bytes to return in this slice (clamped to `mcp.max_response_bytes`
    /// minus JSON envelope framing overhead).
    #[serde(default)]
    pub max_bytes: Option<usize>,
}

/// Resolves and strictly confines a caller-supplied source path to `workspace_root`.
///
/// Rejects:
/// - empty or whitespace-only paths,
/// - null bytes (`\0`),
/// - leading `/` or `\`,
/// - Windows drive prefixes (e.g. `C:...`),
/// - parent-directory traversal (`..`),
/// - symlinks resolving outside the canonical workspace root,
/// - paths inside internal directories (`.git/`, `.cache/`, `.worktrees/`), both
///   logically and after canonical symlink resolution,
/// - non-file paths (e.g. directories), and
/// - raw files larger than [`MAX_SOURCE_BYTES`] (16 MiB).
///
/// Returns `(canonical_path, normalized_relative_posix_path)`.
///
/// # Errors
///
/// Returns [`McpServerError::InvalidInput`] on any confinement, type, or size violation,
/// [`McpServerError::NotFound`] if the path does not exist inside the workspace, or
/// [`McpServerError::Io`] on unexpected filesystem errors.
pub fn resolve_workspace_source_path(
    workspace_root: &Path,
    raw_path: &str,
) -> Result<(PathBuf, String), McpServerError> {
    let parts = parse_safe_relative_segments(raw_path)?;
    let normalized_rel = parts.join("/");
    let canonical_root = workspace_root
        .canonicalize()
        .map_err(|source| McpServerError::Io {
            path: workspace_root.to_path_buf(),
            source,
        })?;

    let mut joined = canonical_root.clone();
    for part in &parts {
        joined.push(part);
    }

    let canonical_target = match joined.canonicalize() {
        Ok(path) => path,
        Err(source) if source.kind() == ErrorKind::NotFound => {
            return Err(McpServerError::NotFound(format!(
                "source file not found: {normalized_rel}"
            )));
        }
        Err(source) => {
            return Err(McpServerError::Io {
                path: joined,
                source,
            });
        }
    };

    let rel_canonical = canonical_target
        .strip_prefix(&canonical_root)
        .map_err(|_| {
            McpServerError::InvalidInput(format!(
                "invalid source path '{raw_path}': resolved path escapes workspace root"
            ))
        })?;

    for comp in rel_canonical.components() {
        if let Component::Normal(name) = comp
            && let Some(name_str) = name.to_str()
            && FORBIDDEN_INTERNAL_DIRS.contains(&name_str)
        {
            return Err(McpServerError::InvalidInput(format!(
                "invalid source path '{raw_path}': resolved path enters internal directory '{name_str}'"
            )));
        }
    }

    let meta = fs::metadata(&canonical_target).map_err(|source| McpServerError::Io {
        path: canonical_target.clone(),
        source,
    })?;
    if !meta.is_file() {
        return Err(McpServerError::InvalidInput(format!(
            "invalid source path '{raw_path}': target is not a regular file"
        )));
    }
    if meta.len() > MAX_SOURCE_BYTES as u64 {
        return Err(McpServerError::InvalidInput(format!(
            "source file '{normalized_rel}' exceeds maximum size of {MAX_SOURCE_BYTES} bytes ({} bytes)",
            meta.len()
        )));
    }

    Ok((canonical_target, normalized_rel))
}

fn parse_safe_relative_segments(raw_path: &str) -> Result<Vec<String>, McpServerError> {
    if raw_path.is_empty() || raw_path.trim().is_empty() {
        return Err(McpServerError::InvalidInput(
            "source path must not be empty".to_owned(),
        ));
    }
    if raw_path.contains('\0') {
        return Err(McpServerError::InvalidInput(format!(
            "invalid source path '{raw_path}': null bytes are not allowed"
        )));
    }
    if raw_path.starts_with('/') || raw_path.starts_with('\\') {
        return Err(McpServerError::InvalidInput(format!(
            "invalid source path '{raw_path}': absolute paths are not allowed"
        )));
    }
    let bytes = raw_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(McpServerError::InvalidInput(format!(
            "invalid source path '{raw_path}': Windows drive prefixes are not allowed"
        )));
    }

    let replaced = raw_path.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(McpServerError::InvalidInput(format!(
                "invalid source path '{raw_path}': parent directory traversal ('..') is not allowed"
            )));
        }
        if FORBIDDEN_INTERNAL_DIRS.contains(&seg) {
            return Err(McpServerError::InvalidInput(format!(
                "invalid source path '{raw_path}': access to internal directory '{seg}' is not allowed"
            )));
        }
        parts.push(seg.to_owned());
    }

    if parts.is_empty() {
        return Err(McpServerError::InvalidInput(format!(
            "invalid source path '{raw_path}': path resolves to workspace root"
        )));
    }

    Ok(parts)
}

#[tool_router(router = ingest_tool_router, vis = "pub")]
impl DoctreeMcpServer {
    /// Mechanically extracts a source document's TOC, SHA-256 hash, and byte-reduction stats.
    #[tool(
        name = "prepare_source_document",
        description = "Mechanically extract a workspace-relative HTML or Markdown source document into a section table of contents, canonical source SHA-256 hash, and byte-reduction statistics without modifying any files.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn prepare_source_document(
        &self,
        Parameters(params): Parameters<PrepareSourceDocumentParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let format = SourceFormat::from(params.format.unwrap_or_default());
        let raw_path = params.path;
        let res = self
            .run_blocking(move |srv| {
                let doc = load_source_document(srv.root(), &raw_path, format)?;
                Ok(json!({
                    "source_path": doc.source_path,
                    "format": doc.format,
                    "title": doc.title,
                    "source_hash": doc.source_hash,
                    "stats": doc.stats,
                    "sections": doc.section_summaries(),
                }))
            })
            .await;
        match res {
            Ok(value) => self.wrap_tool_json(&value, None),
            Err(err) => Ok(err.into_call_tool_error()),
        }
    }

    /// Reads a paginated, envelope-bounded Markdown slice of an extracted source section.
    #[tool(
        name = "read_source_section",
        description = "Read a paginated, UTF-8-safe normalized Markdown slice of a section from a workspace-relative HTML or Markdown source document, including diagram metadata and continuation offset bounded by mcp.max_response_bytes.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    pub async fn read_source_section(
        &self,
        Parameters(params): Parameters<ReadSourceSectionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let format = SourceFormat::from(params.format.unwrap_or_default());
        let raw_path = params.path;
        let section_id = params.section_id;
        let offset = params.offset.unwrap_or(0);
        let requested_max_bytes = params.max_bytes;

        let res = self
            .run_blocking(move |srv| {
                let max_response_bytes = srv.max_response_bytes();
                let doc = load_source_document(srv.root(), &raw_path, format)?;
                let section = doc.find_section(&section_id).ok_or_else(|| {
                    McpServerError::NotFound(missing_section_message(&doc, &section_id))
                })?;

                build_section_envelope(
                    &doc,
                    section,
                    offset,
                    requested_max_bytes,
                    max_response_bytes,
                )
            })
            .await;

        match res {
            Ok(envelope) => Ok(CallToolResult::structured(envelope)),
            Err(err) => Ok(err.into_call_tool_error()),
        }
    }
}

fn load_source_document(
    workspace_root: &Path,
    raw_path: &str,
    format: SourceFormat,
) -> Result<ExtractedDocument, McpServerError> {
    let (canonical_path, normalized_rel) = resolve_workspace_source_path(workspace_root, raw_path)?;
    let mut doc = extract_file(&canonical_path, format)
        .map_err(|err| McpServerError::InvalidInput(err.to_string()))?;
    // Always report the normalized workspace-relative path rather than the absolute host path.
    doc.source_path = normalized_rel;
    Ok(doc)
}

fn missing_section_message(doc: &ExtractedDocument, requested: &str) -> String {
    let available: Vec<&str> = doc
        .sections
        .iter()
        .take(MAX_SECTION_HINT_COUNT)
        .map(|s| s.section_id.as_str())
        .collect();
    let suffix = if doc.sections.len() > MAX_SECTION_HINT_COUNT {
        format!(", ... ({} total)", doc.sections.len())
    } else {
        String::new()
    };
    format!(
        "section not found: '{requested}' in '{}'. Available section_ids: [{}{suffix}]",
        doc.source_path,
        available.join(", ")
    )
}

fn collect_diagrams(section: &ExtractedSection) -> Vec<&DiagramBlock> {
    section
        .blocks
        .iter()
        .filter_map(|block| match block {
            ExtractedBlock::Diagram(diagram) => Some(diagram),
            _ => None,
        })
        .collect()
}

fn compose_section_payload(
    doc: &ExtractedDocument,
    section: &ExtractedSection,
    diagrams: &[&DiagramBlock],
    slice: &SectionSlice,
    diagrams_omitted: bool,
) -> Value {
    let mut payload = json!({
        "source_path": doc.source_path,
        "source_hash": doc.source_hash,
        "section_id": slice.section_id,
        "heading": slice.heading,
        "excerpt_locator": slice.excerpt_locator,
        "offset": slice.offset,
        "next_offset": slice.next_offset,
        "total_bytes": slice.total_bytes,
        "truncated": slice.truncated,
        "table_count": section.table_count,
        "code_block_count": section.code_block_count,
        "diagrams": diagrams,
        "content_markdown": slice.content_markdown,
    });
    if diagrams_omitted && let Some(obj) = payload.as_object_mut() {
        obj.insert("diagrams_omitted".to_owned(), Value::Bool(true));
    }
    payload
}

/// Builds an envelope guaranteed to fit within `max_response_bytes` while keeping
/// `content_markdown` and `next_offset` exactly consistent for byte-for-byte pagination.
fn build_section_envelope(
    doc: &ExtractedDocument,
    section: &ExtractedSection,
    offset: usize,
    requested_max_bytes: Option<usize>,
    max_response_bytes: usize,
) -> Result<Value, McpServerError> {
    let all_diagrams = collect_diagrams(section);
    let empty_slice = slice_section(section, offset, 0);

    // Measure framing overhead with full diagram metadata first; if metadata alone
    // exceeds `max_response_bytes`, omit diagram details so pagination can still proceed.
    let (diagrams, diagrams_omitted, empty_env_len) = {
        let with_diagrams =
            compose_section_payload(doc, section, &all_diagrams, &empty_slice, false);
        let with_env = wrap_envelope(&with_diagrams, usize::MAX, None)?;
        let with_len = serialized_len(&with_env)?;
        if with_len <= max_response_bytes || all_diagrams.is_empty() {
            (all_diagrams, false, with_len)
        } else {
            let empty_diagrams: Vec<&DiagramBlock> = Vec::new();
            let without_diagrams =
                compose_section_payload(doc, section, &empty_diagrams, &empty_slice, true);
            let without_env = wrap_envelope(&without_diagrams, usize::MAX, None)?;
            let without_len = serialized_len(&without_env)?;
            (empty_diagrams, true, without_len)
        }
    };

    if empty_env_len > max_response_bytes {
        let fallback =
            compose_section_payload(doc, section, &diagrams, &empty_slice, diagrams_omitted);
        return Ok(wrap_envelope(&fallback, max_response_bytes, None)?);
    }

    let available_budget =
        max_response_bytes.saturating_sub(empty_env_len + FRAMING_DIGIT_HEADROOM);
    let max_budget = requested_max_bytes.map_or(available_budget, |req| req.min(available_budget));

    let try_slice = |budget: usize| -> Result<(SectionSlice, Value, usize), McpServerError> {
        let slice = slice_section(section, offset, budget);
        let payload = compose_section_payload(doc, section, &diagrams, &slice, diagrams_omitted);
        let env = wrap_envelope(&payload, usize::MAX, None)?;
        let len = serialized_len(&env)?;
        Ok((slice, env, len))
    };

    let (initial_slice, initial_env, initial_len) = try_slice(max_budget)?;
    if initial_len <= max_response_bytes {
        ensure_progress_if_capped(&initial_slice, max_response_bytes)?;
        return Ok(initial_env);
    }

    // JSON escaping (e.g., quotes, backslashes, newlines, control chars) can expand raw
    // Markdown bytes up to 6x in JSON. Binary-search the largest raw slice budget whose
    // serialized envelope fits strictly within `max_response_bytes`.
    let mut lo = 0usize;
    let mut hi = initial_slice.content_markdown.len().saturating_sub(1);
    let mut best: Option<(SectionSlice, Value)> = None;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let (candidate_slice, candidate_env, candidate_len) = try_slice(mid)?;
        if candidate_len <= max_response_bytes {
            best = Some((candidate_slice, candidate_env));
            if mid == hi {
                break;
            }
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }

    let (chosen_slice, chosen_env) = if let Some(pair) = best {
        pair
    } else {
        let (zero_slice, zero_env, _) = try_slice(0)?;
        (zero_slice, zero_env)
    };

    ensure_progress_if_capped(&chosen_slice, max_response_bytes)?;
    Ok(chosen_env)
}

fn ensure_progress_if_capped(
    slice: &SectionSlice,
    max_response_bytes: usize,
) -> Result<(), McpServerError> {
    if slice.truncated
        && slice.content_markdown.is_empty()
        && slice.next_offset == Some(slice.offset)
    {
        return Err(McpServerError::InvalidInput(format!(
            "cannot make pagination progress at offset {} in section '{}' within max_bytes / max_response_bytes ({max_response_bytes} bytes)",
            slice.offset, slice.section_id
        )));
    }
    Ok(())
}
