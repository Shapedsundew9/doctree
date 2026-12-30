//! Deterministic Markdown and standalone offline HTML renderer for `doctree`.
//!
//! All output is compiled strictly from a [`LoadedWorkspace`] (`outline.toml` +
//! validated items) through `minijinja` templates with zero volatile metadata
//! (no timestamps, hostnames, absolute filesystem paths, or unordered maps).

pub mod context;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use doctree_core::{LoadedDocument, LoadedWorkspace, RenderTarget};
use minijinja::syntax::SyntaxConfig;
use minijinja::value::Serde;
use minijinja::{AutoEscape, Environment, UndefinedBehavior, Value};
use thiserror::Error;

pub use context::{
    DocumentContext, ItemContext, LifecycleContext, LinkContext, LinkRefContext, SectionContext,
    TableCellContext, TableColumnContext, TableRowContext, TombstoneContext,
    build_document_context, build_section_context_doc, resolve_dotted_path,
};

/// Embedded default Markdown template.
pub const DEFAULT_MARKDOWN_TEMPLATE: &str = include_str!("templates/markdown.jinja");

/// Embedded default standalone offline HTML template.
pub const DEFAULT_HTML_TEMPLATE: &str = include_str!("templates/html.jinja");

/// Workspace-relative directory searched for custom template overrides.
pub const WORKSPACE_TEMPLATES_DIR: &str = ".doctree/templates";

/// Options controlling document and section rendering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderOptions {
    /// Include `draft` items in rendered output (hidden by default per Spec §3).
    pub include_drafts: bool,
}

/// Structured errors returned by the rendering pipeline.
#[derive(Debug, Error)]
pub enum RenderError {
    /// Requested document slug does not exist in the workspace.
    #[error("document '{slug}' not found in workspace")]
    DocumentNotFound {
        /// Missing document slug.
        slug: String,
    },
    /// Requested outline node ID does not exist in the document.
    #[error("outline node '{node_id}' not found in document '{doc}'")]
    NodeNotFound {
        /// Document slug.
        doc: String,
        /// Missing outline node ID.
        node_id: String,
    },
    /// Failed to read a custom template override or `.doctree/templates/` directory.
    #[error("failed to read template '{path}': {message}")]
    TemplateIo {
        /// Configured or workspace-relative template path.
        path: String,
        /// Underlying I/O error message.
        message: String,
    },
    /// Failed to compile a `minijinja` template.
    #[error("failed to compile template '{template}': {source}")]
    TemplateCompile {
        /// Logical template name.
        template: String,
        /// Underlying `minijinja` error.
        #[source]
        source: minijinja::Error,
    },
    /// Failed to render a `minijinja` template.
    #[error("failed to render template '{template}': {source}")]
    TemplateRender {
        /// Logical template name.
        template: String,
        /// Underlying `minijinja` error.
        #[source]
        source: minijinja::Error,
    },
}

/// Renders `doc_slug` for the requested [`RenderTarget`] (`Markdown` or `Html`).
///
/// # Errors
///
/// Returns [`RenderError`] if the document is missing or template loading,
/// compilation, or rendering fails.
pub fn render_document(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    target: RenderTarget,
    options: &RenderOptions,
) -> Result<String, RenderError> {
    let ctx = build_document_context(workspace, doc_slug, options)?;
    let doc = workspace
        .document(doc_slug)
        .ok_or_else(|| RenderError::DocumentNotFound {
            slug: doc_slug.to_owned(),
        })?;
    render_with_target(&workspace.root, doc, target, &ctx)
}

/// Renders `doc_slug` as deterministic Markdown.
///
/// # Errors
///
/// Returns [`RenderError`] if the document is missing or template rendering fails.
pub fn render_markdown(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    options: &RenderOptions,
) -> Result<String, RenderError> {
    render_document(workspace, doc_slug, RenderTarget::Markdown, options)
}

/// Renders `doc_slug` as standalone, offline deterministic HTML.
///
/// # Errors
///
/// Returns [`RenderError`] if the document is missing or template rendering fails.
pub fn render_html(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    options: &RenderOptions,
) -> Result<String, RenderError> {
    render_document(workspace, doc_slug, RenderTarget::Html, options)
}

