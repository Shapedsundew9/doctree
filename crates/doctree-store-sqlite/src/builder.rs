//! SQLite read-model builder supporting atomic full rebuilds, incremental sync,
//! and ephemeral in-memory projections for point-in-time Git refs.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use doctree_core::{
    CONFIG_FILE_NAME, DOC_CONFIG_FILE_NAME, LoadedItem, LoadedWorkspace, NumberedNode,
    load_workspace,
};
use doctree_git::{FileProvenance, collect_provenance, head_commit_sha, working_tree_digest};
use doctree_store::StoreError;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::backend::SqliteBackend;

/// Read-model DDL and projection schema version stored in `meta.schema_version`.
pub const SCHEMA_VERSION: &str = "1";

/// Embedded SQLite DDL from `SPEC-REQ-ARCH-001` §7.
pub const SCHEMA_SQL: &str = include_str!("schema.sql");

/// Meta table key storing `SCHEMA_VERSION`.
pub(crate) const META_SCHEMA_VERSION: &str = "schema_version";
/// Meta table key storing the indexed Git `HEAD` commit SHA (if available).
pub(crate) const META_INDEXED_HEAD_SHA: &str = "indexed_head_sha";
/// Meta table key storing the deterministic build digest of indexed workspace files.
pub(crate) const META_BUILD_DIGEST: &str = "build_digest";
/// Meta table key storing the deterministic digest of `doctree.toml`.
pub(crate) const META_CONFIG_DIGEST: &str = "config_digest";
/// Meta table key storing JSON-encoded `validation.require_verification_for`.
pub(crate) const META_REQUIRE_VERIFICATION_FOR: &str = "require_verification_for";
/// Meta table key storing JSON-encoded outgoing verification relation names.
pub(crate) const META_VERIFIED_BY_RELATIONS: &str = "verified_by_relations";
/// Meta table key storing JSON-encoded incoming verification relation names.
pub(crate) const META_VERIFIES_RELATIONS: &str = "verifies_relations";

/// Busy timeout applied to file-backed SQLite connections.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Monotonic per-process sequence counter ensuring unique temp DB paths.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Mode used by a build or sync operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// Database was already current with `HEAD` and workspace file contents.
    UpToDate,
    /// Existing database was updated incrementally in a single transaction.
    Incremental,
    /// Database was rebuilt from scratch into a temp file and atomically swapped in.
    Rebuilt,
    /// Ephemeral in-memory database was populated.
    InMemory,
}

/// Summary metrics reported after building or syncing a SQLite read model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSummary {
    /// Strategy executed during this sync operation.
    pub mode: SyncMode,
    /// Indexed Git commit SHA, if inside a Git repository with commits.
    pub indexed_head_sha: Option<String>,
    /// Total documents indexed.
    pub documents_total: usize,
    /// Total items indexed.
    pub items_total: usize,
    /// Number of items added during this sync (equals `items_total` for rebuilds).
    pub items_added: usize,
    /// Number of existing items updated during this sync.
    pub items_updated: usize,
    /// Number of stale items removed during this sync.
    pub items_removed: usize,
    /// Number of suspect links currently reported by `v_suspect_links`.
    pub suspect_links: usize,
    /// Number of unratified active items currently reported by `v_unratified_items`.
    pub unratified_items: usize,
}

/// Prepared document row ready for insertion.
struct PreparedDocument {
    doc_id: String,
    prefix: String,
    title: String,
    path: String,
}

/// Prepared link row ready for insertion.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedLink {
    src_id: String,
    relation: String,
    dst_id: String,
    target_hash: Option<String>,
    reviewed_by: Option<String>,
    note: Option<String>,
    reviewed_at: Option<String>,
}

/// Prepared outline node row ready for insertion in pre-order (parents before children).
struct PreparedOutlineNode {
    node_id: String,
    doc_id: String,
    parent_id: Option<String>,
    item_id: Option<String>,
    title: Option<String>,
    display_num: Option<String>,
    depth: i64,
    sort_order: i64,
    node_type: String,
}

/// Prepared item row and child rows ready for SQLite insertion or diff comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedItem {
    id: String,
    doc_id: String,
    kind: String,
    status: String,
    title: String,
    statement: String,
    rationale: Option<String>,
    notes: Option<String>,
    origin_author: String,
    normative_hash: String,
    reviewed_hash: Option<String>,
    ratified_by: Option<String>,
    ratified_at: Option<String>,
    meta_labels: Option<String>,
    normative_notes: Option<String>,
    path: String,
    contributors: Option<String>,
    source_system: Option<String>,
    lifecycle_json: Option<String>,
    provenance_json: Option<String>,
    links: Vec<PreparedLink>,
    tags: Vec<String>,
    extensions: Vec<(String, String)>,
    fts_notes: Option<String>,
    fts_tags: String,
}

/// Prepared rows for an entire workspace ready for SQLite insertion.
struct PreparedWorkspace {
    documents: Vec<PreparedDocument>,
    items: Vec<PreparedItem>,
    outline_nodes: Vec<PreparedOutlineNode>,
}

/// Snapshot metadata computed for a build or sync pass.
struct SnapshotMeta {
    indexed_head_sha: Option<String>,
    build_digest: Option<String>,
    config_digest: Option<String>,
    require_verification_for: String,
    verified_by_relations: String,
    verifies_relations: String,
}

