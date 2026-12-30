//! Deterministic document building, Markdown rendering, and UTF-8-safe slicing.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::model::{
    DiagramBlock, DiagramFormat, ExtractedBlock, ExtractedDocument, ExtractedSection,
    ExtractionStats, SectionSlice, SourceFormat,
};

/// Maximum character length of the slug portion inside a `section_id`.
const MAX_SLUG_LEN: usize = 64;

/// Stateful builder that normalizes section hierarchy, IDs, locators, and stats.
pub(crate) struct DocumentBuilder {
    sections: Vec<RawSection>,
    used_ids: BTreeSet<String>,
    /// Stack of `(level, label, number_tag)` representing active heading ancestry.
    stack: Vec<(u8, String, Option<String>)>,
    section_seq: usize,
}

struct RawSection {
    section_id: String,
    heading: String,
    level: u8,
    excerpt_locator: String,
    blocks: Vec<ExtractedBlock>,
    table_count: usize,
    code_block_count: usize,
    diagram_count: usize,
    image_count: usize,
}

impl DocumentBuilder {
    pub(crate) fn new() -> Self {
        Self {
            sections: Vec::new(),
            used_ids: BTreeSet::new(),
            stack: Vec::new(),
            section_seq: 0,
        }
    }

    pub(crate) fn start_section(&mut self, level: u8, raw_heading: &str) {
        let heading = clean_heading(raw_heading);
        if heading.is_empty() {
            return;
        }
        let clamped = level.clamp(1, 6);

        while self.stack.last().is_some_and(|(lvl, _, _)| *lvl >= clamped) {
            self.stack.pop();
        }

        let leading_num = split_leading_section_number(&heading).map(|(n, _)| n.to_string());
        let parent_num = self.stack.iter().rev().find_map(|(_, _, num)| num.clone());
        let effective_num = leading_num.clone().or(parent_num);

        let section_id =
            self.allocate_section_id(&heading, leading_num.as_deref(), effective_num.as_deref());
        let excerpt_locator = self.build_excerpt_locator(&heading, leading_num.is_some());

        self.stack.push((clamped, heading.clone(), leading_num));
        self.sections.push(RawSection {
            section_id,
            heading,
            level: clamped,
            excerpt_locator,
            blocks: Vec::new(),
            table_count: 0,
            code_block_count: 0,
            diagram_count: 0,
            image_count: 0,
        });
    }

    fn ensure_preamble(&mut self) -> &mut RawSection {
        if self.sections.is_empty() {
            self.used_ids.insert("sec-00-preamble".to_string());
            self.sections.push(RawSection {
                section_id: "sec-00-preamble".to_string(),
                heading: "Preamble".to_string(),
                level: 0,
                excerpt_locator: "§00 Preamble".to_string(),
                blocks: Vec::new(),
                table_count: 0,
                code_block_count: 0,
                diagram_count: 0,
                image_count: 0,
            });
        }
        // Safe because we just ensured `self.sections` is non-empty.
        self.sections.last_mut().expect("section exists")
    }

    pub(crate) fn push_paragraph(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let sec = self.ensure_preamble();
        let locator = sec.excerpt_locator.clone();
        sec.blocks.push(ExtractedBlock::Paragraph {
            locator,
            text: trimmed.to_string(),
        });
    }

    pub(crate) fn push_list(&mut self, ordered: bool, items: Vec<String>) {
        let items: Vec<String> = items
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .collect();
        if items.is_empty() {
            return;
        }
        let sec = self.ensure_preamble();
        let locator = sec.excerpt_locator.clone();
        sec.blocks.push(ExtractedBlock::List {
            locator,
            ordered,
            items,
        });
    }

    pub(crate) fn push_table(
        &mut self,
        caption: Option<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    ) {
        if headers.is_empty() && rows.is_empty() {
            return;
        }
        let sec = self.ensure_preamble();
        sec.table_count += 1;
        let locator = format!("{} / Table {}", sec.excerpt_locator, sec.table_count);
        sec.blocks.push(ExtractedBlock::Table {
            locator,
            caption,
            headers,
            rows,
        });
    }

