//! CommonMark / GFM Markdown extractor using `pulldown-cmark`.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::model::{DiagramFormat, ExtractedDocument, SourceFormat};
use crate::slice::{DocumentBuilder, collapse_whitespace, normalize_code_block};

/// Extracts a structured document from a Markdown string.
#[must_use]
pub(crate) fn extract_markdown(
    source_path: String,
    source_hash: String,
    raw_bytes: usize,
    content: &str,
) -> ExtractedDocument {
    let (frontmatter_title, body) = strip_frontmatter(content);
    let mut title = frontmatter_title;
    let mut builder = DocumentBuilder::new();

    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(body, options);

    let mut state = MdState::default();

    for event in parser {
        match event {
            Event::Start(tag) => state.on_start(tag),
            Event::End(tag_end) => state.on_end(tag_end, &mut builder, &mut title),
            Event::Text(text) => state.on_text(&text),
            Event::Code(code) => state.on_inline_code(&code),
            Event::SoftBreak => state.on_break(false),
            Event::HardBreak => state.on_break(true),
            Event::TaskListMarker(checked) => {
                state.on_text(if checked { "[x] " } else { "[ ] " });
            }
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Rule
            | Event::FootnoteReference(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_) => {}
        }
    }

    builder.finish(
        source_path,
        SourceFormat::Markdown,
        title,
        source_hash,
        raw_bytes,
    )
}

#[derive(Default)]
struct MdState {
    heading: Option<(u8, String)>,
    paragraph: Option<String>,
    code_block: Option<(Option<String>, String)>,
    blockquote_depth: usize,
    blockquote_kind: String,
    blockquote_buf: String,
    list_stack: Vec<ListFrame>,
    table: Option<TableState>,
    image: Option<ImageState>,
}

struct ListFrame {
    ordered: bool,
    depth: usize,
    items: Vec<String>,
    current_item: Option<String>,
}

#[derive(Default)]
struct TableState {
    in_head: bool,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: Option<String>,
}

struct ImageState {
    src: String,
    title: Option<String>,
    alt: String,
}

