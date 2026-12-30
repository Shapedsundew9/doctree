//! Deterministic canonical TOML formatter for items and outlines.
//!
//! Guarantees LF-only line endings, a single trailing newline, optional leading
//! `#:schema ...` preservation, canonical field ordering, sorted deduplicated
//! `tags`, sorted `[[links]]` by `(relation, target)`, sorted `[meta.labels]`
//! and `[ext.*]` keys, clean multiline basic strings (`"""`), and strict
//! idempotency (`fmt(fmt(x)) == fmt(x)`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Value;

use crate::hash::normalize_line_endings;
use crate::model::{Item, Link, Outline, OutlineNode};

/// Extracts a leading `#:schema ...` directive from line 1 of a TOML document, if present.
#[must_use]
pub fn extract_schema_directive(raw: &str) -> Option<&str> {
    let first_line = raw.lines().next()?.trim_end_matches('\r').trim_end();
    first_line.starts_with("#:schema").then_some(first_line)
}

/// Formats an [`Item`] as canonical, idempotent TOML with LF line endings.
///
/// If `schema_directive` is `Some`, it is emitted on line 1 (prepending
/// `"#:schema "` automatically when the caller supplies only a path/URI).
#[must_use]
pub fn format_item_toml(item: &Item, schema_directive: Option<&str>) -> String {
    let mut out = String::new();
    push_schema_directive(&mut out, schema_directive);

    push_kv_str(&mut out, "schema_version", &item.schema_version);
    push_kv_str(&mut out, "id", &item.id);
    push_kv_str(&mut out, "doc", &item.doc);
    push_kv_str(&mut out, "kind", item.kind.as_str());
    push_kv_str(&mut out, "status", item.status.as_str());
    push_kv_str(&mut out, "title", &item.title);
    push_kv_text(&mut out, "statement", &item.statement);

    if let Some(normative_notes) = &item.normative_notes {
        push_kv_text(&mut out, "normative_notes", normative_notes);
    }
    if let Some(rationale) = &item.rationale {
        push_kv_text(&mut out, "rationale", rationale);
    }
    if let Some(notes) = &item.notes {
        push_kv_text(&mut out, "notes", notes);
    }
    if !item.tags.is_empty() {
        let mut tags = item.tags.clone();
        tags.sort();
        tags.dedup();
        push_kv_str_array(&mut out, "tags", &tags);
    }

    if let Some(review) = &item.review {
        format_review(&mut out, review);
    }

    out.push_str("\n[authorship]\n");
    push_kv_str(&mut out, "origin_author", &item.authorship.origin_author);
    if !item.authorship.contributors.is_empty() {
        push_kv_str_array(&mut out, "contributors", &item.authorship.contributors);
    }
    if let Some(source_system) = &item.authorship.source_system {
        push_kv_str(&mut out, "source_system", source_system);
    }

    for prov in &item.provenance {
        out.push_str("\n[[provenance]]\n");
        push_kv_str(&mut out, "source_type", &prov.source_type);
        push_kv_str(&mut out, "ref", &prov.source_ref);
        if let Some(v) = &prov.source_hash {
            push_kv_str(&mut out, "source_hash", v);
        }
        if let Some(v) = &prov.excerpt_locator {
            push_kv_str(&mut out, "excerpt_locator", v);
        }
        if let Some(v) = &prov.captured_at {
            push_kv_str(&mut out, "captured_at", v);
        }
    }

    if !item.links.is_empty() {
        format_links(&mut out, &item.links);
    }

    if let Some(lifecycle) = &item.lifecycle {
        format_lifecycle(&mut out, lifecycle);
    }

    if let Some(meta) = &item.meta
        && !meta.labels.is_empty()
    {
        out.push_str("\n[meta.labels]\n");
        for (k, v) in &meta.labels {
            push_kv_str(&mut out, k, v);
        }
    }

    if !item.ext.is_empty() {
        format_ext_map(&mut out, &item.ext);
    }

    ensure_single_trailing_newline(&mut out);
    out
}

