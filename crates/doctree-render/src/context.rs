//! Deterministic, `BTreeMap`-backed template view models and dotted-path resolver.
//!
//! All data structures in this module are strictly ordered and free of volatile
//! metadata (no timestamps, hostnames, absolute paths, or unordered maps).

use std::collections::{BTreeMap, BTreeSet};

use doctree_core::{
    Item, ItemStatus, LoadedDocument, LoadedItem, LoadedWorkspace, NumberedNode, RenderStyle,
    is_tombstone,
};
use serde::Serialize;

use crate::{RenderError, RenderOptions};

/// Default columns used when a `table` node omits `columns`.
const DEFAULT_TABLE_COLUMNS: &[&str] = &["display_num", "id", "title", "status", "statement"];

/// Complete template context for rendering a document or section preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentContext {
    /// Workspace project name from `doctree.toml`.
    pub project_name: String,
    /// Document slug.
    pub doc: String,
    /// Human-readable document title.
    pub title: String,
    /// Effective document ID prefix.
    pub prefix: String,
    /// Whether `draft` items are included in this render.
    pub include_drafts: bool,
    /// `true` when rendering a single section preview via `render_section_preview`.
    pub is_preview: bool,
    /// Node ID when `is_preview` is `true`.
    pub preview_node_id: Option<String>,
    /// Ordered sections to render in the main body.
    pub sections: Vec<SectionContext>,
    /// Tombstone items (`split`, `merged`, `retired`) sorted by permanent ID.
    pub tombstones: Vec<TombstoneContext>,
    /// Convenience flag indicating whether `tombstones` is non-empty.
    pub has_tombstones: bool,
}

/// Template context for a single outline section or subsection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SectionContext {
    /// Stable outline node identifier (used as section anchor).
    pub id: String,
    /// Structural node kind (`"section"` or `"subsection"`).
    pub kind: String,
    /// Section title without numbering prefix.
    pub title: String,
    /// Computed hierarchical display number (e.g., `"§1"`, `"§2.1"`).
    pub display_num: Option<String>,
    /// Combined heading text (e.g., `"§1 The Problem"` or `"The Problem"`).
    pub heading_text: String,
    /// Zero-based outline nesting depth.
    pub depth: usize,
    /// Heading level clamped to `2..=6` (`1` is reserved for the document title).
    pub heading_level: usize,
    /// Global pre-order sort order from `outline.toml`.
    pub sort_order: usize,
    /// Presentation style (`"bullet_list"` or `"table"`).
    pub style: String,
    /// Resolved table columns (populated only when `style == "table"`).
    pub columns: Vec<TableColumnContext>,
    /// Resolved table rows (populated only when `style == "table"`).
    pub rows: Vec<TableRowContext>,
    /// Visible non-tombstone items placed directly under this section.
    pub items: Vec<ItemContext>,
    /// Deprecated items in this section (used for notices beneath tables).
    pub deprecated_items: Vec<ItemContext>,
    /// Ordered child subsections.
    pub children: Vec<SectionContext>,
}

/// Column definition for table-style sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableColumnContext {
    /// Dotted field path (e.g., `"ext.verification.protocol"`).
    pub path: String,
    /// Human-readable column heading.
    pub label: String,
}

/// Single row inside a table-style section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableRowContext {
    /// Permanent item ID.
    pub item_id: String,
    /// Unique HTML/Markdown anchor identifier for this placement.
    pub anchor_id: String,
    /// Computed outline display number, if numbered.
    pub display_num: Option<String>,
    /// Lifecycle status string.
    pub status: String,
    /// Optional human-readable lifecycle badge (e.g., `"Proposed"`, `"Draft"`, `"Deprecated"`).
    pub status_badge: Option<String>,
    /// Inline status badge prefix (e.g., `"[Proposed] "`) when status column is absent.
    pub inline_badge: String,
    /// Whether the table columns already include `"status"`.
    pub has_status_column: bool,
    /// Ordered cells aligned with `SectionContext::columns`.
    pub cells: Vec<TableCellContext>,
}

/// Single formatted cell value inside a [`TableRowContext`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableCellContext {
    /// Source column field path.
    pub column: String,
    /// Formatted plain-text value (`""` if absent).
    pub value: String,
}

