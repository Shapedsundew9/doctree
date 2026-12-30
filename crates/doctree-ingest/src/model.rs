//! Public intermediate representation (IR) types for extracted documents.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Input document format selector / resolved format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    /// Detect HTML vs Markdown from file extension, falling back to content sniffing.
    #[default]
    Auto,
    /// HTML5 document parsed with `scraper`.
    Html,
    /// CommonMark / GFM Markdown parsed with `pulldown-cmark`.
    Markdown,
}

impl SourceFormat {
    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Html => "html",
            Self::Markdown => "markdown",
        }
    }
}

impl fmt::Display for SourceFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "html" | "htm" => Ok(Self::Html),
            "markdown" | "md" => Ok(Self::Markdown),
            other => Err(format!("unknown source format '{other}'")),
        }
    }
}

/// Format of an extracted diagram block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagramFormat {
    /// Inline SVG diagram whose text labels are extracted without XML/path noise.
    Svg,
    /// Mermaid diagram whose verbatim source is preserved.
    Mermaid,
    /// Unrecognized diagram format.
    Unknown,
}

impl DiagramFormat {
    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Mermaid => "mermaid",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for DiagramFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Full result of mechanically extracting a source document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedDocument {
    /// POSIX relative display path for the source document.
    pub source_path: String,
    /// Resolved format (`Html` or `Markdown`; never `Auto`).
    pub format: SourceFormat,
    /// Document title extracted from `<title>`, frontmatter, or first `<h1>`.
    pub title: Option<String>,
    /// Canonical `sha256:<64-lowercase-hex>` digest of the raw source bytes.
    pub source_hash: String,
    /// Byte-reduction and structural counts for the extracted document.
    pub stats: ExtractionStats,
    /// Ordered sections extracted from the document.
    pub sections: Vec<ExtractedSection>,
}

impl ExtractedDocument {
    /// Returns lightweight summaries for all sections in document order.
    #[must_use]
    pub fn section_summaries(&self) -> Vec<SectionSummary> {
        self.sections
            .iter()
            .map(ExtractedSection::summary)
            .collect()
    }

    /// Looks up a section by its deterministic `section_id`.
    #[must_use]
    pub fn find_section(&self, section_id: &str) -> Option<&ExtractedSection> {
        self.sections.iter().find(|s| s.section_id == section_id)
    }
}

/// Summary statistics comparing raw input size against extracted Markdown size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractionStats {
    /// Raw byte length of the input source document.
    pub raw_bytes: usize,
    /// Total byte length across all sections' `rendered_markdown`.
    pub extracted_bytes: usize,
    /// Percentage reduction `(1.0 - extracted_bytes / raw_bytes) * 100.0`, clamped to `[0.0, 100.0]`.
    pub reduction_pct: f64,
    /// Number of extracted sections.
    pub section_count: usize,
    /// Total number of extracted tables across all sections.
    pub table_count: usize,
    /// Total number of extracted code blocks across all sections.
    pub code_block_count: usize,
    /// Total number of extracted diagram blocks across all sections.
    pub diagram_count: usize,
    /// Total number of extracted image blocks across all sections.
    pub image_count: usize,
}

/// A single extracted document section anchored by a stable slug and locator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSection {
    /// Deterministic unique slug (e.g. `sec-00-preamble`, `sec-01-executive-strategy-design-principles`).
    pub section_id: String,
    /// Cleaned heading text without anchor markers.
    pub heading: String,
    /// Heading level (`0` for preamble, `1..=6` for headings).
    pub level: u8,
    /// Human-readable hierarchical locator (e.g. `§01 Executive Strategy & Design Principles`).
    pub excerpt_locator: String,
    /// Approximate rendered byte size of this section.
    pub approx_bytes: usize,
    /// Number of tables inside this section.
    pub table_count: usize,
    /// Number of code blocks inside this section.
    pub code_block_count: usize,
    /// Number of diagram blocks inside this section.
    pub diagram_count: usize,
    /// Number of image blocks inside this section.
    pub image_count: usize,
    /// Ordered structured content blocks inside this section.
    pub blocks: Vec<ExtractedBlock>,
    /// Token-lean normalized Markdown rendering for this section.
    pub rendered_markdown: String,
}

