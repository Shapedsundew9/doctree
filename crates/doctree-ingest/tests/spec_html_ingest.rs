//! Integration tests for `doctree-ingest` against the real HTML specification
//! and synthetic HTML/Markdown/diagram/slicing fixtures.

use std::fs;
use std::path::PathBuf;

use doctree_ingest::{
    DiagramFormat, ExtractedBlock, SourceFormat, extract_file, extract_str, resolve_format,
    sha256_prefixed, slice_section,
};

fn spec_html_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../docs/git_backed_requirements_structured_document_architecture_specification.html",
    )
}

#[test]
fn real_spec_html_extraction_meets_all_criteria() {
    let path = spec_html_path();
    let raw_bytes = fs::read(&path).expect("read spec HTML bytes");
    let expected_hash = sha256_prefixed(&raw_bytes);

    let doc = extract_file(&path, SourceFormat::Auto).expect("extract spec HTML");

    // Format and canonical raw-byte hash.
    assert_eq!(doc.format, SourceFormat::Html);
    assert!(doc.source_hash.starts_with("sha256:"));
    assert_eq!(doc.source_hash.len(), 7 + 64);
    assert_eq!(doc.source_hash, expected_hash);

    // Deterministic title extraction.
    assert_eq!(
        doc.title.as_deref(),
        Some(
            "Git-Backed Requirements & Structured Document Architecture Specification (v1.0.0-draft)"
        )
    );

    // Stats and >= 50% byte reduction.
    eprintln!(
        "SPEC STATS: raw_bytes={} extracted_bytes={} reduction_pct={:.2}% sections={} tables={} code_blocks={} diagrams={} images={}",
        doc.stats.raw_bytes,
        doc.stats.extracted_bytes,
        doc.stats.reduction_pct,
        doc.stats.section_count,
        doc.stats.table_count,
        doc.stats.code_block_count,
        doc.stats.diagram_count,
        doc.stats.image_count,
    );
    assert_eq!(doc.stats.raw_bytes, raw_bytes.len());
    assert!(
        doc.stats.reduction_pct >= 50.0,
        "expected >= 50% reduction, got {:.2}%",
        doc.stats.reduction_pct
    );

    assert_no_markup_leaks(&doc);
    assert_spec_sections(&doc);
    assert_spec_diagrams(&doc);

    // Determinism check: second extraction produces identical result.
    let doc2 = extract_file(&path, SourceFormat::Auto).expect("second extract");
    assert_eq!(doc, doc2);

    // Serde JSON roundtrip check.
    let json = serde_json::to_string(&doc).expect("serialize JSON");
    let decoded: doctree_ingest::ExtractedDocument =
        serde_json::from_str(&json).expect("deserialize JSON");
    assert_eq!(doc, decoded);

    // Dump section summaries for visibility when run with --nocapture.
    for s in doc.section_summaries() {
        eprintln!(
            "  L{} {} | loc={} | {}B | T={} C={} D={}",
            s.level,
            s.section_id,
            s.excerpt_locator,
            s.approx_bytes,
            s.table_count,
            s.code_block_count,
            s.diagram_count
        );
    }
}

fn assert_no_markup_leaks(doc: &doctree_ingest::ExtractedDocument) {
    let style_leaks = [
        "--bg:",
        "font-family:",
        "border-collapse:",
        "@media (max-width",
    ];
    let script_leaks = [
        "addEventListener",
        "querySelectorAll",
        "navigator.clipboard",
        "copy-btn",
    ];
    for section in &doc.sections {
        for marker in style_leaks {
            assert!(
                !section.rendered_markdown.contains(marker),
                "style leak '{marker}' found in section '{}'",
                section.section_id
            );
        }
        for marker in script_leaks {
            assert!(
                !section.rendered_markdown.contains(marker),
                "script leak '{marker}' found in section '{}'",
                section.section_id
            );
        }
    }
}