/// Template context for a single rendered non-tombstone item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemContext {
    /// Permanent Crockford Base32 item ID.
    pub id: String,
    /// Unique HTML/Markdown anchor ID for this placement.
    pub anchor_id: String,
    /// Document slug owning this item.
    pub doc: String,
    /// Canonical item kind string.
    pub kind: String,
    /// Canonical item status string.
    pub status: String,
    /// Item title.
    pub title: String,
    /// Item normative statement.
    pub statement: String,
    /// Optional additional normative notes.
    pub normative_notes: Option<String>,
    /// Optional non-normative rationale.
    pub rationale: Option<String>,
    /// Optional non-normative notes.
    pub notes: Option<String>,
    /// Sorted, deduplicated non-normative tags.
    pub tags: Vec<String>,
    /// Computed hierarchical display number (e.g., `"§3.1"`).
    pub display_num: Option<String>,
    /// Global pre-order sort order.
    pub sort_order: usize,
    /// Computed canonical SHA-256 normative hash.
    pub normative_hash: String,
    /// Optional human-readable lifecycle badge (e.g., `"Proposed"`, `"Draft"`, `"Deprecated"`).
    pub status_badge: Option<String>,
    /// Whether `review.reviewed_hash` matches `normative_hash`.
    pub is_ratified: bool,
    /// Traceability links sorted deterministically by `(relation, target)`.
    pub links: Vec<LinkContext>,
    /// Lineage and deprecation metadata.
    pub lifecycle: LifecycleContext,
    /// Sorted repository metadata labels.
    pub labels: BTreeMap<String, String>,
    /// Registered domain extension payloads keyed deterministically.
    pub ext: BTreeMap<String, serde_json::Value>,
}

/// Reference to another item from lifecycle metadata or links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRefContext {
    /// Target permanent item ID.
    pub id: String,
    /// Target item title if resolved in the workspace.
    pub title: Option<String>,
    /// Whether the target belongs to the rendered document.
    pub in_doc: bool,
    /// Whether the target is a tombstone item.
    pub is_tombstone: bool,
    /// Whether an anchor `#<id>` exists in the rendered output.
    pub has_anchor: bool,
}

/// Traceability link context sorted by `(relation, target)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkContext {
    /// Relation name (e.g., `"verified_by"`, `"justified_by"`).
    pub relation: String,
    /// Target permanent item ID.
    pub target: String,
    /// Target item title if resolved in the workspace.
    pub target_title: Option<String>,
    /// Whether an anchor `#<target>` exists in the rendered output.
    pub has_anchor: bool,
    /// Whether the target is a tombstone item.
    pub target_is_tombstone: bool,
    /// Optional explanatory note.
    pub note: Option<String>,
}

/// Lineage metadata attached to an [`ItemContext`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LifecycleContext {
    /// IDs of items superseded by this item (sorted).
    pub supersedes: Vec<String>,
    /// Replacement items that supersede this item (sorted by ID).
    pub superseded_by: Vec<LinkRefContext>,
    /// IDs from which this item was split (sorted).
    pub split_from: Vec<String>,
    /// Replacement items produced when splitting this item (sorted by ID).
    pub split_into: Vec<LinkRefContext>,
    /// Optional documented reason when deprecated or retired.
    pub retired_reason: Option<String>,
}

/// Entry in the sorted Tombstone Appendix (`split`, `merged`, `retired`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TombstoneContext {
    /// Permanent item ID.
    pub id: String,
    /// Anchor identifier for the appendix entry.
    pub anchor_id: String,
    /// Canonical item kind string.
    pub kind: String,
    /// Canonical status string (`"split"`, `"merged"`, or `"retired"`).
    pub status: String,
    /// Display status badge (e.g., `"Split"`, `"Merged"`, `"Retired"`).
    pub status_label: String,
    /// Item title.
    pub title: String,
    /// Preserved statement text.
    pub statement: String,
    /// Replacement items (for `merged` or items with `superseded_by`), sorted by ID.
    pub superseded_by: Vec<LinkRefContext>,
    /// Split targets (for `split`), sorted by ID.
    pub split_into: Vec<LinkRefContext>,
    /// Source IDs from which this tombstone was split (sorted).
    pub split_from: Vec<String>,
    /// Documented rationale (required for `retired`).
    pub retired_reason: Option<String>,
}

