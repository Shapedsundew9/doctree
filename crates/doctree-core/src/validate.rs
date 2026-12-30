//! Full workspace integrity validation engine (Spec §9 checks 1–6+).
//!
//! Validates extension schemas, global ID uniqueness, path/ID consistency,
//! outline tree integrity, referential link integrity, acyclic relations,
//! tombstone metadata, normative hash drift, suspect links, unratified items,
//! and verification coverage policy. All diagnostics and reports are
//! deterministically sorted.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::id::{prefix_of, shard_bucket, validate_id};
use crate::lifecycle::is_tombstone;
use crate::model::{ItemStatus, OutlineNode};
use crate::workspace::{
    ITEMS_DIR_NAME, LoadedDocument, LoadedItem, LoadedWorkspace, path_to_posix,
};

/// Diagnostic severity level (ordered `Error` before `Warning`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Integrity failure that causes validation to exit non-zero.
    Error,
    /// Advisory finding (e.g., hash drift in non-strict mode, suspect link, unratified active item).
    Warning,
}

impl Severity {
    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured validation diagnostic with rule code and deterministic location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Severity level (`error` or `warning`).
    pub severity: Severity,
    /// Stable rule code (e.g., `DUPLICATE_ID`, `ORPHAN_ITEM`, `RELATION_CYCLE`).
    pub code: String,
    /// Human-readable diagnostic message.
    pub message: String,
    /// Workspace-relative POSIX file path, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Permanent item ID associated with the diagnostic, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.severity, self.code)?;
        if let Some(file) = &self.file {
            write!(f, " {file}")?;
        }
        if let Some(item_id) = &self.item_id {
            write!(f, " ({item_id})")?;
        }
        write!(f, ": {}", self.message)
    }
}

/// Outgoing link whose recorded `target_hash` differs from the target's current normative hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspectLink {
    /// Source item ID owning the link.
    pub source_id: String,
    /// Relation name.
    pub relation: String,
    /// Target item ID.
    pub target_id: String,
    /// Recorded `target_hash` stored on the link.
    pub recorded_hash: String,
    /// Target item's current computed normative hash.
    pub current_target_hash: String,
    /// Workspace-relative POSIX path of the source item file.
    pub file: String,
}

/// Active item whose `review.reviewed_hash` does not match its current normative hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnratifiedItem {
    /// Permanent item ID.
    pub item_id: String,
    /// Item lifecycle status.
    pub status: ItemStatus,
    /// Current computed normative hash.
    pub normative_hash: String,
    /// Last human-ratified hash, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_hash: Option<String>,
    /// Workspace-relative POSIX path of the item file.
    pub file: String,
}

/// Options controlling workspace validation strictness and optional policy checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateOptions {
    /// Treat `review.normative_hash` mismatches as errors instead of warnings.
    pub strict: bool,
    /// Enforce `validation.require_verification_for` coverage policy.
    pub check_coverage: bool,
}

/// Complete deterministically sorted validation report for a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// All collected diagnostics sorted deterministically.
    pub diagnostics: Vec<Diagnostic>,
    /// Suspect links sorted by `(source_id, relation, target_id)`.
    pub suspect_links: Vec<SuspectLink>,
    /// Unratified active items sorted by `item_id`.
    pub unratified_items: Vec<UnratifiedItem>,
}

impl ValidationReport {
    /// Returns `true` if any diagnostic has [`Severity::Error`].
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    /// Returns `true` if no error diagnostics were recorded.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.has_errors()
    }

    /// Returns the number of error diagnostics.
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    /// Returns the number of warning diagnostics.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    /// Iterates over all error diagnostics.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
    }

    /// Iterates over all warning diagnostics.
    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
    }
}