/// Opens `db_path`, rebuilding or incrementally syncing it from `root` first.
///
/// If `db_path` does not exist (e.g., `.cache/doctree.db` was deleted), it is
/// transparently rebuilt atomically from scratch.
///
/// # Errors
///
/// Returns [`StoreError`] if workspace loading, Git inspection, SQLite sync,
/// or opening the resulting database fails.
pub fn open_or_sync(
    root: &Path,
    db_path: &Path,
) -> Result<(SqliteBackend, SyncSummary), StoreError> {
    let summary = sync_db(root, db_path)?;
    let backend = SqliteBackend::open(db_path)?;
    Ok((backend, summary))
}

/// Performs a full parallel rebuild of the SQLite read model into a temp file
/// in the same directory as `db_path`, optimizes FTS5, checkpoints and switches
/// out of WAL mode so no sidecar files race with readers, closes the handle,
/// and atomically swaps it onto `db_path` via `rename()`.
///
/// # Errors
///
/// Returns [`StoreError`] if workspace loading, Git provenance extraction,
/// SQLite population, checkpointing, or atomic rename fails.
pub fn rebuild_db(root: &Path, db_path: &Path) -> Result<SyncSummary, StoreError> {
    let workspace = load_workspace(root)?;
    let head_sha = head_commit_sha(root).map_err(git_err)?;
    let config_digest = compute_config_digest(&workspace)?;
    let build_digest = compute_build_digest(&workspace)?;
    let tracked_paths = collect_item_paths(&workspace);
    let provenance = collect_provenance(root, None, &tracked_paths).map_err(git_err)?;

    rebuild_db_from_parts(
        &workspace,
        db_path,
        head_sha,
        Some(build_digest),
        Some(config_digest),
        &provenance,
    )
}

/// Incrementally synchronizes `db_path` with `root`, automatically falling back
/// to [`rebuild_db`] when `db_path` is missing, unreadable, has a different
/// `meta.schema_version`, or has a different `meta.config_digest`.
///
/// # Errors
///
/// Returns [`StoreError`] if workspace loading, Git inspection, or SQLite
/// updates fail.
pub fn sync_db(root: &Path, db_path: &Path) -> Result<SyncSummary, StoreError> {
    if !db_path.exists() {
        return rebuild_db(root, db_path);
    }

    let workspace = load_workspace(root)?;
    let current_head = head_commit_sha(root).map_err(git_err)?;
    let current_config_digest = compute_config_digest(&workspace)?;
    let current_build_digest = compute_build_digest(&workspace)?;

    let Ok((mut conn, meta_map)) = open_rw_wal(db_path).and_then(|conn| {
        let meta = read_meta_map(&conn)?;
        Ok((conn, meta))
    }) else {
        return fallback_rebuild(
            root,
            &workspace,
            db_path,
            current_head,
            current_build_digest,
            current_config_digest,
        );
    };

    let schema_matches =
        meta_map.get(META_SCHEMA_VERSION).map(String::as_str) == Some(SCHEMA_VERSION);
    let config_matches = meta_map.get(META_CONFIG_DIGEST).map(String::as_str)
        == Some(current_config_digest.as_str());

    if !schema_matches || !config_matches {
        drop(conn);
        return fallback_rebuild(
            root,
            &workspace,
            db_path,
            current_head,
            current_build_digest,
            current_config_digest,
        );
    }

    let stored_head = meta_map.get(META_INDEXED_HEAD_SHA).cloned();
    let stored_build_digest = meta_map.get(META_BUILD_DIGEST).cloned();
    if stored_head == current_head && stored_build_digest.as_deref() == Some(&current_build_digest)
    {
        let (documents_total, items_total, suspect_links, unratified_items) =
            query_summary_counts(&conn)?;
        return Ok(SyncSummary {
            mode: SyncMode::UpToDate,
            indexed_head_sha: current_head,
            documents_total,
            items_total,
            items_added: 0,
            items_updated: 0,
            items_removed: 0,
            suspect_links,
            unratified_items,
        });
    }

    apply_incremental_sync(
        root,
        &workspace,
        &mut conn,
        current_head,
        current_build_digest,
        current_config_digest,
    )
}

fn fallback_rebuild(
    root: &Path,
    workspace: &LoadedWorkspace,
    db_path: &Path,
    current_head: Option<String>,
    current_build_digest: String,
    current_config_digest: String,
) -> Result<SyncSummary, StoreError> {
    let tracked_paths = collect_item_paths(workspace);
    let provenance = collect_provenance(root, None, &tracked_paths).map_err(git_err)?;
    rebuild_db_from_parts(
        workspace,
        db_path,
        current_head,
        Some(current_build_digest),
        Some(current_config_digest),
        &provenance,
    )
}

