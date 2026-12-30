//! Semantic diffing between two Git refs.

use std::collections::BTreeMap;
use std::path::Path;

use doctree_core::{Item, ItemKind, ItemStatus, LoadedItem, LoadedWorkspace};
use serde::{Deserialize, Serialize};

use crate::{GitError, load_workspace_at_ref};

/// Compact item summary used for added and removed entries in [`RefDiffReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRefSummary {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug.
    pub doc: String,
    /// Semantic item kind.
    pub kind: ItemKind,
    /// Lifecycle status at the respective ref.
    pub status: ItemStatus,
    /// Item title.
    pub title: String,
    /// Computed canonical normative hash (`sha256:<64-hex>`).
    pub normative_hash: String,
}

impl ItemRefSummary {
    fn from_loaded(loaded: &LoadedItem) -> Self {
        Self {
            id: loaded.item.id.clone(),
            doc: loaded.doc.clone(),
            kind: loaded.item.kind,
            status: loaded.item.status,
            title: loaded.item.title.clone(),
            normative_hash: loaded.normative_hash.clone(),
        }
    }
}

/// Summary of changes to an item present at both `base_ref` and `head_ref`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemChange {
    /// Permanent item identifier.
    pub id: String,
    /// Owning document slug at `head_ref`.
    pub doc: String,
    /// Item title at `head_ref`.
    pub title: String,
    /// Lifecycle status at `base_ref`.
    pub base_status: ItemStatus,
    /// Lifecycle status at `head_ref`.
    pub head_status: ItemStatus,
    /// Canonical normative hash at `base_ref`.
    pub base_hash: String,
    /// Canonical normative hash at `head_ref`.
    pub head_hash: String,
    /// Deterministically sorted names of item fields that changed.
    pub changed_fields: Vec<String>,
}

/// Traceability edge added or removed between `base_ref` and `head_ref`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LinkChange {
    /// Source item ID owning the link.
    pub src_id: String,
    /// Link relation name.
    pub relation: String,
    /// Target item ID.
    pub dst_id: String,
    /// Recorded `target_hash` on the link, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<String>,
}

/// Deterministic semantic diff report comparing two Git refs.
///
/// `modified_normative` and `modified_cosmetic` partition all items present at
/// both refs whose parsed [`Item`] differs: normative changes alter
/// `normative_hash`, while cosmetic changes leave `normative_hash` unchanged.
/// `status_changed` and `tombstoned` provide orthogonal lifecycle views over
/// those same items. `links_added` and `links_removed` capture edge-level
/// `(src_id, relation, dst_id)` changes across the full workspace graph,
/// including links owned by newly added or removed items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefDiffReport {
    /// Base Git ref requested by caller.
    pub base_ref: String,
    /// Head Git ref requested by caller.
    pub head_ref: String,
    /// Items present at `head_ref` but absent at `base_ref`.
    pub added: Vec<ItemRefSummary>,
    /// Items present at `base_ref` but absent at `head_ref`.
    pub removed: Vec<ItemRefSummary>,
    /// Items present at both refs whose `normative_hash` changed.
    pub modified_normative: Vec<ItemChange>,
    /// Items present at both refs with non-normative field changes only.
    pub modified_cosmetic: Vec<ItemChange>,
    /// Items present at both refs whose lifecycle `status` changed.
    pub status_changed: Vec<ItemChange>,
    /// Items transitioning from a non-tombstone status to `split`, `merged`, or `retired`.
    pub tombstoned: Vec<ItemChange>,
    /// Directed link edges present at `head_ref` but not `base_ref`.
    pub links_added: Vec<LinkChange>,
    /// Directed link edges present at `base_ref` but not `head_ref`.
    pub links_removed: Vec<LinkChange>,
}