fn format_review(out: &mut String, review: &crate::model::ReviewInfo) {
    if review.normative_hash.is_none()
        && review.reviewed_hash.is_none()
        && review.ratified_by.is_none()
        && review.ratified_at.is_none()
    {
        return;
    }
    out.push_str("\n[review]\n");
    if let Some(v) = &review.normative_hash {
        push_kv_str(out, "normative_hash", v);
    }
    if let Some(v) = &review.reviewed_hash {
        push_kv_str(out, "reviewed_hash", v);
    }
    if let Some(v) = &review.ratified_by {
        push_kv_str(out, "ratified_by", v);
    }
    if let Some(v) = &review.ratified_at {
        push_kv_str(out, "ratified_at", v);
    }
}

fn format_links(out: &mut String, links: &[Link]) {
    let mut sorted: Vec<&Link> = links.iter().collect();
    sorted.sort_by(|a, b| {
        (
            a.relation.as_str(),
            a.target.as_str(),
            a.target_hash.as_deref(),
            a.reviewed_by.as_deref(),
            a.reviewed_at.as_deref(),
            a.note.as_deref(),
        )
            .cmp(&(
                b.relation.as_str(),
                b.target.as_str(),
                b.target_hash.as_deref(),
                b.reviewed_by.as_deref(),
                b.reviewed_at.as_deref(),
                b.note.as_deref(),
            ))
    });

    for link in sorted {
        out.push_str("\n[[links]]\n");
        push_kv_str(out, "relation", &link.relation);
        push_kv_str(out, "target", &link.target);
        if let Some(v) = &link.target_hash {
            push_kv_str(out, "target_hash", v);
        }
        if let Some(v) = &link.reviewed_by {
            push_kv_str(out, "reviewed_by", v);
        }
        if let Some(v) = &link.reviewed_at {
            push_kv_str(out, "reviewed_at", v);
        }
        if let Some(v) = &link.note {
            push_kv_text(out, "note", v);
        }
    }
}

fn format_lifecycle(out: &mut String, lifecycle: &crate::model::Lifecycle) {
    if lifecycle.supersedes.is_empty()
        && lifecycle.superseded_by.is_empty()
        && lifecycle.split_from.is_empty()
        && lifecycle.split_into.is_empty()
        && lifecycle.retired_reason.is_none()
    {
        return;
    }
    out.push_str("\n[lifecycle]\n");
    if !lifecycle.supersedes.is_empty() {
        push_kv_str_array(out, "supersedes", &lifecycle.supersedes);
    }
    if !lifecycle.superseded_by.is_empty() {
        push_kv_str_array(out, "superseded_by", &lifecycle.superseded_by);
    }
    if !lifecycle.split_from.is_empty() {
        push_kv_str_array(out, "split_from", &lifecycle.split_from);
    }
    if !lifecycle.split_into.is_empty() {
        push_kv_str_array(out, "split_into", &lifecycle.split_into);
    }
    if let Some(reason) = &lifecycle.retired_reason {
        push_kv_text(out, "retired_reason", reason);
    }
}

/// Formats an [`Outline`] as canonical, idempotent TOML with LF line endings.
///
/// If `schema_directive` is `Some`, it is emitted on line 1 (prepending
/// `"#:schema "` automatically when the caller supplies only a path/URI).
#[must_use]
pub fn format_outline_toml(outline: &Outline, schema_directive: Option<&str>) -> String {
    let mut out = String::new();
    push_schema_directive(&mut out, schema_directive);

    push_kv_str(&mut out, "schema_version", &outline.schema_version);
    push_kv_str(&mut out, "doc", &outline.doc);
    push_kv_str(&mut out, "title", &outline.title);

    for node in &outline.nodes {
        format_outline_node(&mut out, node, &["nodes"]);
    }

    ensure_single_trailing_newline(&mut out);
    out
}