/// Renders a deterministic Markdown preview for a single outline node (`node_id`).
///
/// Designed for reuse by Milestone 2's MCP `render_preview` tool.
///
/// # Errors
///
/// Returns [`RenderError`] if the document or outline node is missing, or if
/// template rendering fails.
pub fn render_section_preview(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    node_id: &str,
    options: &RenderOptions,
) -> Result<String, RenderError> {
    let ctx = build_section_context_doc(workspace, doc_slug, node_id, options)?;
    let doc = workspace
        .document(doc_slug)
        .ok_or_else(|| RenderError::DocumentNotFound {
            slug: doc_slug.to_owned(),
        })?;
    render_with_target(&workspace.root, doc, RenderTarget::Markdown, &ctx)
}

fn render_with_target(
    workspace_root: &Path,
    doc: &LoadedDocument,
    target: RenderTarget,
    ctx: &DocumentContext,
) -> Result<String, RenderError> {
    let (template_name, target_key, default_source) = match target {
        RenderTarget::Markdown => ("markdown.jinja", "markdown", DEFAULT_MARKDOWN_TEMPLATE),
        RenderTarget::Html => ("html.jinja", "html", DEFAULT_HTML_TEMPLATE),
    };

    let mut templates = load_auxiliary_templates(workspace_root)?;
    let primary_source = resolve_primary_template(
        workspace_root,
        doc,
        target_key,
        template_name,
        default_source,
    )?;
    templates.insert(template_name.to_owned(), primary_source);

    let mut env = Environment::new();
    env.set_auto_escape_callback(move |_| match target {
        RenderTarget::Markdown => AutoEscape::None,
        RenderTarget::Html => AutoEscape::Html,
    });
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    let syntax = SyntaxConfig::builder()
        .trim_blocks(true)
        .lstrip_blocks(true)
        .build()
        .map_err(|source| RenderError::TemplateCompile {
            template: template_name.to_owned(),
            source,
        })?;
    env.set_syntax(syntax);
    env.add_filter("md_cell", filter_md_cell);
    env.add_filter("md_inline", filter_md_inline);
    env.add_filter("md_block", filter_md_block);
    env.add_filter("html_rich", filter_html_rich);

    for (name, source) in &templates {
        env.add_template_owned(name.clone(), source.clone())
            .map_err(|source| RenderError::TemplateCompile {
                template: name.clone(),
                source,
            })?;
    }

    let tmpl = env
        .get_template(template_name)
        .map_err(|source| RenderError::TemplateCompile {
            template: template_name.to_owned(),
            source,
        })?;

    let rendered = tmpl
        .render(Serde(ctx))
        .map_err(|source| RenderError::TemplateRender {
            template: template_name.to_owned(),
            source,
        })?;

    Ok(normalize_output(
        &rendered,
        target == RenderTarget::Markdown,
    ))
}

fn resolve_primary_template(
    workspace_root: &Path,
    doc: &LoadedDocument,
    target_key: &str,
    template_name: &str,
    default_source: &str,
) -> Result<String, RenderError> {
    let configured = doc
        .config
        .render
        .templates
        .get(target_key)
        .or_else(|| doc.config.render.templates.get(template_name));

    if let Some(rel_path) = configured {
        let full_path = workspace_root.join(rel_path);
        return fs::read_to_string(&full_path).map_err(|err| RenderError::TemplateIo {
            path: rel_path.clone(),
            message: err.to_string(),
        });
    }

    let conventional_rel = format!("{WORKSPACE_TEMPLATES_DIR}/{template_name}");
    let conventional_path = workspace_root.join(&conventional_rel);
    if conventional_path.is_file() {
        return fs::read_to_string(&conventional_path).map_err(|err| RenderError::TemplateIo {
            path: conventional_rel,
            message: err.to_string(),
        });
    }

    Ok(default_source.to_owned())
}