/// Builds the complete deterministic [`DocumentContext`] for `doc_slug`.
///
/// # Errors
///
/// Returns [`RenderError::DocumentNotFound`] if `doc_slug` is not present in `workspace`.
pub fn build_document_context(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    options: &RenderOptions,
) -> Result<DocumentContext, RenderError> {
    let loaded_doc = workspace
        .document(doc_slug)
        .ok_or_else(|| RenderError::DocumentNotFound {
            slug: doc_slug.to_owned(),
        })?;

    let all_items = workspace.loaded_items_by_id();
    let doc_items = loaded_doc.items_by_id();

    let tombstones = collect_tombstones(loaded_doc, &all_items, &BTreeSet::new());
    let local_anchors = collect_local_anchors(loaded_doc, &doc_items, *options, &tombstones);

    // Re-resolve tombstone cross-references now that local anchors are complete.
    let tombstones = collect_tombstones(loaded_doc, &all_items, &local_anchors);
    let mut used_anchors = BTreeSet::new();

    let mut sections = Vec::with_capacity(loaded_doc.numbered_outline.nodes.len());
    for node in &loaded_doc.numbered_outline.nodes {
        sections.push(build_section_context(
            node,
            &doc_items,
            &all_items,
            &local_anchors,
            &mut used_anchors,
            *options,
        ));
    }

    let has_tombstones = !tombstones.is_empty();
    Ok(DocumentContext {
        project_name: workspace.config.project.name.clone(),
        doc: loaded_doc.slug.clone(),
        title: loaded_doc.numbered_outline.title.clone(),
        prefix: loaded_doc.config.prefix.clone(),
        include_drafts: options.include_drafts,
        is_preview: false,
        preview_node_id: None,
        sections,
        tombstones,
        has_tombstones,
    })
}

/// Builds a deterministic [`DocumentContext`] scoped to a single outline node (`node_id`).
///
/// Tombstones are omitted from both the section body and the appendix in preview mode.
///
/// # Errors
///
/// Returns [`RenderError::DocumentNotFound`] if `doc_slug` is missing, or
/// [`RenderError::NodeNotFound`] if `node_id` does not exist in the document outline.
pub fn build_section_context_doc(
    workspace: &LoadedWorkspace,
    doc_slug: &str,
    node_id: &str,
    options: &RenderOptions,
) -> Result<DocumentContext, RenderError> {
    let loaded_doc = workspace
        .document(doc_slug)
        .ok_or_else(|| RenderError::DocumentNotFound {
            slug: doc_slug.to_owned(),
        })?;

    let target_node = loaded_doc
        .numbered_outline
        .flattened_nodes()
        .into_iter()
        .find(|n| n.id == node_id)
        .ok_or_else(|| RenderError::NodeNotFound {
            doc: doc_slug.to_owned(),
            node_id: node_id.to_owned(),
        })?;

    let all_items = workspace.loaded_items_by_id();
    let doc_items = loaded_doc.items_by_id();

    let mut local_anchors = BTreeSet::new();
    collect_node_anchors(target_node, &doc_items, *options, &mut local_anchors);
    let mut used_anchors = BTreeSet::new();

    let section = build_section_context(
        target_node,
        &doc_items,
        &all_items,
        &local_anchors,
        &mut used_anchors,
        *options,
    );

    Ok(DocumentContext {
        project_name: workspace.config.project.name.clone(),
        doc: loaded_doc.slug.clone(),
        title: loaded_doc.numbered_outline.title.clone(),
        prefix: loaded_doc.config.prefix.clone(),
        include_drafts: options.include_drafts,
        is_preview: true,
        preview_node_id: Some(node_id.to_owned()),
        sections: vec![section],
        tombstones: Vec::new(),
        has_tombstones: false,
    })
}

