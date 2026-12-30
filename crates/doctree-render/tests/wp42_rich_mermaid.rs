use std::fs;
use std::path::Path;

use doctree_core::load_workspace;
use doctree_render::{RenderOptions, render_html, render_markdown};
use tempfile::TempDir;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

fn create_rich_workspace() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();

    write_file(
        &root.join("doctree.toml"),
        r#"[project]
name = "Rich Render Test"
schema_version = "1.0"

[storage]
shard_depth = 2

[documents.arch]
path = "docs/arch"
prefix = "AR"
profile = "architecture"
"#,
    );

    write_file(
        &root.join("docs/arch/outline.toml"),
        r#"schema_version = "1.0"
doc = "arch"
title = "Architecture Diagrams"

[[nodes]]
id = "sec-diagrams"
kind = "section"
title = "Flows"
number = true
render = { style = "bullet_list" }
items = ["AR-2A3B4C5D", "AR-3B4C5D6E", "AR-4C5D6E7F"]
"#,
    );

    write_file(
        &root.join("docs/arch/items/2A/AR-2A3B4C5D.toml"),
        r#"schema_version = "1.0"
id = "AR-2A3B4C5D"
doc = "arch"
kind = "decision"
status = "active"
title = "Ingestion pipeline flow"
statement = """
Parse HTML and Markdown deterministically.

Second paragraph explaining <safety> & escaping."""
notes = '''
High-level pipeline:

```mermaid
flowchart LR
  Source --> Extract
  Extract --> Output
```

After diagram prose.'''

[authorship]
origin_author = "alice"
"#,
    );

    write_file(
        &root.join("docs/arch/items/3B/AR-3B4C5D6E.toml"),
        r#"schema_version = "1.0"
id = "AR-3B4C5D6E"
doc = "arch"
kind = "note"
status = "active"
title = "XSS resistance test"
statement = "Inline <script>alert(1)</script> must be escaped."
normative_notes = '''
```rust" onclick="alert(1)
let bad = "<script>alert(2)</script>";
```'''

[authorship]
origin_author = "alice"
"#,
    );

    write_file(
        &root.join("docs/arch/items/4C/AR-4C5D6E7F.toml"),
        r#"schema_version = "1.0"
id = "AR-4C5D6E7F"
doc = "arch"
kind = "principle"
status = "active"
title = "Simple single-paragraph item"
statement = """
Soft-wrapped single paragraph
stays collapsed in Markdown."""

[authorship]
origin_author = "alice"
"#,
    );

    dir
}

#[test]
fn mermaid_and_code_blocks_render_safely_in_markdown_and_html() {
    let dir = create_rich_workspace();
    let ws = load_workspace(dir.path()).expect("load workspace");
    let opts = RenderOptions::default();

    let md = render_markdown(&ws, "arch", &opts).expect("render markdown");
    let html = render_html(&ws, "arch", &opts).expect("render html");

    // Markdown preserves fenced Mermaid block indented inside the nested Notes bullet.
    assert!(
        md.contains("    ```mermaid\n    flowchart LR\n      Source --> Extract\n      Extract --> Output\n    ```"),
        "expected indented mermaid fence in markdown:\n{md}"
    );
    assert!(
        md.contains("  Second paragraph explaining <safety> & escaping."),
        "expected indented second paragraph in markdown:\n{md}"
    );
    // Fence starting at beginning of normative_notes gets a blank line after label.
    assert!(
        md.contains("  - *Normative notes:*\n\n    ```rust\" onclick=\"alert(1)"),
        "expected blank line before leading fence:\n{md}"
    );
    // Simple single-paragraph item stays collapsed identically to md_inline.
    assert!(
        md.contains("Soft-wrapped single paragraph stays collapsed in Markdown."),
        "expected single-paragraph collapse in markdown:\n{md}"
    );

    // HTML wraps Mermaid diagram in <figure class="diagram-block" data-diagram="mermaid">.
    assert!(
        html.contains(
            "<figure class=\"diagram-block\" data-diagram=\"mermaid\"><figcaption>Mermaid Diagram</figcaption><pre class=\"code-block\"><code class=\"language-mermaid\">flowchart LR\n  Source --&gt; Extract\n  Extract --&gt; Output</code></pre></figure>"
        ),
        "expected safe mermaid figure in html:\n{html}"
    );
    // Multi-paragraph statement uses <p> tags inside <div>.
    assert!(html.contains("<p>Parse HTML and Markdown deterministically.</p><p>Second paragraph explaining &lt;safety&gt; &amp; escaping.</p>"));
    // HTML CSS defines .code-block and .diagram-block.
    assert!(html.contains(".code-block {"));
    assert!(html.contains(".diagram-block {"));
    // Zero external CDNs, zero inline <script> execution.
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;&#x2f;script&gt;"));
    assert!(html.contains("&lt;script&gt;alert(2)&lt;&#x2f;script&gt;"));
    // Language info string is sanitized so no attribute injection is possible.
    assert!(!html.contains("onclick="));
    assert!(html.contains("<code class=\"language-rust\">"));
    // Byte-for-byte determinism.
    assert_eq!(
        render_html(&ws, "arch", &opts).expect("re-render html"),
        html
    );
    assert_eq!(
        render_markdown(&ws, "arch", &opts).expect("re-render md"),
        md
    );
}