fn load_auxiliary_templates(
    workspace_root: &Path,
) -> Result<BTreeMap<String, String>, RenderError> {
    let dir = workspace_root.join(WORKSPACE_TEMPLATES_DIR);
    let mut out = BTreeMap::new();
    if !dir.is_dir() {
        return Ok(out);
    }

    let entries = fs::read_dir(&dir).map_err(|err| RenderError::TemplateIo {
        path: WORKSPACE_TEMPLATES_DIR.to_owned(),
        message: err.to_string(),
    })?;

    let mut files = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|err| RenderError::TemplateIo {
            path: WORKSPACE_TEMPLATES_DIR.to_owned(),
            message: err.to_string(),
        })?;
        let path = entry.path();
        if path.is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            files.push((name.to_owned(), path));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, path) in files {
        if Path::new(&name).extension().and_then(|e| e.to_str()) != Some("jinja") {
            continue;
        }
        let content = fs::read_to_string(&path).map_err(|err| RenderError::TemplateIo {
            path: format!("{WORKSPACE_TEMPLATES_DIR}/{name}"),
            message: err.to_string(),
        })?;
        out.insert(name, content);
    }

    Ok(out)
}

fn filter_md_cell(value: &str) -> String {
    let collapsed = collapse_whitespace_lines(value);
    collapsed.replace('|', "\\|")
}

fn filter_md_inline(value: &str) -> String {
    collapse_whitespace_lines(value)
}

#[derive(Debug, PartialEq, Eq)]
enum RichSegment {
    Prose(String),
    Fence {
        fence_char: char,
        fence_len: usize,
        info: String,
        code: String,
    },
}

fn parse_opening_fence(line: &str) -> Option<(char, usize, &str)> {
    let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
    if leading_spaces > 3 {
        return None;
    }
    let rest = &line[leading_spaces..];
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let fence_len = rest.chars().take_while(|c| *c == first).count();
    if fence_len < 3 {
        return None;
    }
    let info = rest[fence_len..].trim();
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, fence_len, info))
}

fn is_closing_fence(line: &str, fence_char: char, min_len: usize) -> bool {
    let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
    if leading_spaces > 3 {
        return false;
    }
    let rest = &line[leading_spaces..];
    let count = rest.chars().take_while(|c| *c == fence_char).count();
    count >= min_len && rest[count..].trim_matches([' ', '\t']).is_empty()
}

fn parse_rich_segments(value: &str) -> Vec<RichSegment> {
    let lf = value.replace("\r\n", "\n").replace('\r', "\n");
    let mut segments = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut lines = lf.lines();

    while let Some(line) = lines.next() {
        if let Some((fence_char, fence_len, info)) = parse_opening_fence(line) {
            if !prose_lines.is_empty() {
                segments.push(RichSegment::Prose(prose_lines.join("\n")));
                prose_lines.clear();
            }
            let mut code_lines = Vec::new();
            for code_line in lines.by_ref() {
                if is_closing_fence(code_line, fence_char, fence_len) {
                    break;
                }
                code_lines.push(code_line);
            }
            segments.push(RichSegment::Fence {
                fence_char,
                fence_len,
                info: info.to_owned(),
                code: code_lines.join("\n"),
            });
        } else {
            prose_lines.push(line);
        }
    }

    if !prose_lines.is_empty() {
        segments.push(RichSegment::Prose(prose_lines.join("\n")));
    }

    segments
}

fn split_paragraphs(prose: &str) -> Vec<Vec<&str>> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<&str> = Vec::new();

    for line in prose.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }

    paragraphs
}

fn is_simple_single_paragraph(segments: &[RichSegment]) -> bool {
    match segments {
        [] => true,
        [RichSegment::Prose(text)] => split_paragraphs(text).len() <= 1,
        _ => false,
    }
}