fn is_item_visible(item: &Item, options: RenderOptions) -> bool {
    if is_tombstone(item.status) {
        return false;
    }
    if item.status == ItemStatus::Draft && !options.include_drafts {
        return false;
    }
    true
}

fn collect_local_anchors(
    loaded_doc: &LoadedDocument,
    doc_items: &BTreeMap<String, &LoadedItem>,
    options: RenderOptions,
    tombstones: &[TombstoneContext],
) -> BTreeSet<String> {
    let mut anchors = BTreeSet::new();
    for node in &loaded_doc.numbered_outline.nodes {
        collect_node_anchors(node, doc_items, options, &mut anchors);
    }
    for tombstone in tombstones {
        anchors.insert(tombstone.id.clone());
    }
    anchors
}

fn collect_node_anchors(
    node: &NumberedNode,
    doc_items: &BTreeMap<String, &LoadedItem>,
    options: RenderOptions,
    out: &mut BTreeSet<String>,
) {
    for placement in &node.items {
        if let Some(loaded) = doc_items.get(&placement.item_id)
            && is_item_visible(&loaded.item, options)
        {
            out.insert(loaded.item.id.clone());
        }
    }
    for child in &node.children {
        collect_node_anchors(child, doc_items, options, out);
    }
}

fn allocate_anchor_id(item_id: &str, sort_order: usize, used: &mut BTreeSet<String>) -> String {
    if used.insert(item_id.to_owned()) {
        item_id.to_owned()
    } else {
        let fallback = format!("{item_id}-{sort_order}");
        used.insert(fallback.clone());
        fallback
    }
}

fn build_section_context(
    node: &NumberedNode,
    doc_items: &BTreeMap<String, &LoadedItem>,
    all_items: &BTreeMap<String, &LoadedItem>,
    local_anchors: &BTreeSet<String>,
    used_anchors: &mut BTreeSet<String>,
    options: RenderOptions,
) -> SectionContext {
    let heading_text = match &node.display_num {
        Some(num) => format!("{num} {}", node.title),
        None => node.title.clone(),
    };

    let style = node
        .render
        .as_ref()
        .map_or(RenderStyle::BulletList, |h| h.style);

    let mut items = Vec::new();
    for placement in &node.items {
        let Some(loaded) = all_items
            .get(&placement.item_id)
            .or_else(|| doc_items.get(&placement.item_id))
        else {
            continue;
        };
        if !is_item_visible(&loaded.item, options) {
            continue;
        }
        let anchor_id = allocate_anchor_id(&loaded.item.id, placement.sort_order, used_anchors);
        items.push(build_item_context(
            loaded,
            anchor_id,
            placement.display_num.clone(),
            placement.sort_order,
            all_items,
            local_anchors,
        ));
    }

    let (columns, rows) = if style == RenderStyle::Table {
        let raw_cols: Vec<String> = node
            .render
            .as_ref()
            .filter(|h| !h.columns.is_empty())
            .map_or_else(
                || {
                    DEFAULT_TABLE_COLUMNS
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect()
                },
                |h| h.columns.clone(),
            );
        let columns = build_table_columns(&raw_cols);
        let has_status_column = columns.iter().any(|c| c.path == "status");
        let rows = items
            .iter()
            .filter_map(|item_ctx| {
                let loaded = all_items.get(&item_ctx.id)?;
                Some(build_table_row(
                    item_ctx,
                    loaded,
                    &columns,
                    has_status_column,
                ))
            })
            .collect();
        (columns, rows)
    } else {
        (Vec::new(), Vec::new())
    };

    let deprecated_items = items
        .iter()
        .filter(|i| i.status == ItemStatus::Deprecated.as_str())
        .cloned()
        .collect();

    let mut children = Vec::with_capacity(node.children.len());
    for child in &node.children {
        children.push(build_section_context(
            child,
            doc_items,
            all_items,
            local_anchors,
            used_anchors,
            options,
        ));
    }

    SectionContext {
        id: node.id.clone(),
        kind: node.kind.as_str().to_owned(),
        title: node.title.clone(),
        display_num: node.display_num.clone(),
        heading_text,
        depth: node.depth,
        heading_level: (node.depth + 2).min(6),
        sort_order: node.sort_order,
        style: style.as_str().to_owned(),
        columns,
        rows,
        items,
        deprecated_items,
        children,
    }
}