fn format_outline_node(out: &mut String, node: &OutlineNode, path: &[&str]) {
    let header = path
        .iter()
        .map(|segment| format_key(segment))
        .collect::<Vec<_>>()
        .join(".");
    let _ = writeln!(out, "\n[[{header}]]");
    push_kv_str(out, "id", &node.id);
    push_kv_str(out, "kind", node.kind.as_str());
    push_kv_str(out, "title", &node.title);
    if let Some(number) = node.number {
        let _ = writeln!(out, "number = {number}");
    }
    if let Some(render) = &node.render {
        if render.columns.is_empty() {
            let _ = writeln!(
                out,
                "render = {{ style = {} }}",
                format_basic_string(render.style.as_str())
            );
        } else {
            let cols = format_string_array(&render.columns);
            let _ = writeln!(
                out,
                "render = {{ style = {}, columns = {cols} }}",
                format_basic_string(render.style.as_str())
            );
        }
    }
    if !node.items.is_empty() {
        push_kv_str_array(out, "items", &node.items);
    }

    if !node.children.is_empty() {
        let mut child_path = path.to_vec();
        child_path.push("children");
        for child in &node.children {
            format_outline_node(out, child, &child_path);
        }
    }
}

fn format_ext_map(out: &mut String, ext: &BTreeMap<String, Value>) {
    let non_object_entries: Vec<(&String, &Value)> = ext
        .iter()
        .filter(|(_, v)| !v.is_object() && !v.is_null())
        .collect();
    if !non_object_entries.is_empty() {
        out.push_str("\n[ext]\n");
        for (domain, val) in non_object_entries {
            let _ = writeln!(out, "{} = {}", format_key(domain), format_inline_value(val));
        }
    }

    for (domain, val) in ext {
        if let Value::Object(map) = val {
            let path = vec!["ext".to_owned(), domain.clone()];
            format_toml_table(out, &path, map);
        }
    }
}

fn format_toml_table(out: &mut String, path: &[String], map: &serde_json::Map<String, Value>) {
    let header = path
        .iter()
        .map(|segment| format_key(segment))
        .collect::<Vec<_>>()
        .join(".");
    let _ = writeln!(out, "\n[{header}]");

    let mut array_of_tables = Vec::new();
    let mut subtables = Vec::new();

    for (key, value) in map {
        match value {
            Value::Null => {}
            Value::Object(nested) => subtables.push((key, nested)),
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => {
                array_of_tables.push((key, items));
            }
            other => {
                let _ = writeln!(out, "{} = {}", format_key(key), format_table_value(other));
            }
        }
    }

    for (key, items) in array_of_tables {
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        let child_header = child_path
            .iter()
            .map(|segment| format_key(segment))
            .collect::<Vec<_>>()
            .join(".");
        for item in items {
            if let Value::Object(obj) = item {
                format_array_table_entry(out, &child_header, &child_path, obj);
            }
        }
    }

    for (key, nested) in subtables {
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        format_toml_table(out, &child_path, nested);
    }
}

fn format_array_table_entry(
    out: &mut String,
    header: &str,
    path: &[String],
    map: &serde_json::Map<String, Value>,
) {
    let _ = writeln!(out, "\n[[{header}]]");

    let mut subtables = Vec::new();
    let mut nested_arrays = Vec::new();

    for (key, value) in map {
        match value {
            Value::Null => {}
            Value::Object(nested) => subtables.push((key, nested)),
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => {
                nested_arrays.push((key, items));
            }
            other => {
                let _ = writeln!(out, "{} = {}", format_key(key), format_table_value(other));
            }
        }
    }

    for (key, items) in nested_arrays {
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        let child_header = child_path
            .iter()
            .map(|segment| format_key(segment))
            .collect::<Vec<_>>()
            .join(".");
        for item in items {
            if let Value::Object(obj) = item {
                format_array_table_entry(out, &child_header, &child_path, obj);
            }
        }
    }

    for (key, nested) in subtables {
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        format_toml_table(out, &child_path, nested);
    }
}