/// Renders prose and fenced code/Mermaid blocks cleanly inside Markdown list items.
///
/// Single-paragraph text with no fenced code blocks collapses identically to
/// `md_inline` so existing fixtures stay byte-identical. Multi-paragraph text or
/// fenced code blocks preserve line breaks with deterministic indentation
/// (defaulting to 2 spaces for top-level list items).
fn filter_md_block(value: &str, indent: Option<usize>) -> String {
    let segments = parse_rich_segments(value);
    if is_simple_single_paragraph(&segments) {
        return collapse_whitespace_lines(value);
    }

    let pad = " ".repeat(indent.unwrap_or(2));
    let mut chunks: Vec<String> = Vec::new();
    let mut starts_with_block = false;

    for segment in segments {
        match segment {
            RichSegment::Prose(text) => {
                for para in split_paragraphs(&text) {
                    let is_first = chunks.is_empty();
                    let rendered = para
                        .iter()
                        .enumerate()
                        .map(|(idx, line)| {
                            let trimmed = line.trim_end_matches([' ', '\t']);
                            if is_first && idx == 0 {
                                trimmed.trim_start().to_owned()
                            } else {
                                format!("{pad}{}", trimmed.trim_start())
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    chunks.push(rendered);
                }
            }
            RichSegment::Fence {
                fence_char,
                fence_len,
                info,
                code,
            } => {
                if chunks.is_empty() {
                    starts_with_block = true;
                }
                let fence = std::iter::repeat_n(fence_char, fence_len).collect::<String>();
                let mut lines = Vec::new();
                if info.is_empty() {
                    lines.push(format!("{pad}{fence}"));
                } else {
                    lines.push(format!("{pad}{fence}{info}"));
                }
                if !code.is_empty() {
                    for code_line in code.lines() {
                        if code_line.is_empty() {
                            lines.push(String::new());
                        } else {
                            lines.push(format!("{pad}{}", code_line.trim_end_matches([' ', '\t'])));
                        }
                    }
                }
                lines.push(format!("{pad}{fence}"));
                chunks.push(lines.join("\n"));
            }
        }
    }

    if chunks.is_empty() {
        return String::new();
    }

    let joined = chunks.join("\n\n");
    if starts_with_block {
        format!("\n\n{joined}")
    } else {
        joined
    }
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            '/' => out.push_str("&#x2f;"),
            other => out.push(other),
        }
    }
    out
}

fn sanitize_code_lang(info: &str) -> Option<String> {
    let token = info.split_whitespace().next()?;
    let sanitized: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if sanitized.is_empty() {
        None
    } else {
        Some(sanitized)
    }
}

/// Renders prose and fenced code/Mermaid blocks as offline, deterministic, XSS-safe HTML.
///
/// Every non-tag character of prose and fenced block contents is strictly
/// HTML-escaped before constructing the safe markup string.
fn filter_html_rich(value: &str) -> Value {
    let segments = parse_rich_segments(value);
    if is_simple_single_paragraph(&segments) {
        let lf = value.replace("\r\n", "\n").replace('\r', "\n");
        let trimmed = lf.trim_matches('\n');
        return Value::from_safe_string(escape_html(trimmed));
    }

    let mut html = String::new();
    for segment in segments {
        match segment {
            RichSegment::Prose(text) => {
                for para in split_paragraphs(&text) {
                    let body = para
                        .iter()
                        .map(|line| escape_html(line.trim_end_matches([' ', '\t'])))
                        .collect::<Vec<_>>()
                        .join("\n");
                    html.push_str("<p>");
                    html.push_str(&body);
                    html.push_str("</p>");
                }
            }
            RichSegment::Fence { info, code, .. } => {
                let lang = sanitize_code_lang(&info);
                let escaped_code = escape_html(&code);
                if lang.as_deref() == Some("mermaid") {
                    html.push_str(
                        "<figure class=\"diagram-block\" data-diagram=\"mermaid\"><figcaption>Mermaid Diagram</figcaption><pre class=\"code-block\"><code class=\"language-mermaid\">",
                    );
                    html.push_str(&escaped_code);
                    html.push_str("</code></pre></figure>");
                } else if let Some(lang) = lang {
                    html.push_str("<pre class=\"code-block\"><code class=\"language-");
                    html.push_str(&lang);
                    html.push_str("\">");
                    html.push_str(&escaped_code);
                    html.push_str("</code></pre>");
                } else {
                    html.push_str("<pre class=\"code-block\"><code>");
                    html.push_str(&escaped_code);
                    html.push_str("</code></pre>");
                }
            }
        }
    }

    Value::from_safe_string(html)
}

fn collapse_whitespace_lines(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_output(raw: &str, collapse_blank_lines: bool) -> String {
    let lf = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = Vec::new();
    let mut prev_blank = false;

    for line in lf.lines() {
        let trimmed = line.trim_end_matches([' ', '\t']);
        if trimmed.is_empty() {
            if !lines.is_empty() && (!collapse_blank_lines || !prev_blank) {
                lines.push("");
            }
            prev_blank = true;
        } else {
            lines.push(trimmed);
            prev_blank = false;
        }
    }

    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }

    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }
}