fn build_item_context(
    loaded: &LoadedItem,
    anchor_id: String,
    display_num: Option<String>,
    sort_order: usize,
    all_items: &BTreeMap<String, &LoadedItem>,
    local_anchors: &BTreeSet<String>,
) -> ItemContext {
    let item = &loaded.item;

    let mut tags: Vec<String> = item.tags.clone();
    tags.sort();
    tags.dedup();

    let mut links: Vec<LinkContext> = item
        .links
        .iter()
        .map(|link| {
            let target = all_items.get(&link.target).copied();
            LinkContext {
                relation: link.relation.clone(),
                target: link.target.clone(),
                target_title: target.map(|t| t.item.title.clone()),
                has_anchor: local_anchors.contains(&link.target),
                target_is_tombstone: target.is_some_and(|t| is_tombstone(t.item.status)),
                note: link.note.clone(),
            }
        })
        .collect();
    links.sort_by(|a, b| (&a.relation, &a.target).cmp(&(&b.relation, &b.target)));

    let lifecycle = build_lifecycle_context(item, &loaded.doc, all_items, local_anchors);
    let labels = item
        .meta
        .as_ref()
        .map_or_else(BTreeMap::new, |m| m.labels.clone());

    let is_ratified = item
        .review
        .as_ref()
        .and_then(|r| r.reviewed_hash.as_deref())
        .is_some_and(|reviewed| reviewed == loaded.normative_hash);

    let status_badge = status_badge_label(item.status).map(str::to_owned);

    ItemContext {
        id: item.id.clone(),
        anchor_id,
        doc: item.doc.clone(),
        kind: item.kind.as_str().to_owned(),
        status: item.status.as_str().to_owned(),
        title: item.title.clone(),
        statement: item.statement.clone(),
        normative_notes: item.normative_notes.clone(),
        rationale: item.rationale.clone(),
        notes: item.notes.clone(),
        tags,
        display_num,
        sort_order,
        normative_hash: loaded.normative_hash.clone(),
        status_badge,
        is_ratified,
        links,
        lifecycle,
        labels,
        ext: item.ext.clone(),
    }
}

fn build_lifecycle_context(
    item: &Item,
    current_doc: &str,
    all_items: &BTreeMap<String, &LoadedItem>,
    local_anchors: &BTreeSet<String>,
) -> LifecycleContext {
    let Some(lc) = &item.lifecycle else {
        return LifecycleContext::default();
    };

    let mut supersedes = lc.supersedes.clone();
    supersedes.sort();
    supersedes.dedup();

    let mut split_from = lc.split_from.clone();
    split_from.sort();
    split_from.dedup();

    let superseded_by = build_link_refs(&lc.superseded_by, current_doc, all_items, local_anchors);
    let split_into = build_link_refs(&lc.split_into, current_doc, all_items, local_anchors);

    LifecycleContext {
        supersedes,
        superseded_by,
        split_from,
        split_into,
        retired_reason: lc.retired_reason.clone(),
    }
}

fn build_link_refs(
    ids: &[String],
    current_doc: &str,
    all_items: &BTreeMap<String, &LoadedItem>,
    local_anchors: &BTreeSet<String>,
) -> Vec<LinkRefContext> {
    let mut sorted = ids.to_vec();
    sorted.sort();
    sorted.dedup();

    sorted
        .into_iter()
        .map(|id| {
            let target = all_items.get(&id).copied();
            LinkRefContext {
                title: target.map(|t| t.item.title.clone()),
                in_doc: target.is_some_and(|t| t.doc == current_doc),
                is_tombstone: target.is_some_and(|t| is_tombstone(t.item.status)),
                has_anchor: local_anchors.contains(&id),
                id,
            }
        })
        .collect()
}