    pub(crate) fn push_code_block(&mut self, language: Option<String>, code: String) {
        let sec = self.ensure_preamble();
        sec.code_block_count += 1;
        let locator = format!("{} / Code {}", sec.excerpt_locator, sec.code_block_count);
        sec.blocks.push(ExtractedBlock::CodeBlock {
            locator,
            language,
            code,
        });
    }

    pub(crate) fn push_diagram(
        &mut self,
        format: DiagramFormat,
        label: Option<String>,
        source: Option<String>,
        extracted_texts: Vec<String>,
        raw_bytes_omitted: usize,
    ) {
        let sec = self.ensure_preamble();
        sec.diagram_count += 1;
        let locator = format!("{} / Diagram {}", sec.excerpt_locator, sec.diagram_count);
        let summary_markdown = render_diagram_summary(
            &locator,
            format,
            label.as_deref(),
            source.as_deref(),
            &extracted_texts,
            raw_bytes_omitted,
        );
        sec.blocks.push(ExtractedBlock::Diagram(DiagramBlock {
            locator,
            format,
            label,
            source,
            extracted_texts,
            summary_markdown,
            raw_bytes_omitted,
        }));
    }

    pub(crate) fn push_callout(&mut self, kind: String, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let sec = self.ensure_preamble();
        let locator = sec.excerpt_locator.clone();
        sec.blocks.push(ExtractedBlock::Callout {
            locator,
            kind,
            text: trimmed.to_string(),
        });
    }

    pub(crate) fn push_image(&mut self, alt: Option<String>, title: Option<String>, src: &str) {
        let src = src.trim().to_string();
        if src.is_empty() {
            return;
        }
        let sec = self.ensure_preamble();
        sec.image_count += 1;
        let locator = format!("{} / Image {}", sec.excerpt_locator, sec.image_count);
        sec.blocks.push(ExtractedBlock::Image {
            locator,
            alt,
            title,
            src,
        });
    }

    pub(crate) fn finish(
        self,
        source_path: String,
        format: SourceFormat,
        title: Option<String>,
        source_hash: String,
        raw_bytes: usize,
    ) -> ExtractedDocument {
        let mut sections = Vec::with_capacity(self.sections.len());
        let mut extracted_bytes = 0usize;
        let mut table_count = 0usize;
        let mut code_block_count = 0usize;
        let mut diagram_count = 0usize;
        let mut image_count = 0usize;

        for raw in self.sections {
            // Drop an empty preamble when real sections exist.
            if raw.level == 0 && raw.blocks.is_empty() {
                continue;
            }
            let rendered_markdown = render_section_markdown(raw.level, &raw.heading, &raw.blocks);
            let approx_bytes = rendered_markdown.len();
            extracted_bytes += approx_bytes;
            table_count += raw.table_count;
            code_block_count += raw.code_block_count;
            diagram_count += raw.diagram_count;
            image_count += raw.image_count;

            sections.push(ExtractedSection {
                section_id: raw.section_id,
                heading: raw.heading,
                level: raw.level,
                excerpt_locator: raw.excerpt_locator,
                approx_bytes,
                table_count: raw.table_count,
                code_block_count: raw.code_block_count,
                diagram_count: raw.diagram_count,
                image_count: raw.image_count,
                blocks: raw.blocks,
                rendered_markdown,
            });
        }

        let reduction_pct = compute_reduction_pct(raw_bytes, extracted_bytes);
        let section_count = sections.len();

        ExtractedDocument {
            source_path,
            format,
            title,
            source_hash,
            stats: ExtractionStats {
                raw_bytes,
                extracted_bytes,
                reduction_pct,
                section_count,
                table_count,
                code_block_count,
                diagram_count,
                image_count,
            },
            sections,
        }
    }