/// Validates a [`LoadedWorkspace`] against schema, layout, graph, lifecycle,
/// hash, and coverage rules.
#[must_use]
pub fn validate_workspace(
    workspace: &LoadedWorkspace,
    options: &ValidateOptions,
) -> ValidationReport {
    let mut diagnostics = Vec::new();
    let mut suspect_links = Vec::new();
    let mut unratified_items = Vec::new();

    // Index all occurrences of every item ID (preserving duplicates).
    let mut occurrences: BTreeMap<String, Vec<(&LoadedDocument, &LoadedItem)>> = BTreeMap::new();
    for doc in workspace.documents.values() {
        for loaded in &doc.items {
            occurrences
                .entry(loaded.item.id.clone())
                .or_default()
                .push((doc, loaded));
        }
    }

    // Deterministic canonical lookup map (first occurrence wins for cross-reference checks).
    let items_by_id: BTreeMap<String, &LoadedItem> = occurrences
        .iter()
        .map(|(id, list)| (id.clone(), list[0].1))
        .collect();

    // 1. Schema & extension payload checks + doc.toml kind/required_links rules.
    check_schemas_and_doc_rules(workspace, &mut diagnostics);

    // 2. Global ID uniqueness across all documents (active items and tombstones).
    check_global_id_uniqueness(&occurrences, &mut diagnostics);

    // 3. Path/ID consistency (filename stem, doc slug, prefix, shard bucket, outline doc).
    check_path_and_id_consistency(workspace, &mut diagnostics);

    // 4. Tree integrity (duplicate node IDs, missing outline item refs, orphans).
    check_outline_tree_integrity(workspace, &items_by_id, &mut diagnostics);

    // 5. Referential integrity (dangling links, allowed_from/allowed_to, links to tombstones).
    check_referential_integrity(workspace, &items_by_id, &mut diagnostics);

    // 6. Acyclic relation checks (DFS cycle detection).
    if workspace.config.validation.reject_cycles {
        check_acyclic_relations(workspace, &items_by_id, &mut diagnostics);
    }

    // 7. Tombstone metadata integrity.
    check_tombstone_metadata(workspace, &mut diagnostics);

    // 8. Normative hash verification & 9. Suspect links / unratified active items.
    check_hashes_suspect_and_ratification(
        workspace,
        &items_by_id,
        *options,
        &mut diagnostics,
        &mut suspect_links,
        &mut unratified_items,
    );

    // 10. Verification coverage policy.
    if options.check_coverage {
        check_verification_coverage(workspace, &items_by_id, &mut diagnostics);
    }

    diagnostics.sort_by(|a, b| {
        (
            a.severity,
            a.file.as_deref(),
            a.item_id.as_deref(),
            a.code.as_str(),
            a.message.as_str(),
        )
            .cmp(&(
                b.severity,
                b.file.as_deref(),
                b.item_id.as_deref(),
                b.code.as_str(),
                b.message.as_str(),
            ))
    });

    suspect_links.sort_by(|a, b| {
        (
            a.source_id.as_str(),
            a.relation.as_str(),
            a.target_id.as_str(),
            a.file.as_str(),
        )
            .cmp(&(
                b.source_id.as_str(),
                b.relation.as_str(),
                b.target_id.as_str(),
                b.file.as_str(),
            ))
    });

    unratified_items.sort_by(|a, b| {
        (a.item_id.as_str(), a.file.as_str()).cmp(&(b.item_id.as_str(), b.file.as_str()))
    });

    ValidationReport {
        diagnostics,
        suspect_links,
        unratified_items,
    }
}

fn check_schemas_and_doc_rules(workspace: &LoadedWorkspace, diagnostics: &mut Vec<Diagnostic>) {
    for doc in workspace.documents.values() {
        if doc.outline.schema_version.trim().is_empty() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "SCHEMA_INVALID".to_owned(),
                message: "outline schema_version cannot be empty".to_owned(),
                file: Some(path_to_posix(&doc.outline_path)),
                item_id: None,
            });
        }

        for loaded in &doc.items {
            let file = loaded.source_path_posix();
            let item = &loaded.item;

            if item.schema_version.trim().is_empty() {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "SCHEMA_INVALID".to_owned(),
                    message: "item schema_version cannot be empty".to_owned(),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            if let Err(err) = validate_id(&item.id, workspace.config.id.length) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "INVALID_ID".to_owned(),
                    message: err.to_string(),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            if let Some(allowed) = &doc.config.allowed_kinds
                && !allowed.contains(&item.kind)
            {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "DISALLOWED_KIND".to_owned(),
                    message: format!(
                        "kind '{}' is not allowed in document '{}'",
                        item.kind, doc.slug
                    ),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            if !is_tombstone(item.status)
                && let Some(required_rels) = doc.config.required_links.get(&item.kind)
            {
                for req_rel in required_rels {
                    let present = item.links.iter().any(|l| l.relation == *req_rel);
                    if !present {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "REQUIRED_LINK_MISSING".to_owned(),
                            message: format!(
                                "item of kind '{}' in document '{}' requires a '{}' link",
                                item.kind, doc.slug, req_rel
                            ),
                            file: Some(file.clone()),
                            item_id: Some(item.id.clone()),
                        });
                    }
                }
            }

            if let Err(ext_errors) = workspace.extension_schemas.validate_item_extensions(item) {
                for err in ext_errors {
                    let code = if workspace.extension_schemas.is_registered(&err.domain) {
                        "EXT_SCHEMA"
                    } else {
                        "EXT_UNREGISTERED"
                    };
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: code.to_owned(),
                        message: err.to_string(),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }
            }
        }
    }
}

