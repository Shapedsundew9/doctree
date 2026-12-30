//! HTML5 DOM extractor using `scraper`.

use scraper::{ElementRef, Html, Node, Selector};

use crate::model::{DiagramFormat, ExtractedDocument, SourceFormat};
use crate::slice::{DocumentBuilder, clean_heading, collapse_whitespace, normalize_code_block};

/// Extracts a structured document from an HTML5 string.
#[must_use]
pub(crate) fn extract_html(
    source_path: String,
    source_hash: String,
    raw_bytes: usize,
    content: &str,
) -> ExtractedDocument {
    let document = Html::parse_document(content);
    let mut builder = DocumentBuilder::new();
    let mut title = extract_title_tag(&document);

    let root = select_content_root(&document);
    walk_children(root, &mut builder, &mut title, None);

    builder.finish(
        source_path,
        SourceFormat::Html,
        title,
        source_hash,
        raw_bytes,
    )
}

fn extract_title_tag(document: &Html) -> Option<String> {
    let sel = Selector::parse("title").ok()?;
    let el = document.select(&sel).next()?;
    let text = collapse_whitespace(&el.text().collect::<String>());
    (!text.is_empty()).then_some(text)
}

fn select_content_root(document: &Html) -> ElementRef<'_> {
    for selector_str in ["main", "article", "body"] {
        if let Ok(sel) = Selector::parse(selector_str)
            && let Some(el) = document.select(&sel).next()
        {
            return el;
        }
    }
    document.root_element()
}

fn walk_children(
    parent: ElementRef<'_>,
    builder: &mut DocumentBuilder,
    title: &mut Option<String>,
    figure_caption: Option<&str>,
) {
    for child in parent.children() {
        if let Some(el) = ElementRef::wrap(child) {
            walk_element(el, builder, title, figure_caption);
        }
    }
}

fn walk_element(
    el: ElementRef<'_>,
    builder: &mut DocumentBuilder,
    title: &mut Option<String>,
    figure_caption: Option<&str>,
) {
    let tag = el.value().name();

    if should_skip_element(el, tag) {
        return;
    }

    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = tag.as_bytes()[1] - b'0';
            let heading_text = clean_heading(&collect_inline_text(el, true));
            if !heading_text.is_empty() {
                if level == 1 && title.is_none() {
                    *title = Some(heading_text.clone());
                }
                builder.start_section(level, &heading_text);
            }
        }
        "p" => handle_paragraph(el, builder),
        "ul" => {
            let items = collect_list_items(el, 0);
            builder.push_list(false, items);
        }
        "ol" => {
            let items = collect_list_items(el, 0);
            builder.push_list(true, items);
        }
        "table" => handle_table(el, builder),
        "pre" => handle_pre(el, builder, None),
        "svg" => handle_svg(el, builder, figure_caption),
        "blockquote" => handle_blockquote(el, builder),
        "details" => handle_details(el, builder, title),
        "figure" => handle_figure(el, builder, title),
        "img" => handle_img(el, builder),
        "figcaption" => {
            // Handled explicitly inside `handle_figure`.
            if figure_caption.is_none() {
                let text = collapse_whitespace(&collect_inline_text(el, false));
                builder.push_paragraph(&text);
            }
        }
        "div" | "section" | "article" | "header" | "main" => {
            if has_class(el, "mermaid") {
                handle_mermaid_container(el, builder);
                return;
            }
            if has_class(el, "code-block") && handle_code_block_wrapper(el, builder) {
                return;
            }
            if has_class(el, "callout") {
                handle_callout(el, builder, title);
                return;
            }
            if has_class(el, "code-header") || has_class(el, "tab-bar") {
                return;
            }
            if !has_block_descendant(el) {
                let text = collapse_whitespace(&collect_inline_text(el, false));
                if !text.is_empty() {
                    builder.push_paragraph(&text);
                }
                return;
            }
            walk_children(el, builder, title, figure_caption);
        }
        _ => {
            if has_block_descendant(el) {
                walk_children(el, builder, title, figure_caption);
            } else {
                let text = collapse_whitespace(&collect_inline_text(el, false));
                if !text.is_empty() {
                    builder.push_paragraph(&text);
                }
            }
        }
    }
}