fn apply_incremental_sync(
    root: &Path,
    workspace: &LoadedWorkspace,
    conn: &mut Connection,
    current_head: Option<String>,
    current_build_digest: String,
    current_config_digest: String,
) -> Result<SyncSummary, StoreError> {
    let tracked_paths = collect_item_paths(workspace);
    let provenance = collect_provenance(root, None, &tracked_paths).map_err(git_err)?;
    let prepared = prepare_workspace_rows(workspace)?;
    let snap_meta = build_snapshot_meta(
        workspace,
        current_head.clone(),
        Some(current_build_digest),
        Some(current_config_digest),
    )?;

    let tx = conn.transaction().map_err(sql_err)?;
    let existing_items = load_existing_items(&tx)?;

    let new_item_ids: BTreeSet<&str> = prepared.items.iter().map(|it| it.id.as_str()).collect();
    let removed_ids: Vec<String> = existing_items
        .keys()
        .filter(|id| !new_item_ids.contains(id.as_str()))
        .cloned()
        .collect();

    let mut added_items = Vec::new();
    let mut updated_items = Vec::new();
    for item in &prepared.items {
        match existing_items.get(&item.id) {
            None => added_items.push(item),
            Some(existing) if existing != item => updated_items.push(item),
            Some(_) => {}
        }
    }

    // Refresh outline_nodes cleanly first so doc deletions cannot violate FKs.
    tx.execute("DELETE FROM outline_nodes", [])
        .map_err(sql_err)?;

    for removed_id in &removed_ids {
        tx.execute("DELETE FROM items WHERE id = ?1", params![removed_id])
            .map_err(sql_err)?;
        tx.execute("DELETE FROM items_fts WHERE id = ?1", params![removed_id])
            .map_err(sql_err)?;
    }

    let new_doc_ids: BTreeSet<&str> = prepared
        .documents
        .iter()
        .map(|d| d.doc_id.as_str())
        .collect();
    for doc_id in load_existing_doc_ids(&tx)? {
        if !new_doc_ids.contains(doc_id.as_str()) {
            tx.execute("DELETE FROM documents WHERE doc_id = ?1", params![doc_id])
                .map_err(sql_err)?;
        }
    }
    upsert_documents(&tx, &prepared.documents)?;

    for item in &added_items {
        insert_item_full(&tx, item)?;
        insert_item_fts(&tx, item)?;
    }
    for item in &updated_items {
        delete_item_children(&tx, &item.id)?;
        upsert_item_row(&tx, item)?;
        insert_item_children(&tx, item)?;
        tx.execute("DELETE FROM items_fts WHERE id = ?1", params![item.id])
            .map_err(sql_err)?;
        insert_item_fts(&tx, item)?;
    }

    insert_outline_nodes(&tx, &prepared.outline_nodes)?;
    tx.execute("DELETE FROM git_provenance", [])
        .map_err(sql_err)?;
    insert_git_provenance(&tx, &prepared.items, workspace, &provenance)?;
    upsert_meta(&tx, &snap_meta)?;
    tx.commit().map_err(sql_err)?;

    if !removed_ids.is_empty() || !added_items.is_empty() || !updated_items.is_empty() {
        optimize_fts(conn)?;
    }
    checkpoint_wal(conn)?;

    let (documents_total, items_total, suspect_links, unratified_items) =
        query_summary_counts(conn)?;

    Ok(SyncSummary {
        mode: SyncMode::Incremental,
        indexed_head_sha: current_head,
        documents_total,
        items_total,
        items_added: added_items.len(),
        items_updated: updated_items.len(),
        items_removed: removed_ids.len(),
        suspect_links,
        unratified_items,
    })
}

/// Builds an ephemeral in-memory [`SqliteBackend`] directly from a Git ref
/// (`tag`, branch, SHA, or revspec) without touching the working tree or disk.
///
/// # Errors
///
/// Returns [`StoreError`] if loading the workspace or Git provenance at `git_ref`
/// fails, or if populating the in-memory SQLite database fails.
pub fn build_in_memory_at_ref(
    repo_root: &Path,
    git_ref: &str,
) -> Result<SqliteBackend, StoreError> {
    let workspace = doctree_git::load_workspace_at_ref(repo_root, git_ref).map_err(git_err)?;
    let tracked_paths = collect_item_paths(&workspace);
    let provenance =
        collect_provenance(repo_root, Some(git_ref), &tracked_paths).map_err(git_err)?;

    let conn = Connection::open_in_memory().map_err(sql_err)?;
    apply_schema(&conn, true)?;

    let snap_meta = build_snapshot_meta(&workspace, Some(git_ref.to_owned()), None, None)?;
    populate_full_database(&conn, &workspace, &snap_meta, &provenance)?;

    Ok(SqliteBackend::from_connection(conn, None))
}

/// Builds an ephemeral in-memory [`SqliteBackend`] from an already-loaded workspace.
///
/// # Errors
///
/// Returns [`StoreError`] if populating the in-memory SQLite database fails.
pub fn build_in_memory_from_workspace(
    workspace: &LoadedWorkspace,
    indexed_head_sha: Option<String>,
    provenance: &BTreeMap<String, FileProvenance>,
) -> Result<SqliteBackend, StoreError> {
    let conn = Connection::open_in_memory().map_err(sql_err)?;
    apply_schema(&conn, true)?;

    let snap_meta = build_snapshot_meta(workspace, indexed_head_sha, None, None)?;
    populate_full_database(&conn, workspace, &snap_meta, provenance)?;

    Ok(SqliteBackend::from_connection(conn, None))
}