/// Compares the workspace state at `base_ref` against `head_ref` without mutating disk.
///
/// Both refs are loaded in parallel via [`load_workspace_at_ref`].
///
/// # Errors
///
/// Returns [`GitError`] if either ref cannot be resolved or loaded.
pub fn diff_refs(
    repo_root: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<RefDiffReport, GitError> {
    let (left_res, right_res) = rayon::join(
        || load_workspace_at_ref(repo_root, base_ref),
        || load_workspace_at_ref(repo_root, head_ref),
    );
    let base_ws = left_res?;
    let head_ws = right_res?;

    Ok(diff_workspaces(&base_ws, base_ref, &head_ws, head_ref))
}

fn diff_workspaces(
    base_ws: &LoadedWorkspace,
    base_ref: &str,
    head_ws: &LoadedWorkspace,
    head_ref: &str,
) -> RefDiffReport {
    let base_items = base_ws.loaded_items_by_id();
    let head_items = head_ws.loaded_items_by_id();

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified_normative = Vec::new();
    let mut modified_cosmetic = Vec::new();
    let mut status_changed = Vec::new();
    let mut tombstoned = Vec::new();

    for (id, base_item) in &base_items {
        let Some(head_item) = head_items.get(id) else {
            removed.push(ItemRefSummary::from_loaded(base_item));
            continue;
        };

        let changed_fields = diff_item_fields(&base_item.item, &head_item.item);
        let hash_changed = base_item.normative_hash != head_item.normative_hash;

        if !changed_fields.is_empty() || hash_changed {
            let change = ItemChange {
                id: id.clone(),
                doc: head_item.doc.clone(),
                title: head_item.item.title.clone(),
                base_status: base_item.item.status,
                head_status: head_item.item.status,
                base_hash: base_item.normative_hash.clone(),
                head_hash: head_item.normative_hash.clone(),
                changed_fields,
            };

            if hash_changed {
                modified_normative.push(change.clone());
            } else {
                modified_cosmetic.push(change.clone());
            }

            if base_item.item.status != head_item.item.status {
                if !base_item.item.status.is_tombstone() && head_item.item.status.is_tombstone() {
                    tombstoned.push(change.clone());
                }
                status_changed.push(change);
            }
        }
    }

    for (id, head_item) in &head_items {
        if !base_items.contains_key(id) {
            added.push(ItemRefSummary::from_loaded(head_item));
        }
    }

    let base_links = collect_link_edges(&base_items);
    let head_links = collect_link_edges(&head_items);

    let mut links_added = Vec::new();
    let mut links_removed = Vec::new();

    for (edge, target_hash) in &head_links {
        if !base_links.contains_key(edge) {
            links_added.push(LinkChange {
                src_id: edge.0.clone(),
                relation: edge.1.clone(),
                dst_id: edge.2.clone(),
                target_hash: target_hash.clone(),
            });
        }
    }

    for (edge, target_hash) in &base_links {
        if !head_links.contains_key(edge) {
            links_removed.push(LinkChange {
                src_id: edge.0.clone(),
                relation: edge.1.clone(),
                dst_id: edge.2.clone(),
                target_hash: target_hash.clone(),
            });
        }
    }

    RefDiffReport {
        base_ref: base_ref.to_owned(),
        head_ref: head_ref.to_owned(),
        added,
        removed,
        modified_normative,
        modified_cosmetic,
        status_changed,
        tombstoned,
        links_added,
        links_removed,
    }
}

type EdgeKey = (String, String, String);

fn collect_link_edges(items: &BTreeMap<String, &LoadedItem>) -> BTreeMap<EdgeKey, Option<String>> {
    let mut edges = BTreeMap::new();
    for (src_id, loaded) in items {
        for link in &loaded.item.links {
            let key = (src_id.clone(), link.relation.clone(), link.target.clone());
            edges.entry(key).or_insert_with(|| link.target_hash.clone());
        }
    }
    edges
}

fn diff_item_fields(base: &Item, head: &Item) -> Vec<String> {
    let mut changed = Vec::new();
    if base.schema_version != head.schema_version {
        changed.push("schema_version".to_owned());
    }
    if base.doc != head.doc {
        changed.push("doc".to_owned());
    }
    if base.kind != head.kind {
        changed.push("kind".to_owned());
    }
    if base.status != head.status {
        changed.push("status".to_owned());
    }
    if base.title != head.title {
        changed.push("title".to_owned());
    }
    if base.statement != head.statement {
        changed.push("statement".to_owned());
    }
    if base.normative_notes != head.normative_notes {
        changed.push("normative_notes".to_owned());
    }
    if base.rationale != head.rationale {
        changed.push("rationale".to_owned());
    }
    if base.notes != head.notes {
        changed.push("notes".to_owned());
    }
    if base.tags != head.tags {
        changed.push("tags".to_owned());
    }
    if base.review != head.review {
        changed.push("review".to_owned());
    }
    if base.authorship != head.authorship {
        changed.push("authorship".to_owned());
    }
    if base.provenance != head.provenance {
        changed.push("provenance".to_owned());
    }
    if base.links != head.links {
        changed.push("links".to_owned());
    }
    if base.lifecycle != head.lifecycle {
        changed.push("lifecycle".to_owned());
    }
    if base.meta != head.meta {
        changed.push("meta".to_owned());
    }
    if base.ext != head.ext {
        changed.push("ext".to_owned());
    }
    changed.sort();
    changed
}