impl MdState {
    fn on_start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.heading = Some((level as u8, String::new()));
            }
            Tag::Paragraph => {
                if self.list_stack.is_empty() && self.blockquote_depth == 0 {
                    self.paragraph = Some(String::new());
                } else if self.blockquote_depth > 0 && !self.blockquote_buf.is_empty() {
                    self.blockquote_buf.push('\n');
                } else if let Some(frame) = self.list_stack.last_mut()
                    && let Some(cur) = frame.current_item.as_mut()
                    && !cur.is_empty()
                {
                    cur.push(' ');
                }
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(str::to_ascii_lowercase),
                    CodeBlockKind::Indented => None,
                };
                self.code_block = Some((lang, String::new()));
            }
            Tag::BlockQuote(kind) => {
                if self.blockquote_depth == 0 {
                    self.blockquote_kind = kind
                        .map_or("blockquote", |k| match k {
                            pulldown_cmark::BlockQuoteKind::Note => "note",
                            pulldown_cmark::BlockQuoteKind::Tip => "tip",
                            pulldown_cmark::BlockQuoteKind::Important => "important",
                            pulldown_cmark::BlockQuoteKind::Warning => "warning",
                            pulldown_cmark::BlockQuoteKind::Caution => "caution",
                        })
                        .to_string();
                    self.blockquote_buf.clear();
                }
                self.blockquote_depth += 1;
            }
            Tag::List(start_num) => {
                let depth = self.list_stack.len();
                self.list_stack.push(ListFrame {
                    ordered: start_num.is_some(),
                    depth,
                    items: Vec::new(),
                    current_item: None,
                });
            }
            Tag::Item => {
                if let Some(frame) = self.list_stack.last_mut() {
                    frame.current_item = Some(String::new());
                }
            }
            Tag::Table(_) => {
                self.table = Some(TableState::default());
            }
            Tag::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.in_head = true;
                    t.current_row.clear();
                }
            }
            Tag::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    t.current_row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    t.current_cell = Some(String::new());
                }
            }
            Tag::Image {
                dest_url, title, ..
            } => {
                let title_opt = (!title.is_empty()).then(|| title.to_string());
                self.image = Some(ImageState {
                    src: dest_url.to_string(),
                    title: title_opt,
                    alt: String::new(),
                });
            }
            _ => {}
        }
    }

    fn on_end(
        &mut self,
        tag_end: TagEnd,
        builder: &mut DocumentBuilder,
        title: &mut Option<String>,
    ) {
        match tag_end {
            TagEnd::Heading(_) => {
                if let Some((level, raw)) = self.heading.take() {
                    let cleaned = collapse_whitespace(&raw);
                    if !cleaned.is_empty() {
                        if level == 1 && title.is_none() {
                            *title = Some(cleaned.clone());
                        }
                        builder.start_section(level, &cleaned);
                    }
                }
            }
            TagEnd::Paragraph => {
                if let Some(raw) = self.paragraph.take() {
                    builder.push_paragraph(&collapse_whitespace(&raw));
                }
            }
            TagEnd::CodeBlock => {
                if let Some((lang, raw)) = self.code_block.take() {
                    let code = normalize_code_block(&raw);
                    if lang
                        .as_deref()
                        .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
                    {
                        builder.push_diagram(
                            DiagramFormat::Mermaid,
                            None,
                            Some(code),
                            Vec::new(),
                            0,
                        );
                    } else {
                        builder.push_code_block(lang, code);
                    }
                }
            }
            TagEnd::BlockQuote(_) => {
                self.blockquote_depth = self.blockquote_depth.saturating_sub(1);
                if self.blockquote_depth == 0 {
                    let text = std::mem::take(&mut self.blockquote_buf);
                    let kind = std::mem::take(&mut self.blockquote_kind);
                    let normalized = text
                        .lines()
                        .map(collapse_whitespace)
                        .collect::<Vec<_>>()
                        .join("\n");
                    builder.push_callout(kind, &normalized);
                }
            }
            TagEnd::Item => {
                if let Some(frame) = self.list_stack.last_mut() {
                    flush_list_item(frame);
                }
            }
            TagEnd::List(_) => {
                if let Some(frame) = self.list_stack.pop() {
                    if let Some(parent) = self.list_stack.last_mut() {
                        flush_list_item(parent);
                        parent.items.extend(frame.items);
                    } else {
                        builder.push_list(frame.ordered, frame.items);
                    }
                }
            }
            TagEnd::TableCell => {
                if let Some(t) = self.table.as_mut()
                    && let Some(cell) = t.current_cell.take()
                {
                    t.current_row.push(collapse_whitespace(&cell));
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.headers = std::mem::take(&mut t.current_row);
                    t.in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let row = std::mem::take(&mut t.current_row);
                    if !row.is_empty() {
                        t.rows.push(row);
                    }
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    builder.push_table(None, t.headers, t.rows);
                }
            }
            TagEnd::Image => {
                if let Some(img) = self.image.take() {
                    let alt = (!img.alt.trim().is_empty()).then(|| collapse_whitespace(&img.alt));
                    builder.push_image(alt, img.title, &img.src);
                }
            }
            _ => {}
        }
    }

    fn on_text(&mut self, text: &str) {
        if let Some(img) = self.image.as_mut() {
            img.alt.push_str(text);
            return;
        }
        if let Some((_, buf)) = self.code_block.as_mut() {
            buf.push_str(text);
            return;
        }
        if let Some((_, buf)) = self.heading.as_mut() {
            buf.push_str(text);
            return;
        }
        if let Some(t) = self.table.as_mut()
            && let Some(cell) = t.current_cell.as_mut()
        {
            cell.push_str(text);
            return;
        }
        if let Some(frame) = self.list_stack.last_mut()
            && let Some(cur) = frame.current_item.as_mut()
        {
            cur.push_str(text);
            return;
        }
        if self.blockquote_depth > 0 {
            self.blockquote_buf.push_str(text);
            return;
        }
        if let Some(p) = self.paragraph.as_mut() {
            p.push_str(text);
        }
    }

    fn on_inline_code(&mut self, code: &str) {
        let formatted = if code.contains('`') {
            code.to_string()
        } else {
            format!("`{code}`")
        };
        self.on_text(&formatted);
    }

    fn on_break(&mut self, hard: bool) {
        if self.blockquote_depth > 0 && hard {
            self.blockquote_buf.push('\n');
        } else {
            self.on_text(" ");
        }
    }
}

fn flush_list_item(frame: &mut ListFrame) {
    let Some(raw) = frame.current_item.take() else {
        return;
    };
    let cleaned = collapse_whitespace(&raw);
    if cleaned.is_empty() {
        return;
    }
    if frame.depth == 0 {
        frame.items.push(cleaned);
    } else {
        let indent = "  ".repeat(frame.depth);
        let marker = if frame.ordered { "1. " } else { "- " };
        frame.items.push(format!("{indent}{marker}{cleaned}"));
    }
}

/// Strips leading YAML (`---`) or TOML (`+++`) frontmatter and extracts `title` if present.
#[must_use]
fn strip_frontmatter(input: &str) -> (Option<String>, &str) {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let (delim, is_toml) = if text.starts_with("---\n") || text.starts_with("---\r\n") {
        ("---", false)
    } else if text.starts_with("+++\n") || text.starts_with("+++\r\n") {
        ("+++", true)
    } else {
        return (None, text);
    };

    let after_open = text.find('\n').map_or(text.len(), |i| i + 1);
    let rest = &text[after_open..];

    let mut pos = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == delim {
            let fm = &rest[..pos];
            let body = &rest[pos + line.len()..];
            return (extract_frontmatter_title(fm, is_toml), body);
        }
        pos += line.len();
    }

    (None, text)
}

fn extract_frontmatter_title(frontmatter: &str, is_toml: bool) -> Option<String> {
    let sep = if is_toml { '=' } else { ':' };
    for line in frontmatter.lines() {
        let trimmed = line.trim();
        let Some((key, val)) = trimmed.split_once(sep) else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("title") {
            let unquoted = val
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
            if !unquoted.is_empty() {
                return Some(unquoted);
            }
        }
    }
    None
}