/// Builds a fresh temp database file next to `db_path` and atomically renames it into place.
fn rebuild_db_from_parts(
    workspace: &LoadedWorkspace,
    db_path: &Path,
    indexed_head_sha: Option<String>,
    build_digest: Option<String>,
    config_digest: Option<String>,
    provenance: &BTreeMap<String, FileProvenance>,
) -> Result<SyncSummary, StoreError> {
    let parent = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| StoreError::Io {
        message: format!("failed to create directory '{}': {e}", parent.display()),
    })?;

    let tmp_path = temp_db_path(db_path, parent);
    let build_result = (|| -> Result<SyncSummary, StoreError> {
        // Ensure no stale file exists at tmp_path before creating the DB.
        cleanup_temp_files(&tmp_path);

        let conn = Connection::open(&tmp_path).map_err(sql_err)?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
        apply_schema(&conn, false)?;

        let snap_meta = build_snapshot_meta(
            workspace,
            indexed_head_sha.clone(),
            build_digest,
            config_digest,
        )?;
        populate_full_database(&conn, workspace, &snap_meta, provenance)?;
        optimize_fts(&conn)?;

        let (documents_total, items_total, suspect_links, unratified_items) =
            query_summary_counts(&conn)?;

        // Flush WAL completely and transition the temp DB to rollback-journal
        // (DELETE) mode before closing and renaming. This makes the renamed
        // file 100% self-contained with zero orphaned -wal/-shm sidecars that
        // could collide with concurrent POSIX readers pinned to an old inode.
        checkpoint_wal(&conn)?;
        let _mode: String = conn
            .query_row("PRAGMA journal_mode = DELETE;", [], |row| row.get(0))
            .map_err(sql_err)?;
        drop(conn);

        fs::rename(&tmp_path, db_path).map_err(|e| StoreError::Io {
            message: format!(
                "failed to atomically rename '{}' to '{}': {e}",
                tmp_path.display(),
                db_path.display()
            ),
        })?;

        Ok(SyncSummary {
            mode: SyncMode::Rebuilt,
            indexed_head_sha,
            documents_total,
            items_total,
            items_added: items_total,
            items_updated: 0,
            items_removed: 0,
            suspect_links,
            unratified_items,
        })
    })();

    if build_result.is_err() {
        cleanup_temp_files(&tmp_path);
    }

    build_result
}

fn temp_db_path(db_path: &Path, parent: &Path) -> PathBuf {
    let base_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("doctree.db");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    parent.join(format!("{base_name}.tmp.{}.{seq}", std::process::id()))
}

fn cleanup_temp_files(tmp_path: &Path) {
    let _ = fs::remove_file(tmp_path);
    let mut wal = tmp_path.as_os_str().to_os_string();
    wal.push("-wal");
    let _ = fs::remove_file(PathBuf::from(wal));
    let mut shm = tmp_path.as_os_str().to_os_string();
    shm.push("-shm");
    let _ = fs::remove_file(PathBuf::from(shm));
}

