//! Pure hierarchy numbering computed from `outline.toml`.
//!
//! Computes deterministic display numbers (e.g., `§1`, `§1.1`, `§3.1`), tree
//! depth, global pre-order `sort_order`, and reverse placements
//! (`item_id -> Vec<OutlinePlacement>`) without storing numbering inside item
//! files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::lifecycle::is_tombstone;
use crate::model::{Item, Outline, OutlineNode, OutlineNodeKind, RenderHint};

/// Fully numbered representation of a document [`Outline`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberedOutline {
    /// Document slug owning this outline.
    pub doc: String,
    /// Human-readable document title.
    pub title: String,
    /// Ordered top-level numbered nodes.
    pub nodes: Vec<NumberedNode>,
    /// Map from permanent item ID to all placements in document reading order.
    pub placements: BTreeMap<String, Vec<OutlinePlacement>>,
}

impl NumberedOutline {
    /// Returns all outline placements for `item_id` in document reading order.
    #[must_use]
    pub fn placements_for(&self, item_id: &str) -> &[OutlinePlacement] {
        self.placements.get(item_id).map_or(&[], Vec::as_slice)
    }

    /// Iterates over every node in pre-order traversal.
    #[must_use]
    pub fn flattened_nodes(&self) -> Vec<&NumberedNode> {
        let mut out = Vec::new();
        for node in &self.nodes {
            collect_nodes(node, &mut out);
        }
        out
    }
}

fn collect_nodes<'a>(node: &'a NumberedNode, out: &mut Vec<&'a NumberedNode>) {
    out.push(node);
    for child in &node.children {
        collect_nodes(child, out);
    }
}

/// Structural node annotated with computed display numbering and order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberedNode {
    /// Stable outline node identifier.
    pub id: String,
    /// Structural classification (`section` or `subsection`).
    pub kind: OutlineNodeKind,
    /// Section heading text.
    pub title: String,
    /// Effective numbering flag (`false` if this node or an ancestor disabled numbering).
    pub numbered: bool,
    /// Computed section display number (e.g., `Some("§1")`, `Some("§2.1")`, or `None`).
    pub display_num: Option<String>,
    /// Zero-based nesting depth (`0` for top-level sections).
    pub depth: usize,
    /// Global zero-based pre-order sequence number across all nodes and item placements.
    pub sort_order: usize,
    /// Optional rendering instructions inherited from `outline.toml`.
    pub render: Option<RenderHint>,
    /// Ordered item placements directly under this node.
    pub items: Vec<OutlinePlacement>,
    /// Ordered nested child nodes.
    pub children: Vec<NumberedNode>,
}

/// Single placement of an atomic item inside a [`NumberedOutline`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlinePlacement {
    /// Permanent item ID referenced by the outline node.
    pub item_id: String,
    /// Outline node ID containing this placement.
    pub node_id: String,
    /// Computed item display number (e.g., `Some("§3.1")`), or `None` for unnumbered
    /// sections, tombstones, or unresolved references.
    pub display_num: Option<String>,
    /// Zero-based nesting depth of the item placement (`node.depth + 1`).
    pub depth: usize,
    /// Global zero-based pre-order sequence number across all nodes and item placements.
    pub sort_order: usize,
    /// Zero-based position inside the owning node's `items` list.
    pub index_in_node: usize,
}

/// Computes deterministic hierarchical display numbering for `outline`.
///
/// Numbering rules:
/// - Top-level nodes with `number.unwrap_or(true)` receive `§1`, `§2`, `§3`, …
/// - Unnumbered nodes (`number = Some(false)`) do not advance the parent counter
///   and suppress numbering for their items and descendants.
/// - Within a numbered node, known non-tombstone items and numbered child nodes
///   share a single sequential child counter (`§3.1`, `§3.2`, …) in pre-order
///   (items first, then child nodes), guaranteeing collision-free display numbers.
/// - Tombstone items (`split`, `merged`, `retired`) and missing item references
///   still record an [`OutlinePlacement`] with `display_num = None` without
///   advancing the visible numbering counter.
#[must_use]
pub fn compute_numbered_outline(
    outline: &Outline,
    items: &BTreeMap<String, Item>,
) -> NumberedOutline {
    let mut sort_order = 0usize;
    let mut top_counter = 0usize;
    let mut placements: BTreeMap<String, Vec<OutlinePlacement>> = BTreeMap::new();
    let mut nodes = Vec::with_capacity(outline.nodes.len());

    for node in &outline.nodes {
        let numbered = node.number.unwrap_or(true);
        let prefix_segments = if numbered {
            top_counter += 1;
            vec![top_counter]
        } else {
            Vec::new()
        };

        let numbered_node = number_node(
            node,
            items,
            numbered,
            &prefix_segments,
            0,
            &mut sort_order,
            &mut placements,
        );
        nodes.push(numbered_node);
    }

    NumberedOutline {
        doc: outline.doc.clone(),
        title: outline.title.clone(),
        nodes,
        placements,
    }
}

fn number_node(
    node: &OutlineNode,
    items: &BTreeMap<String, Item>,
    numbered: bool,
    segments: &[usize],
    depth: usize,
    sort_order: &mut usize,
    placements: &mut BTreeMap<String, Vec<OutlinePlacement>>,
) -> NumberedNode {
    let node_sort_order = *sort_order;
    *sort_order += 1;

    let display_num = if numbered {
        Some(format_display_num(segments))
    } else {
        None
    };

    let mut child_counter = 0usize;
    let mut node_items = Vec::with_capacity(node.items.len());

    for (index_in_node, item_id) in node.items.iter().enumerate() {
        let item_sort_order = *sort_order;
        *sort_order += 1;

        let item_is_numberable = items
            .get(item_id)
            .is_some_and(|item| !is_tombstone(item.status));

        let item_display_num = if numbered && item_is_numberable {
            child_counter += 1;
            let mut item_segments = Vec::with_capacity(segments.len() + 1);
            item_segments.extend_from_slice(segments);
            item_segments.push(child_counter);
            Some(format_display_num(&item_segments))
        } else {
            None
        };

        let placement = OutlinePlacement {
            item_id: item_id.clone(),
            node_id: node.id.clone(),
            display_num: item_display_num,
            depth: depth + 1,
            sort_order: item_sort_order,
            index_in_node,
        };

        placements
            .entry(item_id.clone())
            .or_default()
            .push(placement.clone());
        node_items.push(placement);
    }

    let mut children = Vec::with_capacity(node.children.len());
    for child in &node.children {
        let child_numbered = numbered && child.number.unwrap_or(true);
        let child_segments = if child_numbered {
            child_counter += 1;
            let mut next = Vec::with_capacity(segments.len() + 1);
            next.extend_from_slice(segments);
            next.push(child_counter);
            next
        } else {
            Vec::new()
        };

        let numbered_child = number_node(
            child,
            items,
            child_numbered,
            &child_segments,
            depth + 1,
            sort_order,
            placements,
        );
        children.push(numbered_child);
    }

    NumberedNode {
        id: node.id.clone(),
        kind: node.kind,
        title: node.title.clone(),
        numbered,
        display_num,
        depth,
        sort_order: node_sort_order,
        render: node.render.clone(),
        items: node_items,
        children,
    }
}

fn format_display_num(segments: &[usize]) -> String {
    let mut out = String::from("§");
    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            out.push('.');
        }
        out.push_str(&seg.to_string());
    }
    out
}