fn check_global_id_uniqueness(
    occurrences: &BTreeMap<String, Vec<(&LoadedDocument, &LoadedItem)>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (id, list) in occurrences {
        if list.len() <= 1 {
            continue;
        }
        let paths: Vec<String> = list
            .iter()
            .map(|(_, item)| item.source_path_posix())
            .collect();
        for (_, loaded) in list {
            let others: Vec<&str> = paths
                .iter()
                .map(String::as_str)
                .filter(|p| *p != loaded.source_path_posix())
                .collect();
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "DUPLICATE_ID".to_owned(),
                message: format!(
                    "duplicate item ID '{id}' also defined in {}",
                    others.join(", ")
                ),
                file: Some(loaded.source_path_posix()),
                item_id: Some(id.clone()),
            });
        }
    }
}

fn check_path_and_id_consistency(workspace: &LoadedWorkspace, diagnostics: &mut Vec<Diagnostic>) {
    let shard_depth = workspace.config.storage.shard_depth;

    for doc in workspace.documents.values() {
        if doc.outline.doc != doc.slug {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "OUTLINE_DOC_MISMATCH".to_owned(),
                message: format!(
                    "outline doc '{}' does not match configured document slug '{}'",
                    doc.outline.doc, doc.slug
                ),
                file: Some(path_to_posix(&doc.outline_path)),
                item_id: None,
            });
        }

        let items_root = doc.path.join(ITEMS_DIR_NAME);

        for loaded in &doc.items {
            let file = loaded.source_path_posix();
            let item = &loaded.item;

            // Filename stem must match item ID.
            let stem = loaded
                .source_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if stem != item.id {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "ID_FILENAME_MISMATCH".to_owned(),
                    message: format!(
                        "item ID '{}' does not match filename stem '{stem}'",
                        item.id
                    ),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            // Item doc field must match owning document slug.
            if item.doc != doc.slug {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "DOC_SLUG_MISMATCH".to_owned(),
                    message: format!(
                        "item doc '{}' does not match owning document slug '{}'",
                        item.doc, doc.slug
                    ),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            // Item ID prefix must match effective document prefix.
            match prefix_of(&item.id) {
                Some(prefix) if prefix == doc.config.prefix => {}
                Some(prefix) => {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "PREFIX_MISMATCH".to_owned(),
                        message: format!(
                            "item ID prefix '{prefix}' does not match document '{}' prefix '{}'",
                            doc.slug, doc.config.prefix
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }
                None => {
                    // Already reported as INVALID_ID if malformed.
                }
            }

            // Shard bucket directory must match configured shard_depth.
            if let Ok(expected_bucket) = shard_bucket(&item.id, shard_depth) {
                let actual_bucket = actual_shard_bucket(&items_root, &loaded.source_path);
                if actual_bucket != expected_bucket {
                    let expected_desc = expected_bucket.as_deref().unwrap_or("<flat under items/>");
                    let actual_desc = actual_bucket.as_deref().unwrap_or("<flat under items/>");
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "SHARD_MISMATCH".to_owned(),
                        message: format!(
                            "shard bucket '{actual_desc}' does not match expected '{expected_desc}' for shard_depth = {shard_depth}"
                        ),
                        file: Some(file),
                        item_id: Some(item.id.clone()),
                    });
                }
            }
        }
    }
}

fn actual_shard_bucket(items_root: &Path, item_path: &Path) -> Option<String> {
    let parent = item_path.parent()?;
    let rel = parent.strip_prefix(items_root).ok()?;
    let s = path_to_posix(rel);
    if s.is_empty() || s == "." {
        None
    } else {
        Some(s)
    }
}