fn assert_spec_sections(doc: &doctree_ingest::ExtractedDocument) {
    let numbered_h2: Vec<_> = doc.sections.iter().filter(|s| s.level == 2).collect();
    assert_eq!(
        numbered_h2.len(),
        10,
        "expected 10 numbered h2 sections, got: {:?}",
        numbered_h2.iter().map(|s| &s.heading).collect::<Vec<_>>()
    );
    for (idx, sec) in numbered_h2.iter().enumerate() {
        let prefix = format!("{:02} ", idx + 1);
        assert!(
            sec.heading.starts_with(&prefix),
            "expected heading starting with '{prefix}', got '{}'",
            sec.heading
        );
        assert!(
            !sec.heading.ends_with('#'),
            "anchor noise leaked into heading '{}'",
            sec.heading
        );
        assert!(
            sec.section_id.starts_with(&format!("sec-{:02}-", idx + 1)),
            "unexpected section_id '{}' for heading '{}'",
            sec.section_id,
            sec.heading
        );
    }

    let mut ids: Vec<_> = doc.sections.iter().map(|s| &s.section_id).collect();
    let total_ids = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), total_ids, "duplicate section_ids detected");

    assert!(
        doc.stats.table_count >= 8,
        "expected >= 8 tables, got {}",
        doc.stats.table_count
    );
    assert!(
        doc.stats.code_block_count >= 12,
        "expected >= 12 code blocks, got {}",
        doc.stats.code_block_count
    );
    assert_eq!(
        doc.stats.diagram_count, 3,
        "expected exactly 3 SVG diagrams, got {}",
        doc.stats.diagram_count
    );

    // Ensure hyphenated words like "4-Phase" are not misparsed as section numbers.
    let roadmap = doc
        .find_section("sec-10-4-phase-delivery-roadmap")
        .expect("4-Phase Delivery Roadmap should nest under §10");
    assert_eq!(
        roadmap.excerpt_locator,
        "§10 Rust Implementation Blueprint & Phased Roadmap / 4-Phase Delivery Roadmap"
    );
}