fn should_skip_element(el: ElementRef<'_>, tag: &str) -> bool {
    if matches!(
        tag,
        "style"
            | "script"
            | "noscript"
            | "template"
            | "nav"
            | "aside"
            | "footer"
            | "button"
            | "head"
    ) {
        return true;
    }

    if el.value().attr("hidden").is_some() {
        return true;
    }

    if el.value().attr("role") == Some("tablist") {
        return true;
    }

    if has_class(el, "copy-btn") || has_class(el, "anchor-link") || has_class(el, "headerlink") {
        return true;
    }

    if el
        .value()
        .attr("aria-hidden")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        && tag != "svg"
        && !has_class(el, "mermaid")
        && !contains_diagram(el)
    {
        return true;
    }

    false
}

fn contains_diagram(el: ElementRef<'_>) -> bool {
    if let Ok(sel) = Selector::parse("svg, .mermaid") {
        return el.select(&sel).next().is_some();
    }
    false
}

fn handle_paragraph(el: ElementRef<'_>, builder: &mut DocumentBuilder) {
    if has_block_descendant(el) {
        let mut inline_buf = String::new();
        for child in el.children() {
            match child.value() {
                Node::Text(t) => inline_buf.push_str(t),
                Node::Element(_) => {
                    if let Some(child_el) = ElementRef::wrap(child) {
                        let ctag = child_el.value().name();
                        if is_block_tag(ctag) || ctag == "img" || ctag == "svg" {
                            let flushed = collapse_whitespace(&inline_buf);
                            builder.push_paragraph(&flushed);
                            inline_buf.clear();
                            let mut dummy_title = None;
                            walk_element(child_el, builder, &mut dummy_title, None);
                        } else if !should_skip_element(child_el, ctag) {
                            inline_buf.push_str(&collect_inline_text(child_el, false));
                        }
                    }
                }
                _ => {}
            }
        }
        builder.push_paragraph(&collapse_whitespace(&inline_buf));
    } else {
        let text = collapse_whitespace(&collect_inline_text(el, false));
        builder.push_paragraph(&text);
    }
}