fn check_outline_tree_integrity(
    workspace: &LoadedWorkspace,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut placed_ids = BTreeSet::new();

    for doc in workspace.documents.values() {
        let outline_file = path_to_posix(&doc.outline_path);
        let mut seen_node_ids = BTreeSet::new();

        for node in &doc.outline.nodes {
            validate_outline_node(
                node,
                &outline_file,
                items_by_id,
                &mut seen_node_ids,
                &mut placed_ids,
                diagnostics,
            );
        }
    }

    if workspace.config.validation.reject_orphans {
        for doc in workspace.documents.values() {
            for loaded in &doc.items {
                if !is_tombstone(loaded.item.status) && !placed_ids.contains(&loaded.item.id) {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "ORPHAN_ITEM".to_owned(),
                        message: format!(
                            "non-tombstone item '{}' (status '{}') is omitted from outline.toml",
                            loaded.item.id, loaded.item.status
                        ),
                        file: Some(loaded.source_path_posix()),
                        item_id: Some(loaded.item.id.clone()),
                    });
                }
            }
        }
    }
}

fn validate_outline_node(
    node: &OutlineNode,
    outline_file: &str,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    seen_node_ids: &mut BTreeSet<String>,
    placed_ids: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !seen_node_ids.insert(node.id.clone()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "DUPLICATE_OUTLINE_NODE".to_owned(),
            message: format!("duplicate outline node ID '{}'", node.id),
            file: Some(outline_file.to_owned()),
            item_id: None,
        });
    }

    for item_id in &node.items {
        placed_ids.insert(item_id.clone());
        if !items_by_id.contains_key(item_id) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "OUTLINE_MISSING_ITEM".to_owned(),
                message: format!(
                    "outline node '{}' references missing item '{item_id}'",
                    node.id
                ),
                file: Some(outline_file.to_owned()),
                item_id: Some(item_id.clone()),
            });
        }
    }

    for child in &node.children {
        validate_outline_node(
            child,
            outline_file,
            items_by_id,
            seen_node_ids,
            placed_ids,
            diagnostics,
        );
    }
}