fn assert_spec_diagrams(doc: &doctree_ingest::ExtractedDocument) {
    let diagrams: Vec<_> = doc
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .filter_map(|b| match b {
            ExtractedBlock::Diagram(d) => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(diagrams.len(), 3);

    let labels: Vec<_> = diagrams.iter().map(|d| d.label.as_deref()).collect();
    assert_eq!(
        labels,
        vec![
            Some("End-to-End Architecture Diagram"),
            Some("Identity vs Hierarchy and Cross-Cutting Traceability Graph"),
            Some("Semantic Hash and Suspect-Link Propagation Flow"),
        ]
    );
    for d in diagrams {
        assert_eq!(d.format, DiagramFormat::Svg);
        assert!(d.source.is_none(), "SVG diagram source must be None");
        assert!(
            !d.extracted_texts.is_empty(),
            "SVG diagram '{}' has empty extracted_texts",
            d.label.as_deref().unwrap_or("?")
        );
        assert!(d.raw_bytes_omitted > 1000);
        assert!(!d.summary_markdown.contains("<path"));
        assert!(!d.summary_markdown.contains("<svg"));
    }
}

#[test]
fn markdown_frontmatter_tables_code_and_mermaid_extraction() {
    let md = r#"---
title: "Architecture Overview"
author: alice
---

Intro paragraph before headings.

## 01 Core Design

A paragraph with `inline_code` and normal prose.

- First item
  - Nested item A
  - Nested item B
- [x] Done task

| Field | Required | Notes |
| --- | --- | --- |
| id | yes | Crockford \| Base32 |
| title | yes | NFKC normalized |

```rust
fn main() {
    println!("hello");
}
```

```mermaid
flowchart TD
    A[Source] --> B[Extracted IR]
    B --> C[Doctree]
```

> [!NOTE]
> Remember to ratify items manually.

![Pipeline](assets/pipeline.png "Pipeline overview")
"#;

    let doc = extract_str("docs/overview.md", md, SourceFormat::Auto);
    assert_eq!(doc.format, SourceFormat::Markdown);
    assert_eq!(doc.title.as_deref(), Some("Architecture Overview"));
    assert_eq!(doc.stats.section_count, 2);
    assert_eq!(doc.sections[0].section_id, "sec-00-preamble");
    assert_eq!(doc.sections[0].level, 0);

    let sec = &doc.sections[1];
    assert_eq!(sec.section_id, "sec-01-core-design");
    assert_eq!(sec.excerpt_locator, "§01 Core Design");
    assert_eq!(sec.table_count, 1);
    assert_eq!(sec.code_block_count, 1);
    assert_eq!(sec.diagram_count, 1);
    assert_eq!(sec.image_count, 1);

    let diagram = sec
        .blocks
        .iter()
        .find_map(|b| match b {
            ExtractedBlock::Diagram(d) => Some(d),
            _ => None,
        })
        .expect("mermaid diagram");
    assert_eq!(diagram.format, DiagramFormat::Mermaid);
    assert_eq!(
        diagram.source.as_deref(),
        Some("flowchart TD\n    A[Source] --> B[Extracted IR]\n    B --> C[Doctree]")
    );
    assert_eq!(diagram.extracted_texts, Vec::<String>::new());
    assert!(diagram.summary_markdown.contains("```mermaid"));

    let code = sec
        .blocks
        .iter()
        .find_map(|b| match b {
            ExtractedBlock::CodeBlock { language, code, .. } => {
                Some((language.as_deref(), code.as_str()))
            }
            _ => None,
        })
        .expect("rust code block");
    assert_eq!(code.0, Some("rust"));
    assert!(code.1.contains("println!(\"hello\");"));

    // Verify pipe escaping in rendered Markdown table.
    assert!(sec.rendered_markdown.contains("Crockford \\| Base32"));
    assert!(
        sec.rendered_markdown
            .contains("![Pipeline](assets/pipeline.png \"Pipeline overview\")")
    );
}

#[test]
fn markdown_toml_frontmatter_and_duplicate_headings() {
    let md = "+++\ntitle = 'Design Doc'\n+++\n\n# Notes\n\nFirst.\n\n# Notes\n\nSecond.\n\n# Notes\n\nThird.\n";
    let doc = extract_str("notes.markdown", md, SourceFormat::Auto);
    assert_eq!(doc.title.as_deref(), Some("Design Doc"));
    assert_eq!(doc.sections.len(), 3);
    assert_eq!(doc.sections[0].section_id, "sec-01-notes");
    assert_eq!(doc.sections[1].section_id, "sec-02-notes");
    assert_eq!(doc.sections[2].section_id, "sec-03-notes");

    // Repeated identical numbered headings deduplicate with -2, -3 suffix.
    let dup = "## 01 Overview\n\nA\n\n## 01 Overview\n\nB\n\n## 01 Overview\n\nC\n";
    let dup_doc = extract_str("dup.md", dup, SourceFormat::Auto);
    let ids: Vec<_> = dup_doc
        .sections
        .iter()
        .map(|s| s.section_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["sec-01-overview", "sec-01-overview-2", "sec-01-overview-3"]
    );
}

#[test]
fn html_skips_boilerplate_ignores_icons_and_extracts_mermaid_and_tspan_svg() {
    let html = r##"<!doctype html>
<html>
<head><title>Synthetic Spec</title><style>body { color: red; }</style></head>
<body>
  <nav><a href="/">Nav Link</a></nav>
  <aside>Sidebar Noise</aside>
  <main>
    <div hidden>Hidden secret boilerplate</div>
    <div aria-hidden="true">Screenreader hidden noise</div>
    <h2>01 Diagrams <a class="anchor-link" href="#d">#</a></h2>
    <p>Lead paragraph.</p>
    <svg width="16" height="16"><path d="M0 0 L10 10"/></svg>
    <svg viewBox="0 0 200 100">
      <title>Custom Flow</title>
      <desc>High-level flow</desc>
      <text><tspan>Node</tspan> <tspan>Alpha</tspan></text>
      <text>Node Beta</text>
    </svg>
    <div class="mermaid">graph LR
      X --&gt; Y
    </div>
    <pre><code class="language-mermaid">sequenceDiagram
      A-&gt;&gt;B: ping</code></pre>
    <table>
      <caption>Summary Table</caption>
      <tr><th>K</th><th>V</th></tr>
      <tr><td>alpha</td><td>1</td></tr>
    </table>
    <script>console.log("never leak");</script>
  </main>
  <footer>Footer Noise</footer>
</body>
</html>"##;

    let doc = extract_str("synthetic.noext", html, SourceFormat::Auto);
    assert_eq!(doc.format, SourceFormat::Html);
    assert_eq!(doc.title.as_deref(), Some("Synthetic Spec"));
    assert_eq!(doc.stats.diagram_count, 3);
    assert_eq!(doc.stats.table_count, 1);

    let sec = &doc.sections[0];
    assert_eq!(sec.heading, "01 Diagrams");
    for forbidden in [
        "Nav Link",
        "Sidebar Noise",
        "Footer Noise",
        "Hidden secret boilerplate",
        "Screenreader hidden noise",
        "color: red",
        "never leak",
    ] {
        assert!(
            !sec.rendered_markdown.contains(forbidden),
            "boilerplate leaked: {forbidden}"
        );
    }

    let diagrams: Vec<_> = sec
        .blocks
        .iter()
        .filter_map(|b| match b {
            ExtractedBlock::Diagram(d) => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(diagrams.len(), 3);
    assert_eq!(diagrams[0].format, DiagramFormat::Svg);
    assert_eq!(diagrams[0].label.as_deref(), Some("Custom Flow"));
    assert_eq!(
        diagrams[0].extracted_texts,
        vec!["High-level flow", "Node Alpha", "Node Beta"]
    );
    assert_eq!(diagrams[1].format, DiagramFormat::Mermaid);
    assert!(diagrams[1].source.as_deref().unwrap().contains("X --> Y"));
    assert_eq!(diagrams[2].format, DiagramFormat::Mermaid);
    assert!(
        diagrams[2]
            .source
            .as_deref()
            .unwrap()
            .contains("A->>B: ping")
    );
}

#[test]
fn resolve_format_extension_and_sniffing() {
    assert_eq!(
        resolve_format("a.html", "# md", SourceFormat::Auto),
        SourceFormat::Html
    );
    assert_eq!(
        resolve_format("a.HTM", "# md", SourceFormat::Auto),
        SourceFormat::Html
    );
    assert_eq!(
        resolve_format("a.md", "<html>", SourceFormat::Auto),
        SourceFormat::Markdown
    );
    assert_eq!(
        resolve_format("a.markdown", "<html>", SourceFormat::Auto),
        SourceFormat::Markdown
    );
    assert_eq!(
        resolve_format("noext", "  <!DOCTYPE html><html>", SourceFormat::Auto),
        SourceFormat::Html
    );
    assert_eq!(
        resolve_format("noext", "# Heading\n\nBody", SourceFormat::Auto),
        SourceFormat::Markdown
    );
    assert_eq!(
        resolve_format("a.md", "# Heading", SourceFormat::Html),
        SourceFormat::Html
    );
}

#[test]
fn slice_section_utf8_safety_and_exact_reconstruction() {
    let md = "## 01 Unicode § Test — Alpha → Beta 🚀\n\nLine one with em-dash — and arrow →.\nLine two with §42.\nLine three final.";
    let doc = extract_str("unicode.md", md, SourceFormat::Markdown);
    let sec = &doc.sections[0];

    for chunk_size in [12usize, 17, 32, 64, 1024] {
        let mut rebuilt = String::new();
        let mut offset = 0usize;
        let mut pages = 0usize;
        loop {
            let slice = slice_section(sec, offset, chunk_size);
            assert!(slice.content_markdown.len() <= chunk_size);
            assert_eq!(slice.total_bytes, sec.rendered_markdown.len());
            rebuilt.push_str(&slice.content_markdown);
            pages += 1;
            if let Some(next) = slice.next_offset {
                assert!(slice.truncated);
                assert!(next > offset, "slice must make forward progress");
                offset = next;
            } else {
                assert!(!slice.truncated);
                break;
            }
            assert!(pages < 500, "infinite pagination loop");
        }
        assert_eq!(rebuilt, sec.rendered_markdown);
    }

    // Passing a mid-codepoint byte offset must never panic.
    let multi_byte_pos = sec.rendered_markdown.find('§').expect("section sign") + 1;
    let slice = slice_section(sec, multi_byte_pos, 32);
    assert!(slice.offset > multi_byte_pos);
    assert!(sec.rendered_markdown.is_char_boundary(slice.offset));

    // Past-end offset returns empty non-truncated slice.
    let eof = slice_section(sec, sec.rendered_markdown.len() + 100, 32);
    assert!(!eof.truncated);
    assert_eq!(eof.next_offset, None);
    assert_eq!(eof.content_markdown, "");
}