fn open_rw_wal(db_path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open(db_path).map_err(sql_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(sql_err)?;
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = WAL;", [], |row| row.get(0))
        .map_err(sql_err)?;
    Ok(conn)
}

fn apply_schema(conn: &Connection, in_memory: bool) -> Result<(), StoreError> {
    if in_memory {
        // SQLite ignores WAL on `:memory:` connections, but skipping the PRAGMA
        // explicitly avoids unnecessary mode-change statements in memory builds.
        let ddl = SCHEMA_SQL.replace("PRAGMA journal_mode = WAL;", "");
        conn.execute_batch(&ddl).map_err(sql_err)?;
    } else {
        conn.execute_batch(SCHEMA_SQL).map_err(sql_err)?;
    }
    Ok(())
}

fn populate_full_database(
    conn: &Connection,
    workspace: &LoadedWorkspace,
    snap_meta: &SnapshotMeta,
    provenance: &BTreeMap<String, FileProvenance>,
) -> Result<(), StoreError> {
    let prepared = prepare_workspace_rows(workspace)?;

    let tx = conn.unchecked_transaction().map_err(sql_err)?;
    upsert_meta(&tx, snap_meta)?;
    upsert_documents(&tx, &prepared.documents)?;
    for item in &prepared.items {
        insert_item_full(&tx, item)?;
        insert_item_fts(&tx, item)?;
    }
    insert_outline_nodes(&tx, &prepared.outline_nodes)?;
    insert_git_provenance(&tx, &prepared.items, workspace, provenance)?;
    tx.commit().map_err(sql_err)?;
    Ok(())
}

fn prepare_workspace_rows(workspace: &LoadedWorkspace) -> Result<PreparedWorkspace, StoreError> {
    let mut documents = Vec::with_capacity(workspace.documents.len());
    for (slug, doc) in &workspace.documents {
        documents.push(PreparedDocument {
            doc_id: slug.clone(),
            prefix: doc.config.prefix.clone(),
            title: doc.outline.title.clone(),
            path: doc.config.path.clone(),
        });
    }

    // Deduplicate by ID (first occurrence wins, matching `LoadedWorkspace::loaded_items_by_id`).
    let items_by_id: Vec<&LoadedItem> = workspace.loaded_items_by_id().into_values().collect();

    // Prepare JSON serializations and sorted child rows in parallel via `rayon`.
    let mut items = items_by_id
        .into_par_iter()
        .map(prepare_item)
        .collect::<Result<Vec<_>, StoreError>>()?;
    items.sort_by(|a, b| a.id.cmp(&b.id));

    let mut outline_nodes = Vec::new();
    for (slug, doc) in &workspace.documents {
        for node in &doc.numbered_outline.nodes {
            flatten_numbered_node(slug, None, node, &mut outline_nodes);
        }
    }

    Ok(PreparedWorkspace {
        documents,
        items,
        outline_nodes,
    })
}

fn prepare_item(loaded: &LoadedItem) -> Result<PreparedItem, StoreError> {
    let item = &loaded.item;

    let meta_labels = item
        .meta
        .as_ref()
        .filter(|m| !m.labels.is_empty())
        .map(|m| serde_json::to_string(&m.labels))
        .transpose()?;

    let contributors = if item.authorship.contributors.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&item.authorship.contributors)?)
    };

    let lifecycle_json = item
        .lifecycle
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;

    let provenance_json = if item.provenance.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&item.provenance)?)
    };

    // Deduplicate and sort links by PRIMARY KEY (src_id, relation, dst_id).
    let mut link_map: BTreeMap<(String, String), PreparedLink> = BTreeMap::new();
    for link in &item.links {
        link_map.insert(
            (link.relation.clone(), link.target.clone()),
            PreparedLink {
                src_id: item.id.clone(),
                relation: link.relation.clone(),
                dst_id: link.target.clone(),
                target_hash: link.target_hash.clone(),
                reviewed_by: link.reviewed_by.clone(),
                note: link.note.clone(),
                reviewed_at: link.reviewed_at.clone(),
            },
        );
    }
    let links: Vec<PreparedLink> = link_map.into_values().collect();

    // Deduplicate and sort tags.
    let tag_set: BTreeSet<String> = item.tags.iter().cloned().collect();
    let tags: Vec<String> = tag_set.into_iter().collect();
    let fts_tags = tags.join(" ");

    // ExtMap is already `BTreeMap<String, serde_json::Value>`.
    let mut extensions = Vec::with_capacity(item.ext.len());
    for (namespace, value) in &item.ext {
        let payload = serde_json::to_string(value)?;
        extensions.push((namespace.clone(), payload));
    }

    let fts_notes = match (&item.notes, &item.normative_notes) {
        (Some(notes), Some(norm)) => Some(format!("{notes}\n{norm}")),
        (Some(notes), None) => Some(notes.clone()),
        (None, Some(norm)) => Some(norm.clone()),
        (None, None) => None,
    };

    Ok(PreparedItem {
        id: item.id.clone(),
        doc_id: loaded.doc.clone(),
        kind: item.kind.as_str().to_owned(),
        status: item.status.as_str().to_owned(),
        title: item.title.clone(),
        statement: item.statement.clone(),
        rationale: item.rationale.clone(),
        notes: item.notes.clone(),
        origin_author: item.authorship.origin_author.clone(),
        normative_hash: loaded.normative_hash.clone(),
        reviewed_hash: item.review.as_ref().and_then(|r| r.reviewed_hash.clone()),
        ratified_by: item.review.as_ref().and_then(|r| r.ratified_by.clone()),
        ratified_at: item.review.as_ref().and_then(|r| r.ratified_at.clone()),
        meta_labels,
        normative_notes: item.normative_notes.clone(),
        path: loaded.source_path_posix(),
        contributors,
        source_system: item.authorship.source_system.clone(),
        lifecycle_json,
        provenance_json,
        links,
        tags,
        extensions,
        fts_notes,
        fts_tags,
    })
}

fn flatten_numbered_node(
    doc_id: &str,
    parent_id: Option<&str>,
    node: &NumberedNode,
    out: &mut Vec<PreparedOutlineNode>,
) {
    out.push(PreparedOutlineNode {
        node_id: node.id.clone(),
        doc_id: doc_id.to_owned(),
        parent_id: parent_id.map(str::to_owned),
        item_id: None,
        title: Some(node.title.clone()),
        display_num: node.display_num.clone(),
        depth: i64::try_from(node.depth).unwrap_or(i64::MAX),
        sort_order: i64::try_from(node.sort_order).unwrap_or(i64::MAX),
        node_type: node.kind.as_str().to_owned(),
    });

    for placement in &node.items {
        let synthetic_id = format!(
            "{}::item::{}::{}",
            node.id, placement.index_in_node, placement.item_id
        );
        out.push(PreparedOutlineNode {
            node_id: synthetic_id,
            doc_id: doc_id.to_owned(),
            parent_id: Some(node.id.clone()),
            item_id: Some(placement.item_id.clone()),
            title: None,
            display_num: placement.display_num.clone(),
            depth: i64::try_from(placement.depth).unwrap_or(i64::MAX),
            sort_order: i64::try_from(placement.sort_order).unwrap_or(i64::MAX),
            node_type: "item".to_owned(),
        });
    }

    for child in &node.children {
        flatten_numbered_node(doc_id, Some(&node.id), child, out);
    }
}

fn build_snapshot_meta(
    workspace: &LoadedWorkspace,
    indexed_head_sha: Option<String>,
    build_digest: Option<String>,
    config_digest: Option<String>,
) -> Result<SnapshotMeta, StoreError> {
    let required_kinds: Vec<&str> = workspace
        .config
        .validation
        .require_verification_for
        .iter()
        .map(|k| k.as_str())
        .collect();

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

    Ok(SnapshotMeta {
        indexed_head_sha,
        build_digest,
        config_digest,
        require_verification_for: serde_json::to_string(&required_kinds)?,
        verified_by_relations: serde_json::to_string(&outgoing_rels)?,
        verifies_relations: serde_json::to_string(&incoming_rels)?,
    })
}