fn check_referential_integrity(
    workspace: &LoadedWorkspace,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let forbid_tombstone_links = workspace.config.validation.forbid_links_to_tombstones;

    for doc in workspace.documents.values() {
        for loaded in &doc.items {
            let file = loaded.source_path_posix();
            let item = &loaded.item;

            for link in &item.links {
                let rule = workspace.config.links.relations.get(&link.relation);

                if let Some(rule) = rule
                    && !rule.allowed_from.is_empty()
                    && !rule.allowed_from.contains(&item.kind)
                {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "LINK_INVALID_FROM_KIND".to_owned(),
                        message: format!(
                            "relation '{}' is not allowed from item kind '{}'",
                            link.relation, item.kind
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }

                let Some(target) = items_by_id.get(&link.target) else {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "DANGLING_LINK".to_owned(),
                        message: format!(
                            "link '{}' targets non-existent item '{}'",
                            link.relation, link.target
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                    continue;
                };

                if let Some(rule) = rule
                    && !rule.allowed_to.is_empty()
                    && !rule.allowed_to.contains(&target.item.kind)
                {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "LINK_INVALID_TO_KIND".to_owned(),
                        message: format!(
                            "relation '{}' is not allowed to target item '{}' of kind '{}'",
                            link.relation, target.item.id, target.item.kind
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }

                if forbid_tombstone_links && is_tombstone(target.item.status) {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "LINK_TO_TOMBSTONE".to_owned(),
                        message: format!(
                            "link '{}' targets tombstone item '{}' (status '{}')",
                            link.relation, target.item.id, target.item.status
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Unvisited,
    Visiting,
    Visited,
}

fn check_acyclic_relations(
    workspace: &LoadedWorkspace,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (rel_name, rule) in &workspace.config.links.relations {
        if !rule.acyclic {
            continue;
        }

        let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for doc in workspace.documents.values() {
            for loaded in &doc.items {
                for link in &loaded.item.links {
                    if link.relation == *rel_name && items_by_id.contains_key(&link.target) {
                        graph
                            .entry(loaded.item.id.clone())
                            .or_default()
                            .insert(link.target.clone());
                    }
                }
            }
        }

        let mut states: BTreeMap<String, VisitState> = BTreeMap::new();
        let mut stack: Vec<String> = Vec::new();
        let mut cycles: BTreeSet<Vec<String>> = BTreeSet::new();

        let nodes: Vec<String> = graph.keys().cloned().collect();
        for node in nodes {
            if states.get(&node).copied().unwrap_or(VisitState::Unvisited) == VisitState::Unvisited
            {
                dfs_cycles(&node, &graph, &mut states, &mut stack, &mut cycles);
            }
        }

        for cycle in cycles {
            let start = &cycle[0];
            let file = items_by_id
                .get(start)
                .map(|loaded| loaded.source_path_posix());
            let mut rendered = cycle.clone();
            rendered.push(start.clone());
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "RELATION_CYCLE".to_owned(),
                message: format!(
                    "cycle detected in acyclic relation '{rel_name}': {}",
                    rendered.join(" -> ")
                ),
                file,
                item_id: Some(start.clone()),
            });
        }
    }
}

fn dfs_cycles(
    node: &str,
    graph: &BTreeMap<String, BTreeSet<String>>,
    states: &mut BTreeMap<String, VisitState>,
    stack: &mut Vec<String>,
    cycles: &mut BTreeSet<Vec<String>>,
) {
    states.insert(node.to_owned(), VisitState::Visiting);
    stack.push(node.to_owned());

    if let Some(neighbors) = graph.get(node) {
        for next in neighbors {
            match states.get(next).copied().unwrap_or(VisitState::Unvisited) {
                VisitState::Unvisited => dfs_cycles(next, graph, states, stack, cycles),
                VisitState::Visiting => {
                    if let Some(pos) = stack.iter().position(|id| id == next) {
                        cycles.insert(canonicalize_cycle(&stack[pos..]));
                    }
                }
                VisitState::Visited => {}
            }
        }
    }

    let _ = stack.pop();
    states.insert(node.to_owned(), VisitState::Visited);
}

fn canonicalize_cycle(cycle: &[String]) -> Vec<String> {
    let min_idx = cycle
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.cmp(b))
        .map_or(0, |(idx, _)| idx);
    let mut rotated = Vec::with_capacity(cycle.len());
    rotated.extend_from_slice(&cycle[min_idx..]);
    rotated.extend_from_slice(&cycle[..min_idx]);
    rotated
}

fn check_tombstone_metadata(workspace: &LoadedWorkspace, diagnostics: &mut Vec<Diagnostic>) {
    for doc in workspace.documents.values() {
        for loaded in &doc.items {
            let file = loaded.source_path_posix();
            let item = &loaded.item;
            let lifecycle = item.lifecycle.as_ref();

            match item.status {
                ItemStatus::Split => {
                    if lifecycle.is_none_or(|l| l.split_into.is_empty()) {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "TOMBSTONE_METADATA".to_owned(),
                            message: "tombstone with status 'split' requires non-empty lifecycle.split_into".to_owned(),
                            file: Some(file),
                            item_id: Some(item.id.clone()),
                        });
                    }
                }
                ItemStatus::Merged => {
                    if lifecycle.is_none_or(|l| l.superseded_by.is_empty()) {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "TOMBSTONE_METADATA".to_owned(),
                            message: "tombstone with status 'merged' requires non-empty lifecycle.superseded_by".to_owned(),
                            file: Some(file),
                            item_id: Some(item.id.clone()),
                        });
                    }
                }
                ItemStatus::Retired => {
                    let has_reason = lifecycle
                        .and_then(|l| l.retired_reason.as_deref())
                        .is_some_and(|r| !r.trim().is_empty());
                    if !has_reason {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "TOMBSTONE_METADATA".to_owned(),
                            message: "tombstone with status 'retired' requires non-empty lifecycle.retired_reason".to_owned(),
                            file: Some(file),
                            item_id: Some(item.id.clone()),
                        });
                    }
                }
                ItemStatus::Deprecated => {
                    if lifecycle.is_none_or(|l| l.superseded_by.is_empty()) {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Warning,
                            code: "DEPRECATED_MISSING_SUPERSEDED_BY".to_owned(),
                            message: "deprecated item should specify lifecycle.superseded_by"
                                .to_owned(),
                            file: Some(file),
                            item_id: Some(item.id.clone()),
                        });
                    }
                }
                ItemStatus::Draft | ItemStatus::Proposed | ItemStatus::Active => {}
            }
        }
    }
}