fn collect_tombstones(
    loaded_doc: &LoadedDocument,
    all_items: &BTreeMap<String, &LoadedItem>,
    local_anchors: &BTreeSet<String>,
) -> Vec<TombstoneContext> {
    let mut by_id: BTreeMap<String, &LoadedItem> = BTreeMap::new();
    for loaded in &loaded_doc.items {
        if is_tombstone(loaded.item.status) {
            by_id.entry(loaded.item.id.clone()).or_insert(loaded);
        }
    }

    by_id
        .into_values()
        .map(|loaded| {
            let item = &loaded.item;
            let lc = item.lifecycle.as_ref();
            let superseded_by = lc.map_or_else(Vec::new, |l| {
                build_link_refs(&l.superseded_by, &loaded_doc.slug, all_items, local_anchors)
            });
            let split_into = lc.map_or_else(Vec::new, |l| {
                build_link_refs(&l.split_into, &loaded_doc.slug, all_items, local_anchors)
            });
            let mut split_from = lc.map_or_else(Vec::new, |l| l.split_from.clone());
            split_from.sort();
            split_from.dedup();
            let status_label = match item.status {
                ItemStatus::Split => "Split",
                ItemStatus::Merged => "Merged",
                ItemStatus::Retired => "Retired",
                _ => item.status.as_str(),
            };

            TombstoneContext {
                id: item.id.clone(),
                anchor_id: item.id.clone(),
                kind: item.kind.as_str().to_owned(),
                status: item.status.as_str().to_owned(),
                status_label: status_label.to_owned(),
                title: item.title.clone(),
                statement: item.statement.clone(),
                superseded_by,
                split_into,
                split_from,
                retired_reason: lc.and_then(|l| l.retired_reason.clone()),
            }
        })
        .collect()
}

fn build_table_columns(paths: &[String]) -> Vec<TableColumnContext> {
    let leaf_labels: Vec<String> = paths.iter().map(|p| default_column_label(p)).collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for label in &leaf_labels {
        *counts.entry(label.as_str()).or_insert(0) += 1;
    }

    paths
        .iter()
        .zip(&leaf_labels)
        .map(|(path, leaf)| {
            let label = if counts.get(leaf.as_str()).copied().unwrap_or(0) > 1 {
                path.clone()
            } else {
                leaf.clone()
            };
            TableColumnContext {
                path: path.clone(),
                label,
            }
        })
        .collect()
}

fn default_column_label(path: &str) -> String {
    match path {
        "id" => "ID".to_owned(),
        "display_num" => "Number".to_owned(),
        "doc" => "Document".to_owned(),
        "normative_hash" | "review.normative_hash" => "Normative Hash".to_owned(),
        "review.reviewed_hash" => "Reviewed Hash".to_owned(),
        other => {
            let segment = other.rsplit('.').next().unwrap_or(other);
            humanize_segment(segment)
        }
    }
}

fn humanize_segment(segment: &str) -> String {
    let mut words = Vec::new();
    for part in segment.split('_').filter(|p| !p.is_empty()) {
        if part.eq_ignore_ascii_case("id") {
            words.push("ID".to_owned());
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            let mut word = String::new();
            word.extend(first.to_uppercase());
            word.push_str(chars.as_str());
            words.push(word);
        }
    }
    if words.is_empty() {
        segment.to_owned()
    } else {
        words.join(" ")
    }
}

fn status_badge_label(status: ItemStatus) -> Option<&'static str> {
    match status {
        ItemStatus::Draft => Some("Draft"),
        ItemStatus::Proposed => Some("Proposed"),
        ItemStatus::Deprecated => Some("Deprecated"),
        ItemStatus::Split => Some("Split"),
        ItemStatus::Merged => Some("Merged"),
        ItemStatus::Retired => Some("Retired"),
        ItemStatus::Active => None,
    }
}

fn build_table_row(
    item_ctx: &ItemContext,
    loaded: &LoadedItem,
    columns: &[TableColumnContext],
    has_status_column: bool,
) -> TableRowContext {
    let cells = columns
        .iter()
        .map(|col| TableCellContext {
            column: col.path.clone(),
            value: resolve_dotted_path(
                &loaded.item,
                item_ctx.display_num.as_deref(),
                &loaded.normative_hash,
                &col.path,
            )
            .unwrap_or_default(),
        })
        .collect();

    let inline_badge = if has_status_column {
        String::new()
    } else {
        item_ctx
            .status_badge
            .as_deref()
            .map_or_else(String::new, |label| format!("[{label}] "))
    };

    TableRowContext {
        item_id: item_ctx.id.clone(),
        anchor_id: item_ctx.anchor_id.clone(),
        display_num: item_ctx.display_num.clone(),
        status: item_ctx.status.clone(),
        status_badge: item_ctx.status_badge.clone(),
        inline_badge,
        has_status_column,
        cells,
    }
}