    fn allocate_section_id(
        &mut self,
        heading: &str,
        leading_num: Option<&str>,
        effective_num: Option<&str>,
    ) -> String {
        self.section_seq += 1;
        let slug = slugify(heading);

        let base = if leading_num.is_some() {
            format!("sec-{slug}")
        } else if let Some(parent_num) = effective_num {
            let num_slug = slugify(parent_num);
            if slug.is_empty() {
                format!("sec-{num_slug}")
            } else {
                format!("sec-{num_slug}-{slug}")
            }
        } else if slug.is_empty() {
            format!("sec-{:02}", self.section_seq)
        } else {
            format!("sec-{:02}-{slug}", self.section_seq)
        };

        if self.used_ids.insert(base.clone()) {
            return base;
        }

        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base}-{suffix}");
            if self.used_ids.insert(candidate.clone()) {
                return candidate;
            }
            suffix += 1;
        }
    }

    fn build_excerpt_locator(&self, heading: &str, has_leading_num: bool) -> String {
        if has_leading_num {
            return format!("§{heading}");
        }
        // Build breadcrumb from active ancestors, keeping the most informative numbered root.
        let mut parts: Vec<String> = Vec::new();
        for (_, label, num) in &self.stack {
            if num.is_some() {
                parts.clear();
                parts.push(format!("§{label}"));
            } else if !parts.is_empty() {
                parts.push(label.clone());
            }
        }
        if parts.is_empty() {
            heading.to_string()
        } else {
            parts.push(heading.to_string());
            parts.join(" / ")
        }
    }
}

/// Renders a single section's blocks into token-lean normalized Markdown.
#[must_use]
pub(crate) fn render_section_markdown(
    level: u8,
    heading: &str,
    blocks: &[ExtractedBlock],
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if level > 0 && !heading.is_empty() {
        let hashes = "#".repeat(usize::from(level.clamp(1, 6)));
        parts.push(format!("{hashes} {heading}"));
    }

    for block in blocks {
        match block {
            ExtractedBlock::Paragraph { text, .. } => {
                parts.push(text.clone());
            }
            ExtractedBlock::List { ordered, items, .. } => {
                parts.push(render_list(*ordered, items));
            }
            ExtractedBlock::Table {
                caption,
                headers,
                rows,
                ..
            } => {
                parts.push(render_table(caption.as_deref(), headers, rows));
            }
            ExtractedBlock::CodeBlock { language, code, .. } => {
                parts.push(render_fenced_code(language.as_deref(), code));
            }
            ExtractedBlock::Diagram(diagram) => {
                parts.push(diagram.summary_markdown.clone());
            }
            ExtractedBlock::Callout { kind, text, .. } => {
                parts.push(render_callout(kind, text));
            }
            ExtractedBlock::Image {
                alt, title, src, ..
            } => {
                parts.push(render_image(alt.as_deref(), title.as_deref(), src));
            }
        }
    }

    parts.join("\n\n")
}

/// Renders a compact, deterministic Markdown representation for a diagram block.
#[must_use]
pub(crate) fn render_diagram_summary(
    locator: &str,
    format: DiagramFormat,
    label: Option<&str>,
    source: Option<&str>,
    extracted_texts: &[String],
    raw_bytes_omitted: usize,
) -> String {
    let display_label = label.unwrap_or(format.as_str());
    let mut out = format!("[Diagram: {display_label} | format: {format} | locator: {locator}");
    if raw_bytes_omitted > 0 {
        let _ = write!(out, " | omitted: {raw_bytes_omitted} bytes");
    }
    out.push(']');

    match format {
        DiagramFormat::Mermaid => {
            if let Some(src) = source {
                out.push('\n');
                out.push_str(&render_fenced_code(Some("mermaid"), src));
            }
        }
        DiagramFormat::Svg | DiagramFormat::Unknown => {
            if !extracted_texts.is_empty() {
                out.push('\n');
                for text in extracted_texts {
                    let _ = writeln!(out, "- {text}");
                }
                if out.ends_with('\n') {
                    out.pop();
                }
            }
        }
    }

    out
}