fn upsert_meta(tx: &Transaction<'_>, meta: &SnapshotMeta) -> Result<(), StoreError> {
    let mut stmt = tx
        .prepare(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .map_err(sql_err)?;

    stmt.execute(params![META_SCHEMA_VERSION, SCHEMA_VERSION])
        .map_err(sql_err)?;

    for (key, value_opt) in [
        (META_INDEXED_HEAD_SHA, meta.indexed_head_sha.as_deref()),
        (META_BUILD_DIGEST, meta.build_digest.as_deref()),
        (META_CONFIG_DIGEST, meta.config_digest.as_deref()),
    ] {
        if let Some(value) = value_opt {
            stmt.execute(params![key, value]).map_err(sql_err)?;
        } else {
            tx.execute("DELETE FROM meta WHERE key = ?1", params![key])
                .map_err(sql_err)?;
        }
    }

    stmt.execute(params![
        META_REQUIRE_VERIFICATION_FOR,
        meta.require_verification_for
    ])
    .map_err(sql_err)?;
    stmt.execute(params![
        META_VERIFIED_BY_RELATIONS,
        meta.verified_by_relations
    ])
    .map_err(sql_err)?;
    stmt.execute(params![META_VERIFIES_RELATIONS, meta.verifies_relations])
        .map_err(sql_err)?;

    Ok(())
}

fn upsert_documents(
    tx: &Transaction<'_>,
    documents: &[PreparedDocument],
) -> Result<(), StoreError> {
    let mut stmt = tx
        .prepare(
            "INSERT INTO documents (doc_id, prefix, title, path) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(doc_id) DO UPDATE SET \
               prefix = excluded.prefix, \
               title = excluded.title, \
               path = excluded.path",
        )
        .map_err(sql_err)?;
    for doc in documents {
        stmt.execute(params![doc.doc_id, doc.prefix, doc.title, doc.path])
            .map_err(sql_err)?;
    }
    Ok(())
}

fn insert_item_full(tx: &Transaction<'_>, item: &PreparedItem) -> Result<(), StoreError> {
    upsert_item_row(tx, item)?;
    insert_item_children(tx, item)?;
    Ok(())
}

fn upsert_item_row(tx: &Transaction<'_>, item: &PreparedItem) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO items ( \
           id, doc_id, kind, status, title, statement, rationale, notes, \
           origin_author, normative_hash, reviewed_hash, ratified_by, ratified_at, \
           meta_labels, normative_notes, path, contributors, source_system, \
           lifecycle_json, provenance_json \
         ) VALUES ( \
           ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
           ?9, ?10, ?11, ?12, ?13, \
           ?14, ?15, ?16, ?17, ?18, \
           ?19, ?20 \
         ) \
         ON CONFLICT(id) DO UPDATE SET \
           doc_id = excluded.doc_id, \
           kind = excluded.kind, \
           status = excluded.status, \
           title = excluded.title, \
           statement = excluded.statement, \
           rationale = excluded.rationale, \
           notes = excluded.notes, \
           origin_author = excluded.origin_author, \
           normative_hash = excluded.normative_hash, \
           reviewed_hash = excluded.reviewed_hash, \
           ratified_by = excluded.ratified_by, \
           ratified_at = excluded.ratified_at, \
           meta_labels = excluded.meta_labels, \
           normative_notes = excluded.normative_notes, \
           path = excluded.path, \
           contributors = excluded.contributors, \
           source_system = excluded.source_system, \
           lifecycle_json = excluded.lifecycle_json, \
           provenance_json = excluded.provenance_json",
        params![
            item.id,
            item.doc_id,
            item.kind,
            item.status,
            item.title,
            item.statement,
            item.rationale,
            item.notes,
            item.origin_author,
            item.normative_hash,
            item.reviewed_hash,
            item.ratified_by,
            item.ratified_at,
            item.meta_labels,
            item.normative_notes,
            item.path,
            item.contributors,
            item.source_system,
            item.lifecycle_json,
            item.provenance_json,
        ],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn delete_item_children(tx: &Transaction<'_>, item_id: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM item_links WHERE src_id = ?1", params![item_id])
        .map_err(sql_err)?;
    tx.execute("DELETE FROM item_tags WHERE item_id = ?1", params![item_id])
        .map_err(sql_err)?;
    tx.execute(
        "DELETE FROM item_extensions WHERE item_id = ?1",
        params![item_id],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn insert_item_children(tx: &Transaction<'_>, item: &PreparedItem) -> Result<(), StoreError> {
    if !item.links.is_empty() {
        let mut stmt = tx
            .prepare(
                "INSERT INTO item_links \
                   (src_id, relation, dst_id, target_hash, reviewed_by, note, reviewed_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(sql_err)?;
        for link in &item.links {
            stmt.execute(params![
                link.src_id,
                link.relation,
                link.dst_id,
                link.target_hash,
                link.reviewed_by,
                link.note,
                link.reviewed_at,
            ])
            .map_err(sql_err)?;
        }
    }

    if !item.tags.is_empty() {
        let mut stmt = tx
            .prepare("INSERT INTO item_tags (item_id, tag) VALUES (?1, ?2)")
            .map_err(sql_err)?;
        for tag in &item.tags {
            stmt.execute(params![item.id, tag]).map_err(sql_err)?;
        }
    }

    if !item.extensions.is_empty() {
        let mut stmt = tx
            .prepare(
                "INSERT INTO item_extensions (item_id, namespace, payload) \
                 VALUES (?1, ?2, ?3)",
            )
            .map_err(sql_err)?;
        for (namespace, payload) in &item.extensions {
            stmt.execute(params![item.id, namespace, payload])
                .map_err(sql_err)?;
        }
    }

    Ok(())
}

fn insert_item_fts(tx: &Transaction<'_>, item: &PreparedItem) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO items_fts (id, title, statement, rationale, notes, tags) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            item.id,
            item.title,
            item.statement,
            item.rationale.as_deref().unwrap_or(""),
            item.fts_notes.as_deref().unwrap_or(""),
            item.fts_tags,
        ],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn insert_outline_nodes(
    tx: &Transaction<'_>,
    nodes: &[PreparedOutlineNode],
) -> Result<(), StoreError> {
    let mut stmt = tx
        .prepare(
            "INSERT INTO outline_nodes \
               (node_id, doc_id, parent_id, item_id, title, display_num, depth, sort_order, node_type) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .map_err(sql_err)?;
    for node in nodes {
        stmt.execute(params![
            node.node_id,
            node.doc_id,
            node.parent_id,
            node.item_id,
            node.title,
            node.display_num,
            node.depth,
            node.sort_order,
            node.node_type,
        ])
        .map_err(sql_err)?;
    }
    Ok(())
}

fn insert_git_provenance(
    tx: &Transaction<'_>,
    items: &[PreparedItem],
    workspace: &LoadedWorkspace,
    provenance: &BTreeMap<String, FileProvenance>,
) -> Result<(), StoreError> {
    let item_paths: BTreeMap<String, String> = workspace
        .loaded_items_by_id()
        .into_iter()
        .map(|(id, loaded)| (id, loaded.source_path_posix()))
        .collect();

    let mut stmt = tx
        .prepare(
            "INSERT INTO git_provenance \
               (item_id, last_commit_sha, last_commit_at, first_commit_sha, last_committer) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .map_err(sql_err)?;

    for item in items {
        let Some(path) = item_paths.get(&item.id) else {
            continue;
        };
        let Some(prov) = provenance.get(path) else {
            continue;
        };
        stmt.execute(params![
            item.id,
            prov.last_commit_sha,
            prov.last_commit_at,
            prov.first_commit_sha,
            prov.last_committer,
        ])
        .map_err(sql_err)?;
    }

    Ok(())
}

fn read_meta_map(conn: &Connection) -> Result<BTreeMap<String, String>, StoreError> {
    let mut stmt = conn
        .prepare("SELECT key, value FROM meta")
        .map_err(sql_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_err)?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (k, v) = row.map_err(sql_err)?;
        map.insert(k, v);
    }
    Ok(map)
}

fn load_existing_doc_ids(tx: &Transaction<'_>) -> Result<Vec<String>, StoreError> {
    let mut stmt = tx
        .prepare("SELECT doc_id FROM documents ORDER BY doc_id")
        .map_err(sql_err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sql_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(sql_err)?);
    }
    Ok(out)
}

fn load_existing_items(tx: &Transaction<'_>) -> Result<BTreeMap<String, PreparedItem>, StoreError> {
    let mut items = BTreeMap::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT id, doc_id, kind, status, title, statement, rationale, notes, \
                        origin_author, normative_hash, reviewed_hash, ratified_by, ratified_at, \
                        meta_labels, normative_notes, path, contributors, source_system, \
                        lifecycle_json, provenance_json \
                 FROM items ORDER BY id",
            )
            .map_err(sql_err)?;
        let rows = stmt.query_map([], map_prepared_item_row).map_err(sql_err)?;
        for row in rows {
            let item = row.map_err(sql_err)?;
            items.insert(item.id.clone(), item);
        }
    }
    load_existing_item_children(tx, &mut items)?;
    Ok(items)
}

fn map_prepared_item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PreparedItem> {
    let notes: Option<String> = row.get(7)?;
    let normative_notes: Option<String> = row.get(14)?;
    let fts_notes = match (&notes, &normative_notes) {
        (Some(n), Some(norm)) => Some(format!("{n}\n{norm}")),
        (Some(n), None) => Some(n.clone()),
        (None, Some(norm)) => Some(norm.clone()),
        (None, None) => None,
    };
    Ok(PreparedItem {
        id: row.get(0)?,
        doc_id: row.get(1)?,
        kind: row.get(2)?,
        status: row.get(3)?,
        title: row.get(4)?,
        statement: row.get(5)?,
        rationale: row.get(6)?,
        notes,
        origin_author: row.get(8)?,
        normative_hash: row.get(9)?,
        reviewed_hash: row.get(10)?,
        ratified_by: row.get(11)?,
        ratified_at: row.get(12)?,
        meta_labels: row.get(13)?,
        normative_notes,
        path: row.get(15)?,
        contributors: row.get(16)?,
        source_system: row.get(17)?,
        lifecycle_json: row.get(18)?,
        provenance_json: row.get(19)?,
        links: Vec::new(),
        tags: Vec::new(),
        extensions: Vec::new(),
        fts_notes,
        fts_tags: String::new(),
    })
}

fn load_existing_item_children(
    tx: &Transaction<'_>,
    items: &mut BTreeMap<String, PreparedItem>,
) -> Result<(), StoreError> {
    {
        let mut stmt = tx
            .prepare(
                "SELECT src_id, relation, dst_id, target_hash, reviewed_by, note, reviewed_at \
                 FROM item_links ORDER BY src_id, relation, dst_id",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(PreparedLink {
                    src_id: row.get(0)?,
                    relation: row.get(1)?,
                    dst_id: row.get(2)?,
                    target_hash: row.get(3)?,
                    reviewed_by: row.get(4)?,
                    note: row.get(5)?,
                    reviewed_at: row.get(6)?,
                })
            })
            .map_err(sql_err)?;
        for row in rows {
            let link = row.map_err(sql_err)?;
            if let Some(item) = items.get_mut(&link.src_id) {
                item.links.push(link);
            }
        }
    }

    {
        let mut stmt = tx
            .prepare("SELECT item_id, tag FROM item_tags ORDER BY item_id, tag")
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sql_err)?;
        for row in rows {
            let (item_id, tag) = row.map_err(sql_err)?;
            if let Some(item) = items.get_mut(&item_id) {
                item.tags.push(tag);
            }
        }
        for item in items.values_mut() {
            item.fts_tags = item.tags.join(" ");
        }
    }

    {
        let mut stmt = tx
            .prepare(
                "SELECT item_id, namespace, payload FROM item_extensions \
                 ORDER BY item_id, namespace",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_err)?;
        for row in rows {
            let (item_id, namespace, payload) = row.map_err(sql_err)?;
            if let Some(item) = items.get_mut(&item_id) {
                item.extensions.push((namespace, payload));
            }
        }
    }

    Ok(())
}