/// Resolves a core field or dotted extension path (e.g., `ext.verification.protocol`)
/// against an [`Item`], returning a deterministic string representation.
#[must_use]
pub fn resolve_dotted_path(
    item: &Item,
    display_num: Option<&str>,
    normative_hash: &str,
    path: &str,
) -> Option<String> {
    match path {
        "id" => Some(item.id.clone()),
        "doc" => Some(item.doc.clone()),
        "kind" => Some(item.kind.as_str().to_owned()),
        "status" => Some(item.status.as_str().to_owned()),
        "title" => Some(item.title.clone()),
        "statement" => Some(item.statement.clone()),
        "normative_notes" => item.normative_notes.clone(),
        "rationale" => item.rationale.clone(),
        "notes" => item.notes.clone(),
        "display_num" => display_num.map(str::to_owned),
        "normative_hash" => Some(normative_hash.to_owned()),
        "tags" => join_sorted_non_empty(&item.tags),
        "authorship.origin_author" => Some(item.authorship.origin_author.clone()),
        "authorship.source_system" => item.authorship.source_system.clone(),
        "authorship.contributors" => join_non_empty(&item.authorship.contributors),
        "review.normative_hash" => item
            .review
            .as_ref()
            .and_then(|r| r.normative_hash.clone())
            .or_else(|| Some(normative_hash.to_owned())),
        "review.reviewed_hash" => item.review.as_ref().and_then(|r| r.reviewed_hash.clone()),
        "review.ratified_by" => item.review.as_ref().and_then(|r| r.ratified_by.clone()),
        "review.ratified_at" => item.review.as_ref().and_then(|r| r.ratified_at.clone()),
        "lifecycle.retired_reason" => item
            .lifecycle
            .as_ref()
            .and_then(|l| l.retired_reason.clone()),
        "lifecycle.superseded_by" => item
            .lifecycle
            .as_ref()
            .and_then(|l| join_sorted_non_empty(&l.superseded_by)),
        "lifecycle.supersedes" => item
            .lifecycle
            .as_ref()
            .and_then(|l| join_sorted_non_empty(&l.supersedes)),
        "lifecycle.split_from" => item
            .lifecycle
            .as_ref()
            .and_then(|l| join_sorted_non_empty(&l.split_from)),
        "lifecycle.split_into" => item
            .lifecycle
            .as_ref()
            .and_then(|l| join_sorted_non_empty(&l.split_into)),
        other => {
            if let Some(label_key) = other.strip_prefix("meta.labels.") {
                return item.meta.as_ref()?.labels.get(label_key).cloned();
            }
            if let Some(ext_path) = other.strip_prefix("ext.") {
                return resolve_ext_path(&item.ext, ext_path);
            }
            None
        }
    }
}

fn resolve_ext_path(ext: &BTreeMap<String, serde_json::Value>, ext_path: &str) -> Option<String> {
    let mut parts = ext_path.split('.');
    let domain = parts.next()?;
    let mut current = ext.get(domain)?;
    for segment in parts {
        match current {
            serde_json::Value::Object(map) => {
                current = map.get(segment)?;
            }
            serde_json::Value::Array(arr) => {
                let idx: usize = segment.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    format_json_value(current)
}

fn format_json_value(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(arr) => {
            let formatted: Vec<String> = arr.iter().filter_map(format_json_value).collect();
            if formatted.is_empty() {
                None
            } else {
                Some(formatted.join(", "))
            }
        }
        serde_json::Value::Object(_) => serde_json::to_string(value).ok(),
    }
}

fn join_non_empty(values: &[String]) -> Option<String> {
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

fn join_sorted_non_empty(values: &[String]) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort();
    sorted.dedup();
    Some(sorted.join(", "))
}