fn render_list(ordered: bool, items: &[String]) -> String {
    let mut out = String::new();
    let mut top_index = 1usize;
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed_start = item.trim_start();
        if item.starts_with("  ")
            && (trimmed_start.starts_with("- ")
                || trimmed_start.starts_with("* ")
                || is_ordered_prefix(trimmed_start))
        {
            out.push_str(item);
        } else if ordered {
            let _ = write!(out, "{top_index}. {item}");
            top_index += 1;
        } else {
            let _ = write!(out, "- {item}");
        }
    }
    out
}

fn is_ordered_prefix(s: &str) -> bool {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && s.as_bytes().get(digits..digits + 2) == Some(b". ")
}

fn render_table(caption: Option<&str>, headers: &[String], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    if let Some(cap) = caption.filter(|c| !c.trim().is_empty()) {
        let _ = writeln!(out, "*Table: {}*", cap.trim());
    }

    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        return out.trim_end().to_string();
    }

    let effective_headers: Vec<String> = if headers.is_empty() {
        (1..=col_count).map(|i| format!("Col {i}")).collect()
    } else {
        (0..col_count)
            .map(|i| headers.get(i).cloned().unwrap_or_default())
            .collect()
    };

    out.push('|');
    for h in &effective_headers {
        let _ = write!(out, " {} |", escape_table_cell(h));
    }
    out.push('\n');

    out.push('|');
    for _ in 0..col_count {
        out.push_str(" --- |");
    }

    for row in rows {
        out.push('\n');
        out.push('|');
        for i in 0..col_count {
            let cell = row.get(i).map_or("", String::as_str);
            let _ = write!(out, " {} |", escape_table_cell(cell));
        }
    }

    out
}

fn escape_table_cell(text: &str) -> String {
    collapse_whitespace(text).replace('|', "\\|")
}

fn render_fenced_code(language: Option<&str>, code: &str) -> String {
    let fence = choose_backtick_fence(code);
    let lang = language.unwrap_or("");
    let cleaned = code.trim_end_matches('\n');
    format!("{fence}{lang}\n{cleaned}\n{fence}")
}

fn choose_backtick_fence(code: &str) -> String {
    let mut max_run = 0usize;
    let mut current = 0usize;
    for b in code.bytes() {
        if b == b'`' {
            current += 1;
            max_run = max_run.max(current);
        } else {
            current = 0;
        }
    }
    "`".repeat((max_run + 1).max(3))
}

fn render_callout(kind: &str, text: &str) -> String {
    let mut out = String::new();
    let label = kind.trim();
    for (idx, line) in text.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim();
        if idx == 0 && !label.is_empty() && label != "blockquote" {
            let _ = write!(out, "> [{label}] {trimmed}");
        } else if trimmed.is_empty() {
            out.push('>');
        } else {
            let _ = write!(out, "> {trimmed}");
        }
    }
    out
}

fn render_image(alt: Option<&str>, title: Option<&str>, src: &str) -> String {
    let alt_text = alt.unwrap_or("");
    match title.filter(|t| !t.trim().is_empty()) {
        Some(t) => format!("![{alt_text}]({src} \"{t}\")"),
        None => format!("![{alt_text}]({src})"),
    }
}