impl ExtractedSection {
    /// Builds a lightweight TOC summary without cloning blocks or Markdown text.
    #[must_use]
    pub fn summary(&self) -> SectionSummary {
        SectionSummary {
            section_id: self.section_id.clone(),
            heading: self.heading.clone(),
            level: self.level,
            excerpt_locator: self.excerpt_locator.clone(),
            approx_bytes: self.approx_bytes,
            table_count: self.table_count,
            code_block_count: self.code_block_count,
            diagram_count: self.diagram_count,
            image_count: self.image_count,
        }
    }
}

/// Lightweight table-of-contents metadata for a single section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionSummary {
    /// Deterministic unique section identifier.
    pub section_id: String,
    /// Cleaned heading text.
    pub heading: String,
    /// Heading level (`0` for preamble, `1..=6` for headings).
    pub level: u8,
    /// Human-readable hierarchical locator.
    pub excerpt_locator: String,
    /// Approximate rendered byte size of this section.
    pub approx_bytes: usize,
    /// Number of tables inside this section.
    pub table_count: usize,
    /// Number of code blocks inside this section.
    pub code_block_count: usize,
    /// Number of diagram blocks inside this section.
    pub diagram_count: usize,
    /// Number of image blocks inside this section.
    pub image_count: usize,
}

/// A typed content block extracted from an HTML or Markdown document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExtractedBlock {
    /// Prose paragraph.
    Paragraph {
        /// Locator identifying the paragraph within its section.
        locator: String,
        /// Normalized paragraph text.
        text: String,
    },
    /// Ordered or unordered list.
    List {
        /// Locator identifying the list within its section.
        locator: String,
        /// `true` for `<ol>` / numbered Markdown lists.
        ordered: bool,
        /// Normalized item texts (nested items retain leading indentation).
        items: Vec<String>,
    },
    /// Tabular data.
    Table {
        /// Locator identifying the table within its section.
        locator: String,
        /// Optional `<caption>` text.
        caption: Option<String>,
        /// Header column labels.
        headers: Vec<String>,
        /// Body rows in document order.
        rows: Vec<Vec<String>>,
    },
    /// Preformatted code block (excluding Mermaid diagrams).
    CodeBlock {
        /// Locator identifying the code block within its section.
        locator: String,
        /// Optional normalized language identifier.
        language: Option<String>,
        /// Verbatim code content with normalized `\n` line endings.
        code: String,
    },
    /// Extracted inline SVG or Mermaid diagram.
    Diagram(DiagramBlock),
    /// Blockquote, `<details>` summary, or callout box.
    Callout {
        /// Locator identifying the callout within its section.
        locator: String,
        /// Callout classification (e.g. `note`, `warning`, `tip`, `blockquote`, `details`).
        kind: String,
        /// Normalized callout text.
        text: String,
    },
    /// Image reference.
    Image {
        /// Locator identifying the image within its section.
        locator: String,
        /// Optional alternative text.
        alt: Option<String>,
        /// Optional title text.
        title: Option<String>,
        /// Source URI or path.
        src: String,
    },
}

/// Structured representation of an extracted diagram (inline SVG or Mermaid).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagramBlock {
    /// Locator identifying the diagram within its section.
    pub locator: String,
    /// Diagram format.
    pub format: DiagramFormat,
    /// Human-readable label (e.g. `aria-label`, `<title>`, or caption).
    pub label: Option<String>,
    /// Verbatim source for Mermaid diagrams; `None` for inline SVG.
    pub source: Option<String>,
    /// Ordered text labels extracted from `<svg>` `<text>`/`<tspan>` nodes.
    pub extracted_texts: Vec<String>,
    /// Compact Markdown representation suitable for AI context windows.
    pub summary_markdown: String,
    /// Byte length of raw markup omitted (e.g. inline `<svg>` XML/path markup).
    pub raw_bytes_omitted: usize,
}

/// A UTF-8-safe paginated slice of an [`ExtractedSection`]'s rendered Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionSlice {
    /// Section identifier.
    pub section_id: String,
    /// Cleaned heading text.
    pub heading: String,
    /// Human-readable hierarchical locator.
    pub excerpt_locator: String,
    /// Starting byte offset of this slice within `rendered_markdown`.
    pub offset: usize,
    /// Next byte offset to request when `truncated` is `true`, otherwise `None`.
    pub next_offset: Option<usize>,
    /// Total byte length of the section's `rendered_markdown`.
    pub total_bytes: usize,
    /// Whether additional bytes remain after this slice.
    pub truncated: bool,
    /// Sliced Markdown chunk.
    pub content_markdown: String,
}