fn optimize_fts(conn: &Connection) -> Result<(), StoreError> {
    conn.execute("INSERT INTO items_fts(items_fts) VALUES('optimize')", [])
        .map_err(sql_err)?;
    Ok(())
}

fn checkpoint_wal(conn: &Connection) -> Result<(), StoreError> {
    let _: Option<(i64, i64, i64)> = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(sql_err)?;
    Ok(())
}

fn query_summary_counts(conn: &Connection) -> Result<(usize, usize, usize, usize), StoreError> {
    let docs: i64 = conn
        .query_row("SELECT count(*) FROM documents", [], |r| r.get(0))
        .map_err(sql_err)?;
    let items: i64 = conn
        .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
        .map_err(sql_err)?;
    let suspect: i64 = conn
        .query_row("SELECT count(*) FROM v_suspect_links", [], |r| r.get(0))
        .map_err(sql_err)?;
    let unratified: i64 = conn
        .query_row("SELECT count(*) FROM v_unratified_items", [], |r| r.get(0))
        .map_err(sql_err)?;
    Ok((
        i64_to_usize(docs),
        i64_to_usize(items),
        i64_to_usize(suspect),
        i64_to_usize(unratified),
    ))
}

fn collect_item_paths(workspace: &LoadedWorkspace) -> Vec<String> {
    let paths: BTreeSet<String> = workspace
        .all_items()
        .into_iter()
        .map(LoadedItem::source_path_posix)
        .collect();
    paths.into_iter().collect()
}