/// Slices a section's `rendered_markdown` safely on UTF-8 and line boundaries.
///
/// Looping `offset = slice.next_offset` starting from `0` reconstructs
/// `section.rendered_markdown` byte-for-byte with zero lost or duplicated bytes.
#[must_use]
pub fn slice_section(section: &ExtractedSection, offset: usize, max_bytes: usize) -> SectionSlice {
    let text = section.rendered_markdown.as_str();
    let total_bytes = text.len();
    let start = ceil_char_boundary(text, offset.min(total_bytes));

    if start >= total_bytes {
        return SectionSlice {
            section_id: section.section_id.clone(),
            heading: section.heading.clone(),
            excerpt_locator: section.excerpt_locator.clone(),
            offset: start,
            next_offset: None,
            total_bytes,
            truncated: false,
            content_markdown: String::new(),
        };
    }

    if max_bytes == 0 {
        return SectionSlice {
            section_id: section.section_id.clone(),
            heading: section.heading.clone(),
            excerpt_locator: section.excerpt_locator.clone(),
            offset: start,
            next_offset: Some(start),
            total_bytes,
            truncated: true,
            content_markdown: String::new(),
        };
    }

    let raw_end = start.saturating_add(max_bytes).min(total_bytes);
    let mut end = floor_char_boundary(text, raw_end);

    if end < total_bytes {
        // Prefer splitting on a newline boundary so lines stay intact.
        if let Some(rel_nl) = text[start..end].rfind('\n') {
            end = start + rel_nl + 1;
        }
    }

    let truncated = end < total_bytes;
    let next_offset = truncated.then_some(end);
    let content_markdown = text[start..end].to_string();

    SectionSlice {
        section_id: section.section_id.clone(),
        heading: section.heading.clone(),
        excerpt_locator: section.excerpt_locator.clone(),
        offset: start,
        next_offset,
        total_bytes,
        truncated,
        content_markdown,
    }
}

/// Computes `(1.0 - extracted_bytes / raw_bytes) * 100.0`, clamped to `[0.0, 100.0]`.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn compute_reduction_pct(raw_bytes: usize, extracted_bytes: usize) -> f64 {
    if raw_bytes == 0 {
        return 0.0;
    }
    let ratio = (extracted_bytes as f64) / (raw_bytes as f64);
    let pct = (1.0 - ratio) * 100.0;
    pct.clamp(0.0, 100.0)
}

/// Normalizes runs of whitespace (including newlines) into single ASCII spaces.
#[must_use]
pub(crate) fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_ws = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                in_ws = true;
            }
        } else {
            if in_ws {
                out.push(' ');
                in_ws = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Removes trailing anchor symbols (`#`, `¶`) and normalizes heading whitespace.
#[must_use]
pub(crate) fn clean_heading(raw: &str) -> String {
    let mut s = collapse_whitespace(raw);
    loop {
        let trimmed = s.trim_end_matches(|c: char| c.is_whitespace() || c == '#' || c == '¶');
        if trimmed.len() == s.len() {
            break;
        }
        s.truncate(trimmed.len());
    }
    s
}

/// Extracts a leading numeric section marker (e.g. `("01", "Executive...")`).
fn split_leading_section_number(heading: &str) -> Option<(&str, &str)> {
    let bytes = heading.as_bytes();
    let mut end = 0usize;
    while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    let num = &heading[..end];
    if !num.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    // Avoid treating trailing lone dots as part of the number.
    let num_clean = num.trim_end_matches('.');
    if num_clean.is_empty() || num_clean.len() > 8 {
        return None;
    }
    let rest = heading[end..].trim_start();
    if rest.is_empty() {
        return None;
    }
    let tail = &heading[end..];
    let is_sep = tail.starts_with([' ', '\t', ':'])
        || tail.starts_with(" - ")
        || tail.starts_with("- ")
        || tail.starts_with('—')
        || tail.starts_with('–');
    if is_sep {
        let after_sep = rest
            .trim_start_matches([':', '-', '—', '–', ' ', '\t'])
            .trim();
        if !after_sep.is_empty() {
            return Some((num_clean, after_sep));
        }
    }
    None
}

/// Converts arbitrary text into a lowercase ASCII hyphenated slug.
#[must_use]
pub(crate) fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Normalizes `\r\n` and `\r` line endings inside code blocks to `\n`.
#[must_use]
pub(crate) fn normalize_code_block(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .trim_start_matches('\n')
        .trim_end_matches('\n')
        .to_string()
}

fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    index = index.min(s.len());
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(s: &str, mut index: usize) -> usize {
    index = index.min(s.len());
    while index < s.len() && !s.is_char_boundary(index) {
        index += 1;
    }
    index
}