fn collect_list_items(list_el: ElementRef<'_>, depth: usize) -> Vec<String> {
    let mut items = Vec::new();
    let indent = "  ".repeat(depth);

    for child in list_el.children() {
        let Some(li) = ElementRef::wrap(child) else {
            continue;
        };
        if li.value().name() != "li" || should_skip_element(li, "li") {
            continue;
        }

        let mut item_text = String::new();
        let mut nested_items = Vec::new();

        for li_child in li.children() {
            match li_child.value() {
                Node::Text(t) => item_text.push_str(t),
                Node::Element(_) => {
                    let Some(sub_el) = ElementRef::wrap(li_child) else {
                        continue;
                    };
                    let sub_tag = sub_el.value().name();
                    if should_skip_element(sub_el, sub_tag) {
                        continue;
                    }
                    match sub_tag {
                        "ul" => {
                            let sub = collect_list_items(sub_el, depth + 1);
                            nested_items.extend(sub);
                        }
                        "ol" => {
                            for (i, s) in collect_list_items(sub_el, depth + 1)
                                .into_iter()
                                .enumerate()
                            {
                                if s.starts_with(&"  ".repeat(depth + 2)) {
                                    nested_items.push(s);
                                } else {
                                    let trimmed = s.trim_start();
                                    nested_items.push(format!(
                                        "{}{}. {trimmed}",
                                        "  ".repeat(depth + 1),
                                        i + 1
                                    ));
                                }
                            }
                        }
                        _ => {
                            let piece = collect_inline_text(sub_el, false);
                            if !piece.is_empty() {
                                if !item_text.is_empty()
                                    && !item_text.ends_with(char::is_whitespace)
                                    && !piece.starts_with(char::is_whitespace)
                                    && is_block_tag(sub_tag)
                                {
                                    item_text.push(' ');
                                }
                                item_text.push_str(&piece);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        let cleaned = collapse_whitespace(&item_text);
        if !cleaned.is_empty() {
            if depth == 0 {
                items.push(cleaned);
            } else {
                items.push(format!("{indent}- {cleaned}"));
            }
        }
        items.extend(nested_items);
    }

    items
}

fn handle_table(table_el: ElementRef<'_>, builder: &mut DocumentBuilder) {
    let caption = Selector::parse("caption").ok().and_then(|sel| {
        table_el
            .select(&sel)
            .next()
            .map(|cap| collapse_whitespace(&collect_inline_text(cap, false)))
    });
    let caption = caption.filter(|c| !c.is_empty());

    let mut headers: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();

    for section in table_el.children().filter_map(ElementRef::wrap) {
        let stag = section.value().name();
        if should_skip_element(section, stag) {
            continue;
        }
        match stag {
            "thead" => {
                for tr in direct_elements_named(section, "tr") {
                    let cells = collect_row_cells(tr);
                    if !cells.is_empty() && headers.is_empty() {
                        headers = cells;
                    } else if !cells.is_empty() {
                        rows.push(cells);
                    }
                }
            }
            "tbody" | "tfoot" => {
                for tr in direct_elements_named(section, "tr") {
                    let cells = collect_row_cells(tr);
                    if !cells.is_empty() {
                        if headers.is_empty() && is_header_only_row(tr) {
                            headers = cells;
                        } else {
                            rows.push(cells);
                        }
                    }
                }
            }
            "tr" => {
                let cells = collect_row_cells(section);
                if !cells.is_empty() {
                    if headers.is_empty() && is_header_only_row(section) {
                        headers = cells;
                    } else {
                        rows.push(cells);
                    }
                }
            }
            _ => {}
        }
    }

    builder.push_table(caption, headers, rows);
}

fn direct_elements_named<'a>(el: ElementRef<'a>, name: &'static str) -> Vec<ElementRef<'a>> {
    el.children()
        .filter_map(ElementRef::wrap)
        .filter(|child| child.value().name() == name)
        .collect()
}

fn is_header_only_row(tr: ElementRef<'_>) -> bool {
    let mut has_th = false;
    for cell in tr.children().filter_map(ElementRef::wrap) {
        match cell.value().name() {
            "th" => has_th = true,
            "td" => return false,
            _ => {}
        }
    }
    has_th
}

fn collect_row_cells(tr: ElementRef<'_>) -> Vec<String> {
    tr.children()
        .filter_map(ElementRef::wrap)
        .filter(|cell| matches!(cell.value().name(), "th" | "td"))
        .map(|cell| collapse_whitespace(&collect_inline_text(cell, false)))
        .collect()
}

fn handle_code_block_wrapper(el: ElementRef<'_>, builder: &mut DocumentBuilder) -> bool {
    let Ok(pre_sel) = Selector::parse("pre") else {
        return false;
    };
    let Some(target_pre) = el.select(&pre_sel).next() else {
        return false;
    };

    let lang_hint = Selector::parse(".lang-tag").ok().and_then(|sel| {
        el.select(&sel)
            .next()
            .map(|tag_el| tag_el.text().collect::<String>())
            .and_then(|raw| normalize_lang_hint(&raw))
    });

    handle_pre(target_pre, builder, lang_hint);
    true
}

fn handle_pre(el: ElementRef<'_>, builder: &mut DocumentBuilder, fallback_lang: Option<String>) {
    let code_el = Selector::parse("code")
        .ok()
        .and_then(|sel| el.select(&sel).next());

    let detected_lang = extract_code_language(el)
        .or_else(|| code_el.and_then(extract_code_language))
        .or(fallback_lang);

    let raw_code = match code_el {
        Some(c) => c.text().collect::<String>(),
        None => el.text().collect::<String>(),
    };
    let code = normalize_code_block(&raw_code);

    if detected_lang
        .as_deref()
        .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
        || has_class(el, "mermaid")
    {
        builder.push_diagram(DiagramFormat::Mermaid, None, Some(code), Vec::new(), 0);
    } else {
        builder.push_code_block(detected_lang, code);
    }
}

fn handle_mermaid_container(el: ElementRef<'_>, builder: &mut DocumentBuilder) {
    let raw = el.text().collect::<String>();
    let code = normalize_code_block(&raw);
    if !code.is_empty() {
        let label = el
            .value()
            .attr("aria-label")
            .map(collapse_whitespace)
            .filter(|s| !s.is_empty());
        builder.push_diagram(DiagramFormat::Mermaid, label, Some(code), Vec::new(), 0);
    }
}

fn handle_svg(el: ElementRef<'_>, builder: &mut DocumentBuilder, figure_caption: Option<&str>) {
    let raw_bytes_omitted = el.html().len();
    let aria_label = el
        .value()
        .attr("aria-label")
        .map(collapse_whitespace)
        .filter(|s| !s.is_empty());

    let svg_title = Selector::parse("title").ok().and_then(|sel| {
        el.select(&sel)
            .next()
            .map(|t| collapse_whitespace(&t.text().collect::<String>()))
            .filter(|s| !s.is_empty())
    });

    let svg_desc = Selector::parse("desc").ok().and_then(|sel| {
        el.select(&sel)
            .next()
            .map(|t| collapse_whitespace(&t.text().collect::<String>()))
            .filter(|s| !s.is_empty())
    });

    let mut extracted_texts = Vec::new();
    if let Ok(text_sel) = Selector::parse("text") {
        for text_el in el.select(&text_sel) {
            let joined = collect_svg_text(text_el);
            if !joined.is_empty() {
                extracted_texts.push(joined);
            }
        }
    }

    // Ignore tiny decorative icons that carry no diagram semantics.
    let meaningful = aria_label.is_some() || svg_title.is_some() || extracted_texts.len() >= 2;
    if !meaningful {
        return;
    }

    let label = aria_label
        .or(svg_title)
        .or_else(|| figure_caption.map(str::to_string));

    if let Some(desc) = svg_desc
        && !extracted_texts.contains(&desc)
    {
        extracted_texts.insert(0, desc);
    }

    builder.push_diagram(
        DiagramFormat::Svg,
        label,
        None,
        extracted_texts,
        raw_bytes_omitted,
    );
}

fn collect_svg_text(text_el: ElementRef<'_>) -> String {
    let mut parts = Vec::new();
    for child in text_el.children() {
        match child.value() {
            Node::Text(t) => {
                let s = collapse_whitespace(t);
                if !s.is_empty() {
                    parts.push(s);
                }
            }
            Node::Element(_) => {
                if let Some(el) = ElementRef::wrap(child) {
                    let s = collapse_whitespace(&el.text().collect::<String>());
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    collapse_whitespace(&parts.join(" "))
}

fn handle_blockquote(el: ElementRef<'_>, builder: &mut DocumentBuilder) {
    let text = collapse_whitespace(&collect_inline_text(el, false));
    builder.push_callout("blockquote".to_string(), &text);
}

fn handle_details(el: ElementRef<'_>, builder: &mut DocumentBuilder, title: &mut Option<String>) {
    for child in el.children().filter_map(ElementRef::wrap) {
        if child.value().name() == "summary" {
            let summary_text = collapse_whitespace(&collect_inline_text(child, false));
            builder.push_callout("details".to_string(), &summary_text);
        } else {
            walk_element(child, builder, title, None);
        }
    }
}

fn handle_figure(el: ElementRef<'_>, builder: &mut DocumentBuilder, title: &mut Option<String>) {
    let caption = Selector::parse("figcaption").ok().and_then(|sel| {
        el.select(&sel)
            .next()
            .map(|cap| collapse_whitespace(&collect_inline_text(cap, false)))
            .filter(|s| !s.is_empty())
    });

    walk_children(el, builder, title, caption.as_deref());

    if let Some(cap) = caption {
        builder.push_paragraph(&cap);
    }
}

fn handle_callout(el: ElementRef<'_>, builder: &mut DocumentBuilder, title: &mut Option<String>) {
    let kind = if has_class(el, "callout-amber") || has_class(el, "warning") {
        "warning"
    } else if has_class(el, "callout-sage") || has_class(el, "tip") {
        "tip"
    } else {
        "note"
    };

    let mut prose_parts = Vec::new();
    let mut deferred_blocks = Vec::new();

    for child in el.children().filter_map(ElementRef::wrap) {
        let ctag = child.value().name();
        if should_skip_element(child, ctag) {
            continue;
        }
        if has_class(child, "callout-title") || matches!(ctag, "p" | "span" | "strong" | "em") {
            if has_block_descendant(child) {
                deferred_blocks.push(child);
            } else {
                let text = collapse_whitespace(&collect_inline_text(child, false));
                if !text.is_empty() {
                    prose_parts.push(text);
                }
            }
        } else {
            deferred_blocks.push(child);
        }
    }

    if !prose_parts.is_empty() {
        builder.push_callout(kind.to_string(), &prose_parts.join("\n"));
    }

    for blk in deferred_blocks {
        walk_element(blk, builder, title, None);
    }
}

fn handle_img(el: ElementRef<'_>, builder: &mut DocumentBuilder) {
    let Some(src) = el.value().attr("src") else {
        return;
    };
    let alt = el
        .value()
        .attr("alt")
        .map(collapse_whitespace)
        .filter(|s| !s.is_empty());
    let title = el
        .value()
        .attr("title")
        .map(collapse_whitespace)
        .filter(|s| !s.is_empty());
    builder.push_image(alt, title, src);
}

fn collect_inline_text(el: ElementRef<'_>, is_heading: bool) -> String {
    let mut out = String::new();
    collect_inline_into(el, is_heading, false, &mut out);
    out
}

fn collect_inline_into(el: ElementRef<'_>, is_heading: bool, inside_code: bool, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(_) => {
                let Some(child_el) = ElementRef::wrap(child) else {
                    continue;
                };
                let ctag = child_el.value().name();
                if should_skip_element(child_el, ctag) {
                    continue;
                }
                if is_heading && (ctag == "svg" || is_anchor_link(child_el)) {
                    continue;
                }
                if ctag == "br" {
                    out.push(' ');
                    continue;
                }
                if ctag == "code" && !inside_code {
                    let inner = child_el.text().collect::<String>();
                    let trimmed = inner.trim();
                    if !trimmed.is_empty() && !trimmed.contains('`') && !trimmed.contains('\n') {
                        out.push('`');
                        out.push_str(trimmed);
                        out.push('`');
                    } else {
                        out.push_str(&inner);
                    }
                    continue;
                }
                if matches!(ctag, "div" | "p" | "li" | "tr") && !out.is_empty() {
                    out.push(' ');
                }
                collect_inline_into(child_el, is_heading, inside_code || ctag == "code", out);
            }
            _ => {}
        }
    }
}

fn is_anchor_link(el: ElementRef<'_>) -> bool {
    if el.value().name() != "a" {
        return false;
    }
    let has_hash_href = el.value().attr("href").is_some_and(|h| h.starts_with('#'));
    let text = el.text().collect::<String>();
    let trimmed = text.trim();
    has_hash_href && (trimmed == "#" || trimmed == "¶" || trimmed.is_empty())
}

fn has_class(el: ElementRef<'_>, class_name: &str) -> bool {
    el.value()
        .classes()
        .any(|c| c.eq_ignore_ascii_case(class_name))
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "h1" | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "p"
            | "ul"
            | "ol"
            | "table"
            | "pre"
            | "blockquote"
            | "details"
            | "figure"
            | "div"
            | "section"
            | "article"
            | "header"
            | "main"
            | "svg"
    )
}

fn has_block_descendant(el: ElementRef<'_>) -> bool {
    for child in el.children().filter_map(ElementRef::wrap) {
        let ctag = child.value().name();
        if should_skip_element(child, ctag) {
            continue;
        }
        if is_block_tag(ctag) || has_block_descendant(child) {
            return true;
        }
    }
    false
}

fn extract_code_language(el: ElementRef<'_>) -> Option<String> {
    for class in el.value().classes() {
        if let Some(lang) = class
            .strip_prefix("language-")
            .or_else(|| class.strip_prefix("lang-"))
            && !lang.is_empty()
        {
            return Some(lang.to_ascii_lowercase());
        }
    }
    None
}

fn normalize_lang_hint(raw: &str) -> Option<String> {
    let first = raw.split(['·', '|', '-', ',']).next().map_or("", str::trim);
    let lower = first.to_ascii_lowercase();
    match lower.as_str() {
        "toml" | "json" | "yaml" | "yml" | "sql" | "rust" | "rs" | "bash" | "sh" | "mermaid"
        | "xml" | "html" | "css" | "js" | "javascript" | "ts" | "typescript" | "python" | "py"
        | "markdown" | "md" | "text" | "txt" => Some(lower),
        _ => None,
    }
}