fn format_table_value(value: &Value) -> String {
    match value {
        Value::String(s) => format_text_string(s),
        other => format_inline_value(other),
    }
}

fn format_inline_value(value: &Value) -> String {
    match value {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format_basic_string(&normalize_line_endings(s)),
        Value::Array(items) => {
            let rendered: Vec<String> = items
                .iter()
                .filter(|v| !v.is_null())
                .map(format_inline_value)
                .collect();
            format!("[{}]", rendered.join(", "))
        }
        Value::Object(map) => {
            if map.is_empty() {
                return "{}".to_owned();
            }
            let pairs: Vec<String> = map
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| format!("{} = {}", format_key(k), format_inline_value(v)))
                .collect();
            format!("{{ {} }}", pairs.join(", "))
        }
        Value::Null => "\"\"".to_owned(),
    }
}

fn push_schema_directive(out: &mut String, directive: Option<&str>) {
    let Some(raw) = directive else {
        return;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.starts_with("#:schema") {
        let _ = writeln!(out, "{trimmed}");
    } else {
        let _ = writeln!(out, "#:schema {trimmed}");
    }
}

fn push_kv_str(out: &mut String, key: &str, value: &str) {
    let normalized = normalize_line_endings(value);
    let _ = writeln!(
        out,
        "{} = {}",
        format_key(key),
        format_basic_string(&normalized)
    );
}

fn push_kv_text(out: &mut String, key: &str, value: &str) {
    let _ = writeln!(out, "{} = {}", format_key(key), format_text_string(value));
}

fn push_kv_str_array(out: &mut String, key: &str, values: &[String]) {
    let _ = writeln!(out, "{} = {}", format_key(key), format_string_array(values));
}

fn format_string_array(values: &[String]) -> String {
    let encoded: Vec<String> = values
        .iter()
        .map(|s| format_basic_string(&normalize_line_endings(s)))
        .collect();
    format!("[{}]", encoded.join(", "))
}

pub(crate) fn format_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        key.to_owned()
    } else {
        format_basic_string(&normalize_line_endings(key))
    }
}

fn format_text_string(value: &str) -> String {
    let normalized = normalize_line_endings(value);
    if normalized.contains('\n') {
        format_multiline_string(&normalized)
    } else {
        format_basic_string(&normalized)
    }
}

pub(crate) fn format_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_multiline_string(normalized_lf: &str) -> String {
    let mut out = String::with_capacity(normalized_lf.len() + 8);
    out.push_str("\"\"\"\n");

    let chars: Vec<char> = normalized_lf.chars().collect();
    let mut consecutive_quotes = 0usize;

    for (idx, &ch) in chars.iter().enumerate() {
        match ch {
            '"' => {
                let all_remaining_quotes = chars[idx + 1..].iter().all(|&c| c == '"');
                if all_remaining_quotes || consecutive_quotes >= 2 {
                    out.push_str("\\\"");
                    consecutive_quotes = 0;
                } else {
                    out.push('"');
                    consecutive_quotes += 1;
                }
            }
            '\\' => {
                out.push_str("\\\\");
                consecutive_quotes = 0;
            }
            '\n' => {
                out.push('\n');
                consecutive_quotes = 0;
            }
            '\t' => {
                out.push('\t');
                consecutive_quotes = 0;
            }
            '\u{0008}' => {
                out.push_str("\\b");
                consecutive_quotes = 0;
            }
            '\u{000C}' => {
                out.push_str("\\f");
                consecutive_quotes = 0;
            }
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
                consecutive_quotes = 0;
            }
            c => {
                out.push(c);
                consecutive_quotes = 0;
            }
        }
    }

    out.push_str("\"\"\"");
    out
}

fn ensure_single_trailing_newline(out: &mut String) {
    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
}