fn config_rel_path(workspace: &LoadedWorkspace) -> String {
    workspace
        .config_path
        .strip_prefix(&workspace.root)
        .map_or_else(
            |_| CONFIG_FILE_NAME.to_owned(),
            |p| p.to_string_lossy().replace('\\', "/"),
        )
}

fn compute_config_digest(workspace: &LoadedWorkspace) -> Result<String, StoreError> {
    let rel = config_rel_path(workspace);
    working_tree_digest(&workspace.root, &[rel]).map_err(git_err)
}

fn compute_build_digest(workspace: &LoadedWorkspace) -> Result<String, StoreError> {
    let mut tracked = BTreeSet::new();
    tracked.insert(config_rel_path(workspace));

    for ext in workspace.config.extensions.values() {
        tracked.insert(ext.schema.replace('\\', "/"));
    }

    for doc in workspace.documents.values() {
        let doc_path = doc.config.path.replace('\\', "/");
        tracked.insert(format!("{doc_path}/{DOC_CONFIG_FILE_NAME}"));
        tracked.insert(doc.outline_path.to_string_lossy().replace('\\', "/"));
        for item in &doc.items {
            tracked.insert(item.source_path_posix());
        }
    }

    let path_list: Vec<String> = tracked.into_iter().collect();
    working_tree_digest(&workspace.root, &path_list).map_err(git_err)
}

#[allow(clippy::needless_pass_by_value)]
pub(crate) fn sql_err(err: rusqlite::Error) -> StoreError {
    StoreError::Backend {
        message: err.to_string(),
    }
}

#[allow(clippy::needless_pass_by_value)]
fn git_err(err: doctree_git::GitError) -> StoreError {
    StoreError::Backend {
        message: err.to_string(),
    }
}

pub(crate) fn i64_to_usize(val: i64) -> usize {
    usize::try_from(val).unwrap_or(0)
}