fn check_hashes_suspect_and_ratification(
    workspace: &LoadedWorkspace,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    options: ValidateOptions,
    diagnostics: &mut Vec<Diagnostic>,
    suspect_links: &mut Vec<SuspectLink>,
    unratified_items: &mut Vec<UnratifiedItem>,
) {
    for doc in workspace.documents.values() {
        for loaded in &doc.items {
            let file = loaded.source_path_posix();
            let item = &loaded.item;

            // Normative hash drift.
            if let Some(recorded) = item
                .review
                .as_ref()
                .and_then(|r| r.normative_hash.as_deref())
                && recorded != loaded.normative_hash
            {
                let severity = if options.strict {
                    Severity::Error
                } else {
                    Severity::Warning
                };
                diagnostics.push(Diagnostic {
                    severity,
                    code: "NORMATIVE_HASH_MISMATCH".to_owned(),
                    message: format!(
                        "recorded review.normative_hash '{recorded}' differs from computed '{}'",
                        loaded.normative_hash
                    ),
                    file: Some(file.clone()),
                    item_id: Some(item.id.clone()),
                });
            }

            // Unratified active items.
            if item.status == ItemStatus::Active {
                let reviewed = item
                    .review
                    .as_ref()
                    .and_then(|r| r.reviewed_hash.as_deref());
                if reviewed != Some(loaded.normative_hash.as_str()) {
                    unratified_items.push(UnratifiedItem {
                        item_id: item.id.clone(),
                        status: item.status,
                        normative_hash: loaded.normative_hash.clone(),
                        reviewed_hash: reviewed.map(str::to_owned),
                        file: file.clone(),
                    });
                    diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "UNRATIFIED_ITEM".to_owned(),
                        message: format!(
                            "active item '{}' is unratified (reviewed_hash {:?} != normative_hash '{}')",
                            item.id, reviewed, loaded.normative_hash
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }
            }

            // Suspect links.
            for link in &item.links {
                let propagate = workspace
                    .config
                    .links
                    .relations
                    .get(&link.relation)
                    .is_none_or(|rule| rule.propagate_suspect);
                if !propagate {
                    continue;
                }

                let Some(recorded_target_hash) = link.target_hash.as_deref() else {
                    continue;
                };
                let Some(target) = items_by_id.get(&link.target) else {
                    continue;
                };
                if recorded_target_hash != target.normative_hash {
                    suspect_links.push(SuspectLink {
                        source_id: item.id.clone(),
                        relation: link.relation.clone(),
                        target_id: target.item.id.clone(),
                        recorded_hash: recorded_target_hash.to_owned(),
                        current_target_hash: target.normative_hash.clone(),
                        file: file.clone(),
                    });
                    diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "SUSPECT_LINK".to_owned(),
                        message: format!(
                            "link '{}' -> '{}' is suspect (target_hash '{recorded_target_hash}' != current '{}')",
                            link.relation, target.item.id, target.normative_hash
                        ),
                        file: Some(file.clone()),
                        item_id: Some(item.id.clone()),
                    });
                }
            }
        }
    }
}

fn check_verification_coverage(
    workspace: &LoadedWorkspace,
    items_by_id: &BTreeMap<String, &LoadedItem>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if workspace
        .documents
        .values()
        .all(|doc| doc.config.require_verification_for.is_empty())
    {
        return;
    }

    // Determine outgoing verification relations (`verified_by` and any relation whose inverse is `verifies`).
    let mut outgoing_rels = BTreeSet::from(["verified_by".to_owned()]);
    let mut incoming_rels = BTreeSet::from(["verifies".to_owned()]);
    for (name, rule) in &workspace.config.links.relations {
        if rule.inverse.as_deref() == Some("verifies") {
            outgoing_rels.insert(name.clone());
        }
        if rule.inverse.as_deref() == Some("verified_by") {
            incoming_rels.insert(name.clone());
        }
    }

    let mut verified_ids = BTreeSet::new();
    for doc in workspace.documents.values() {
        for loaded in &doc.items {
            let src = &loaded.item;
            for link in &src.links {
                if outgoing_rels.contains(&link.relation)
                    && items_by_id
                        .get(&link.target)
                        .is_some_and(|t| !is_tombstone(t.item.status))
                {
                    verified_ids.insert(src.id.clone());
                }
                if incoming_rels.contains(&link.relation) && !is_tombstone(src.status) {
                    verified_ids.insert(link.target.clone());
                }
            }
        }
    }

    for doc in workspace.documents.values() {
        let required_kinds = &doc.config.require_verification_for;
        if required_kinds.is_empty() {
            continue;
        }
        for loaded in &doc.items {
            let item = &loaded.item;
            if item.status == ItemStatus::Active
                && required_kinds.contains(&item.kind)
                && !verified_ids.contains(&item.id)
            {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "MISSING_VERIFICATION".to_owned(),
                    message: format!(
                        "active {} '{}' requires at least one 'verified_by' link or incoming 'verifies' link",
                        item.kind, item.id
                    ),
                    file: Some(loaded.source_path_posix()),
                    item_id: Some(item.id.clone()),
                });
            }
        }
    }
}
