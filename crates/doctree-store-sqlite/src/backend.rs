//! `StorageBackend` implementation backed by SQLite + FTS5 + recursive CTEs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;

use doctree_core::{ExtMap, ItemKind, ItemStatus, Lifecycle, Provenance};
use doctree_store::{
    CoverageReport, IndexMeta, ItemLinkRecord, ItemProvenance, ItemRecord, OutlineNodeRecord,
    SearchHit, SearchPage, SearchQuery, StorageBackend, StoreError, SubtreePage, SuspectLinkRecord,
    TraceNode, UnratifiedItemRecord,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::builder::{
    BUSY_TIMEOUT, META_BUILD_DIGEST, META_CONFIG_DIGEST, META_INDEXED_HEAD_SHA,
    META_REQUIRE_VERIFICATION_FOR, META_SCHEMA_VERSION, META_VERIFIED_BY_RELATIONS,
    META_VERIFIES_RELATIONS, i64_to_usize, sql_err,
};

/// SQLite-backed implementation of [`StorageBackend`].
///
/// Holds a `Mutex<Connection>` pinned to the opened database inode so POSIX
/// atomic `rename()` swaps performed by [`crate::rebuild_db`] never disrupt
/// in-flight queries on an existing handle. Call [`SqliteBackend::reload`] after
/// an external swap to re-open the latest database file at `db_path`.
pub struct SqliteBackend {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
}

impl std::fmt::Debug for SqliteBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteBackend")
            .field("db_path", &self.db_path)
            .finish_non_exhaustive()
    }
}

impl SqliteBackend {
    /// Opens an existing file-backed SQLite read-model database at `db_path`.
    ///
    /// Does not modify the database file's journal mode so concurrent readers
    /// opening freshly renamed rollback-journal files never collide with stale
    /// WAL sidecars from prior inodes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if opening or configuring the connection fails.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = db_path.as_ref().to_path_buf();
        let conn = open_read_connection(&path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path),
        })
    }

    /// Wraps an already-opened [`Connection`] (used by in-memory builders).
    #[must_use]
    pub fn from_connection(conn: Connection, db_path: Option<PathBuf>) -> Self {
        Self {
            conn: Mutex::new(conn),
            db_path,
        }
    }

    /// Returns the filesystem path of the backing SQLite file, or `None` for `:memory:`.
    #[must_use]
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    /// Re-opens `db_path` and swaps the internal connection under the mutex.
    ///
    /// For in-memory backends (`db_path` is `None`), this is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if opening the replacement connection fails or
    /// the internal mutex is poisoned.
    pub fn reload(&self) -> Result<(), StoreError> {
        let Some(path) = self.db_path.as_deref() else {
            return Ok(());
        };
        let new_conn = open_read_connection(path)?;
        let mut guard = self.lock_conn()?;
        *guard = new_conn;
        Ok(())
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, StoreError> {
        self.conn.lock().map_err(|_| StoreError::Backend {
            message: "SQLite connection mutex poisoned".to_owned(),
        })
    }
}

fn open_read_connection(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open(path).map_err(sql_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(sql_err)?;
    Ok(conn)
}

impl StorageBackend for SqliteBackend {
    fn meta_info(&self) -> Result<IndexMeta, StoreError> {
        let conn = self.lock_conn()?;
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

        let schema_version = map.get(META_SCHEMA_VERSION).cloned().unwrap_or_default();

        Ok(IndexMeta {
            schema_version,
            indexed_head_sha: map.get(META_INDEXED_HEAD_SHA).cloned(),
            build_digest: map.get(META_BUILD_DIGEST).cloned(),
            config_digest: map.get(META_CONFIG_DIGEST).cloned(),
        })
    }

    fn get_item(&self, id: &str, include_ext: bool) -> Result<Option<ItemRecord>, StoreError> {
        let conn = self.lock_conn()?;
        load_item_record(&conn, id, include_ext)
    }

    fn get_outline(&self, doc: &str) -> Result<Vec<OutlineNodeRecord>, StoreError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT o.node_id, o.doc_id, o.parent_id, o.sort_order, o.display_num, \
                        COALESCE(o.title, i.title, o.item_id, ''), o.node_type, o.item_id \
                 FROM outline_nodes o \
                 LEFT JOIN items i ON i.id = o.item_id \
                 WHERE o.doc_id = ?1 \
                 ORDER BY o.sort_order, o.node_id",
            )
            .map_err(sql_err)?;

        let rows = stmt
            .query_map(params![doc], |row| {
                let sort_order: i64 = row.get(3)?;
                Ok(OutlineNodeRecord {
                    node_id: row.get(0)?,
                    doc: row.get(1)?,
                    parent_id: row.get(2)?,
                    sort_order: u32::try_from(sort_order).unwrap_or(u32::MAX),
                    display_num: row.get(4)?,
                    title: row.get(5)?,
                    node_type: row.get(6)?,
                    item_id: row.get(7)?,
                })
            })
            .map_err(sql_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sql_err)?);
        }
        Ok(out)
    }

    fn get_subtree(
        &self,
        node_id: &str,
        depth: Option<u32>,
        limit: usize,
        offset: usize,
    ) -> Result<SubtreePage, StoreError> {
        let conn = self.lock_conn()?;
        let max_rel_depth: Option<i64> = depth.map(i64::from);

        let item_ids: Vec<String> = {
            let mut stmt = conn
                .prepare(
                    "WITH RECURSIVE sub(node_id, item_id, sort_order, rel_depth, is_item) AS ( \
                       SELECT node_id, item_id, sort_order, 0, CASE WHEN item_id IS NULL THEN 0 ELSE 1 END \
                       FROM outline_nodes \
                       WHERE node_id = ?1 \
                       UNION ALL \
                       SELECT o.node_id, o.item_id, o.sort_order, \
                              CASE WHEN o.item_id IS NULL THEN s.rel_depth + 1 ELSE s.rel_depth END, \
                              CASE WHEN o.item_id IS NULL THEN 0 ELSE 1 END \
                       FROM sub s \
                       JOIN outline_nodes o ON o.parent_id = s.node_id \
                       WHERE s.is_item = 0 \
                         AND (?2 IS NULL OR s.rel_depth < ?2 OR (o.item_id IS NOT NULL AND s.rel_depth <= ?2)) \
                     ) \
                     SELECT s.item_id \
                     FROM sub s \
                     JOIN items i ON i.id = s.item_id \
                     WHERE s.item_id IS NOT NULL \
                     ORDER BY s.sort_order, s.node_id",
                )
                .map_err(sql_err)?;

            let rows = stmt
                .query_map(params![node_id, max_rel_depth], |row| {
                    row.get::<_, String>(0)
                })
                .map_err(sql_err)?;

            let mut ids = Vec::new();
            for row in rows {
                ids.push(row.map_err(sql_err)?);
            }
            ids
        };

        let total = item_ids.len();
        let slice_end = offset.saturating_add(limit).min(total);
        let page_ids = if offset >= total || limit == 0 {
            &[][..]
        } else {
            &item_ids[offset..slice_end]
        };

        let mut items = Vec::with_capacity(page_ids.len());
        for item_id in page_ids {
            if let Some(record) = load_item_record(&conn, item_id, true)? {
                items.push(record);
            }
        }

        let next_offset = if offset.saturating_add(items.len()) < total {
            Some(offset.saturating_add(items.len()))
        } else {
            None
        };

        Ok(SubtreePage {
            node_id: node_id.to_owned(),
            items,
            total,
            limit,
            offset,
            next_offset,
        })
    }

    fn search_items(&self, query: &SearchQuery) -> Result<SearchPage, StoreError> {
        let conn = self.lock_conn()?;
        let trimmed = query.query.trim();

        let fts_match = if trimmed.is_empty() {
            None
        } else {
            let Some(escaped) = escape_fts5_query(trimmed) else {
                // Non-empty punctuation-only query has zero FTS tokens; return empty safely.
                return Ok(SearchPage {
                    hits: Vec::new(),
                    total: 0,
                    limit: query.limit,
                    offset: query.offset,
                    next_offset: None,
                });
            };
            Some(escaped)
        };

        let (from_sql, where_sql, filter_params) =
            build_search_filters(query, fts_match.as_deref());
        let count_sql = format!("SELECT count(*) {from_sql} {where_sql}");
        let total_i64: i64 = conn
            .query_row(&count_sql, params_from_iter(filter_params.iter()), |row| {
                row.get(0)
            })
            .map_err(sql_err)?;
        let total = i64_to_usize(total_i64);

        if query.limit == 0 || query.offset >= total {
            return Ok(SearchPage {
                hits: Vec::new(),
                total,
                limit: query.limit,
                offset: query.offset,
                next_offset: None,
            });
        }

        let hits = fetch_search_hits(
            &conn,
            from_sql,
            &where_sql,
            filter_params,
            fts_match.is_some(),
            query.limit,
            query.offset,
        )?;
        let next_offset = if query.offset.saturating_add(hits.len()) < total {
            Some(query.offset.saturating_add(hits.len()))
        } else {
            None
        };

        Ok(SearchPage {
            hits,
            total,
            limit: query.limit,
            offset: query.offset,
            next_offset,
        })
    }

    fn trace_upstream(
        &self,
        id: &str,
        relation: Option<&str>,
        max_depth: u32,
    ) -> Result<Vec<TraceNode>, StoreError> {
        if max_depth == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let max_depth_i64 = i64::from(max_depth);

        let mut stmt = conn
            .prepare(
                "WITH RECURSIVE trace(node_id, depth, relation, via_id, target_hash, dst_hash, path) AS ( \
                   SELECT l.src_id, 1, l.relation, l.dst_id, l.target_hash, tgt.normative_hash, \
                          '|' || ?1 || '|' || l.src_id || '|' \
                   FROM item_links l \
                   LEFT JOIN items tgt ON tgt.id = l.dst_id \
                   WHERE l.dst_id = ?1 \
                     AND (?2 IS NULL OR l.relation = ?2) \
                   UNION ALL \
                   SELECT l.src_id, t.depth + 1, l.relation, l.dst_id, l.target_hash, tgt.normative_hash, \
                          t.path || l.src_id || '|' \
                   FROM trace t \
                   JOIN item_links l ON l.dst_id = t.node_id \
                   LEFT JOIN items tgt ON tgt.id = l.dst_id \
                   WHERE t.depth < ?3 \
                     AND (?2 IS NULL OR l.relation = ?2) \
                     AND instr(t.path, '|' || l.src_id || '|') = 0 \
                 ) \
                 SELECT t.node_id, i.doc_id, i.kind, i.status, i.title, \
                        (SELECT o.display_num FROM outline_nodes o \
                         WHERE o.item_id = i.id AND o.display_num IS NOT NULL \
                         ORDER BY o.sort_order LIMIT 1), \
                        t.depth, t.relation, t.via_id, \
                        i.normative_hash, t.target_hash, t.dst_hash \
                 FROM trace t \
                 JOIN items i ON i.id = t.node_id \
                 ORDER BY t.depth, t.node_id, t.relation, t.via_id",
            )
            .map_err(sql_err)?;

        collect_trace_nodes(&mut stmt, params![id, relation, max_depth_i64])
    }

    fn trace_downstream(
        &self,
        id: &str,
        relation: Option<&str>,
        max_depth: u32,
    ) -> Result<Vec<TraceNode>, StoreError> {
        if max_depth == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let max_depth_i64 = i64::from(max_depth);

        let mut stmt = conn
            .prepare(
                "WITH RECURSIVE trace(node_id, depth, relation, via_id, target_hash, path) AS ( \
                   SELECT l.dst_id, 1, l.relation, l.src_id, l.target_hash, \
                          '|' || ?1 || '|' || l.dst_id || '|' \
                   FROM item_links l \
                   WHERE l.src_id = ?1 \
                     AND (?2 IS NULL OR l.relation = ?2) \
                   UNION ALL \
                   SELECT l.dst_id, t.depth + 1, l.relation, l.src_id, l.target_hash, \
                          t.path || l.dst_id || '|' \
                   FROM trace t \
                   JOIN item_links l ON l.src_id = t.node_id \
                   WHERE t.depth < ?3 \
                     AND (?2 IS NULL OR l.relation = ?2) \
                     AND instr(t.path, '|' || l.dst_id || '|') = 0 \
                 ) \
                 SELECT t.node_id, i.doc_id, i.kind, i.status, i.title, \
                        (SELECT o.display_num FROM outline_nodes o \
                         WHERE o.item_id = i.id AND o.display_num IS NOT NULL \
                         ORDER BY o.sort_order LIMIT 1), \
                        t.depth, t.relation, t.via_id, \
                        i.normative_hash, t.target_hash, i.normative_hash \
                 FROM trace t \
                 JOIN items i ON i.id = t.node_id \
                 ORDER BY t.depth, t.node_id, t.relation, t.via_id",
            )
            .map_err(sql_err)?;

        collect_trace_nodes(&mut stmt, params![id, relation, max_depth_i64])
    }

    fn list_suspect_links(
        &self,
        doc: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<SuspectLinkRecord>, StoreError> {
        let conn = self.lock_conn()?;
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

        let mut stmt = conn
            .prepare(
                "SELECT v.src_id, v.relation, v.dst_id, v.target_hash, v.current_target_hash, \
                        s.doc_id, t.doc_id, s.title, t.title \
                 FROM v_suspect_links v \
                 LEFT JOIN items s ON s.id = v.src_id \
                 LEFT JOIN items t ON t.id = v.dst_id \
                 WHERE (?1 IS NULL OR s.doc_id = ?1 OR t.doc_id = ?1) \
                 ORDER BY v.src_id, v.relation, v.dst_id \
                 LIMIT ?2 OFFSET ?3",
            )
            .map_err(sql_err)?;

        let rows = stmt
            .query_map(params![doc, limit_i64, offset_i64], |row| {
                Ok(SuspectLinkRecord {
                    src_id: row.get(0)?,
                    relation: row.get(1)?,
                    dst_id: row.get(2)?,
                    target_hash: row.get(3)?,
                    current_target_hash: row.get(4)?,
                    src_doc: row.get(5)?,
                    dst_doc: row.get(6)?,
                    src_title: row.get(7)?,
                    dst_title: row.get(8)?,
                })
            })
            .map_err(sql_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sql_err)?);
        }
        Ok(out)
    }

    fn list_unratified_items(
        &self,
        doc: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<UnratifiedItemRecord>, StoreError> {
        let conn = self.lock_conn()?;
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

        let mut stmt = conn
            .prepare(
                "SELECT v.id, v.doc_id, v.kind, v.status, i.title, \
                        v.normative_hash, v.reviewed_hash, \
                        (SELECT o.display_num FROM outline_nodes o \
                         WHERE o.item_id = v.id AND o.display_num IS NOT NULL \
                         ORDER BY o.sort_order LIMIT 1) \
                 FROM v_unratified_items v \
                 JOIN items i ON i.id = v.id \
                 WHERE (?1 IS NULL OR v.doc_id = ?1) \
                 ORDER BY v.id \
                 LIMIT ?2 OFFSET ?3",
            )
            .map_err(sql_err)?;

        let rows = stmt
            .query_map(params![doc, limit_i64, offset_i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(sql_err)?;

        let mut out = Vec::new();
        for row in rows {
            let (id, doc_id, kind_s, status_s, title, normative_hash, reviewed_hash, display_num) =
                row.map_err(sql_err)?;
            out.push(UnratifiedItemRecord {
                id,
                doc: doc_id,
                kind: parse_kind(&kind_s)?,
                status: parse_status(&status_s)?,
                title,
                normative_hash,
                reviewed_hash,
                display_num,
            });
        }
        Ok(out)
    }

    fn coverage_report(&self, doc: Option<&str>) -> Result<CoverageReport, StoreError> {
        let conn = self.lock_conn()?;

        let total_i64: i64 = conn
            .query_row(
                "SELECT count(*) FROM items WHERE (?1 IS NULL OR doc_id = ?1)",
                params![doc],
                |r| r.get(0),
            )
            .map_err(sql_err)?;

        let by_kind = query_grouped_counts(
            &conn,
            "SELECT kind, count(*) FROM items WHERE (?1 IS NULL OR doc_id = ?1) \
             GROUP BY kind ORDER BY kind",
            doc,
        )?;
        let by_status = query_grouped_counts(
            &conn,
            "SELECT status, count(*) FROM items WHERE (?1 IS NULL OR doc_id = ?1) \
             GROUP BY status ORDER BY status",
            doc,
        )?;

        let required_kinds: BTreeSet<String> =
            read_meta_string_set(&conn, META_REQUIRE_VERIFICATION_FOR)?;
        let missing_verification = if required_kinds.is_empty() {
            Vec::new()
        } else {
            let mut outgoing_rels = read_meta_string_set(&conn, META_VERIFIED_BY_RELATIONS)?;
            if outgoing_rels.is_empty() {
                outgoing_rels.insert("verified_by".to_owned());
            }
            let mut incoming_rels = read_meta_string_set(&conn, META_VERIFIES_RELATIONS)?;
            if incoming_rels.is_empty() {
                incoming_rels.insert("verifies".to_owned());
            }
            compute_missing_verification(
                &conn,
                doc,
                &required_kinds,
                &outgoing_rels,
                &incoming_rels,
            )?
        };

        let orphan_items = {
            let mut stmt = conn
                .prepare(
                    "SELECT i.id \
                     FROM items i \
                     WHERE (?1 IS NULL OR i.doc_id = ?1) \
                       AND i.status NOT IN ('split', 'merged', 'retired') \
                       AND NOT EXISTS ( \
                         SELECT 1 FROM outline_nodes o WHERE o.item_id = i.id \
                       ) \
                     ORDER BY i.id",
                )
                .map_err(sql_err)?;
            let rows = stmt
                .query_map(params![doc], |r| r.get::<_, String>(0))
                .map_err(sql_err)?;
            let mut orphans = Vec::new();
            for row in rows {
                orphans.push(row.map_err(sql_err)?);
            }
            orphans
        };

        let suspect_i64: i64 = conn
            .query_row(
                "SELECT count(*) FROM v_suspect_links v \
                 LEFT JOIN items s ON s.id = v.src_id \
                 LEFT JOIN items t ON t.id = v.dst_id \
                 WHERE (?1 IS NULL OR s.doc_id = ?1 OR t.doc_id = ?1)",
                params![doc],
                |r| r.get(0),
            )
            .map_err(sql_err)?;

        let unratified_i64: i64 = conn
            .query_row(
                "SELECT count(*) FROM v_unratified_items \
                 WHERE (?1 IS NULL OR doc_id = ?1)",
                params![doc],
                |r| r.get(0),
            )
            .map_err(sql_err)?;

        Ok(CoverageReport {
            doc: doc.map(str::to_owned),
            total_items: i64_to_usize(total_i64),
            by_kind,
            by_status,
            missing_verification,
            orphan_items,
            suspect_link_count: i64_to_usize(suspect_i64),
            unratified_count: i64_to_usize(unratified_i64),
        })
    }

    fn get_provenance(&self, id: &str) -> Result<Option<ItemProvenance>, StoreError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT i.id, i.doc_id, i.path, i.origin_author, i.contributors, \
                        i.source_system, i.provenance_json, \
                        g.first_commit_sha, g.last_commit_sha, g.last_commit_at, g.last_committer \
                 FROM items i \
                 LEFT JOIN git_provenance g ON g.item_id = i.id \
                 WHERE i.id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                    ))
                },
            )
            .optional()
            .map_err(sql_err)?;

        let Some((
            item_id,
            doc,
            path,
            origin_author,
            contributors_json,
            source_system,
            provenance_json,
            first_commit_sha,
            last_commit_sha,
            last_commit_at,
            last_committer,
        )) = row
        else {
            return Ok(None);
        };

        let contributors: Vec<String> = contributors_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();

        let external_sources: Vec<Provenance> = provenance_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();

        Ok(Some(ItemProvenance {
            id: item_id,
            doc,
            path,
            origin_author,
            contributors,
            source_system,
            external_sources,
            first_commit_sha,
            last_commit_sha,
            last_commit_at,
            last_committer,
        }))
    }
}

struct RawItemRow {
    id: String,
    doc: String,
    kind: String,
    status: String,
    title: String,
    statement: String,
    normative_notes: Option<String>,
    rationale: Option<String>,
    notes: Option<String>,
    path: String,
    display_num: Option<String>,
    node_id: Option<String>,
    normative_hash: String,
    reviewed_hash: Option<String>,
    ratified_by: Option<String>,
    ratified_at: Option<String>,
    origin_author: String,
    contributors_json: Option<String>,
    source_system: Option<String>,
    lifecycle_json: Option<String>,
    last_commit_sha: Option<String>,
}

fn build_search_filters(
    query: &SearchQuery,
    fts_expr: Option<&str>,
) -> (&'static str, String, Vec<SqlValue>) {
    let mut where_clauses = Vec::new();
    let mut filter_params: Vec<SqlValue> = Vec::new();

    if let Some(expr) = fts_expr {
        where_clauses.push("items_fts MATCH ?".to_owned());
        filter_params.push(SqlValue::Text(expr.to_owned()));
    }
    if let Some(ref doc) = query.doc {
        where_clauses.push("i.doc_id = ?".to_owned());
        filter_params.push(SqlValue::Text(doc.clone()));
    }
    if let Some(kind) = query.kind {
        where_clauses.push("i.kind = ?".to_owned());
        filter_params.push(SqlValue::Text(kind.as_str().to_owned()));
    }
    if let Some(status) = query.status {
        where_clauses.push("i.status = ?".to_owned());
        filter_params.push(SqlValue::Text(status.as_str().to_owned()));
    }
    for tag in &query.tags {
        where_clauses.push(
            "EXISTS (SELECT 1 FROM item_tags t WHERE t.item_id = i.id AND t.tag = ?)".to_owned(),
        );
        filter_params.push(SqlValue::Text(tag.clone()));
    }

    let where_sql = if where_clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_clauses.join(" AND "))
    };
    let from_sql = if fts_expr.is_some() {
        "FROM items_fts JOIN items i ON i.id = items_fts.id"
    } else {
        "FROM items i"
    };

    (from_sql, where_sql, filter_params)
}

fn fetch_search_hits(
    conn: &Connection,
    from_sql: &str,
    where_sql: &str,
    mut page_params: Vec<SqlValue>,
    has_fts: bool,
    limit: usize,
    offset: usize,
) -> Result<Vec<SearchHit>, StoreError> {
    let select_sql = if has_fts {
        format!(
            "SELECT i.id, i.doc_id, i.kind, i.status, i.title, \
                    snippet(items_fts, 2, '', '', '...', 24), \
                    (SELECT o.display_num FROM outline_nodes o \
                     WHERE o.item_id = i.id AND o.display_num IS NOT NULL \
                     ORDER BY o.sort_order LIMIT 1), \
                    i.normative_hash, \
                    bm25(items_fts) AS rank \
             {from_sql} {where_sql} \
             ORDER BY rank, i.id \
             LIMIT ? OFFSET ?"
        )
    } else {
        format!(
            "SELECT i.id, i.doc_id, i.kind, i.status, i.title, \
                    NULL, \
                    (SELECT o.display_num FROM outline_nodes o \
                     WHERE o.item_id = i.id AND o.display_num IS NOT NULL \
                     ORDER BY o.sort_order LIMIT 1), \
                    i.normative_hash, \
                    NULL AS rank \
             {from_sql} {where_sql} \
             ORDER BY i.id \
             LIMIT ? OFFSET ?"
        )
    };

    page_params.push(SqlValue::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
    page_params.push(SqlValue::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));

    let mut stmt = conn.prepare(&select_sql).map_err(sql_err)?;
    let rows = stmt
        .query_map(params_from_iter(page_params.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<f64>>(8)?,
            ))
        })
        .map_err(sql_err)?;

    let mut hits = Vec::new();
    for row in rows {
        let (id, doc, kind_s, status_s, title, snippet, display_num, normative_hash, rank) =
            row.map_err(sql_err)?;
        let tags = load_item_tags(conn, &id)?;
        hits.push(SearchHit {
            id,
            doc,
            kind: parse_kind(&kind_s)?,
            status: parse_status(&status_s)?,
            title,
            snippet,
            display_num,
            normative_hash,
            tags,
            rank,
        });
    }
    Ok(hits)
}

fn load_item_record(
    conn: &Connection,
    id: &str,
    include_ext: bool,
) -> Result<Option<ItemRecord>, StoreError> {
    let raw = conn
        .query_row(
            "SELECT i.id, i.doc_id, i.kind, i.status, i.title, i.statement, \
                    i.normative_notes, i.rationale, i.notes, i.path, \
                    (SELECT o.display_num FROM outline_nodes o \
                     WHERE o.item_id = i.id AND o.display_num IS NOT NULL \
                     ORDER BY o.sort_order LIMIT 1), \
                    (SELECT o.parent_id FROM outline_nodes o \
                     WHERE o.item_id = i.id \
                     ORDER BY (o.display_num IS NULL), o.sort_order LIMIT 1), \
                    i.normative_hash, i.reviewed_hash, i.ratified_by, i.ratified_at, \
                    i.origin_author, i.contributors, i.source_system, i.lifecycle_json, \
                    g.last_commit_sha \
             FROM items i \
             LEFT JOIN git_provenance g ON g.item_id = i.id \
             WHERE i.id = ?1",
            params![id],
            |row| {
                Ok(RawItemRow {
                    id: row.get(0)?,
                    doc: row.get(1)?,
                    kind: row.get(2)?,
                    status: row.get(3)?,
                    title: row.get(4)?,
                    statement: row.get(5)?,
                    normative_notes: row.get(6)?,
                    rationale: row.get(7)?,
                    notes: row.get(8)?,
                    path: row.get(9)?,
                    display_num: row.get(10)?,
                    node_id: row.get(11)?,
                    normative_hash: row.get(12)?,
                    reviewed_hash: row.get(13)?,
                    ratified_by: row.get(14)?,
                    ratified_at: row.get(15)?,
                    origin_author: row.get(16)?,
                    contributors_json: row.get(17)?,
                    source_system: row.get(18)?,
                    lifecycle_json: row.get(19)?,
                    last_commit_sha: row.get(20)?,
                })
            },
        )
        .optional()
        .map_err(sql_err)?;

    let Some(raw) = raw else {
        return Ok(None);
    };

    let contributors: Vec<String> = raw
        .contributors_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let lifecycle: Option<Lifecycle> = raw
        .lifecycle_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?;
    let tags = load_item_tags(conn, &raw.id)?;
    let links = load_item_links(conn, &raw.id)?;
    let ext = if include_ext {
        load_item_extensions(conn, &raw.id)?
    } else {
        BTreeMap::new()
    };

    Ok(Some(ItemRecord {
        id: raw.id,
        doc: raw.doc,
        kind: parse_kind(&raw.kind)?,
        status: parse_status(&raw.status)?,
        title: raw.title,
        statement: raw.statement,
        normative_notes: raw.normative_notes,
        rationale: raw.rationale,
        notes: raw.notes,
        path: raw.path,
        display_num: raw.display_num,
        node_id: raw.node_id,
        normative_hash: raw.normative_hash,
        reviewed_hash: raw.reviewed_hash,
        ratified_by: raw.ratified_by,
        ratified_at: raw.ratified_at,
        origin_author: raw.origin_author,
        contributors,
        source_system: raw.source_system,
        tags,
        links,
        lifecycle,
        ext,
        last_commit_sha: raw.last_commit_sha,
    }))
}

fn load_item_tags(conn: &Connection, item_id: &str) -> Result<Vec<String>, StoreError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM item_tags WHERE item_id = ?1 ORDER BY tag")
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![item_id], |row| row.get::<_, String>(0))
        .map_err(sql_err)?;
    let mut tags = Vec::new();
    for row in rows {
        tags.push(row.map_err(sql_err)?);
    }
    Ok(tags)
}

fn load_item_links(conn: &Connection, item_id: &str) -> Result<Vec<ItemLinkRecord>, StoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT src_id, relation, dst_id, target_hash, reviewed_by, reviewed_at, note \
             FROM item_links WHERE src_id = ?1 ORDER BY relation, dst_id",
        )
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![item_id], |row| {
            Ok(ItemLinkRecord {
                src_id: row.get(0)?,
                relation: row.get(1)?,
                dst_id: row.get(2)?,
                target_hash: row.get(3)?,
                reviewed_by: row.get(4)?,
                reviewed_at: row.get(5)?,
                note: row.get(6)?,
            })
        })
        .map_err(sql_err)?;
    let mut links = Vec::new();
    for row in rows {
        links.push(row.map_err(sql_err)?);
    }
    Ok(links)
}

fn load_item_extensions(conn: &Connection, item_id: &str) -> Result<ExtMap, StoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT namespace, payload FROM item_extensions \
             WHERE item_id = ?1 ORDER BY namespace",
        )
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![item_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_err)?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (namespace, payload) = row.map_err(sql_err)?;
        let value: serde_json::Value = serde_json::from_str(&payload)?;
        map.insert(namespace, value);
    }
    Ok(map)
}

fn collect_trace_nodes(
    stmt: &mut rusqlite::Statement<'_>,
    params: impl rusqlite::Params,
) -> Result<Vec<TraceNode>, StoreError> {
    let rows = stmt
        .query_map(params, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
            ))
        })
        .map_err(sql_err)?;

    let mut seen_ids = BTreeSet::new();
    let mut out = Vec::new();
    for row in rows {
        let (
            node_id,
            doc,
            kind_s,
            status_s,
            title,
            display_num,
            depth_i64,
            relation,
            via_id,
            normative_hash,
            target_hash,
            compared_dst_hash,
        ) = row.map_err(sql_err)?;

        // Keep shortest-depth discovery per reached item ID (deterministic due to ORDER BY).
        if !seen_ids.insert(node_id.clone()) {
            continue;
        }

        let is_suspect = match (target_hash.as_deref(), compared_dst_hash.as_deref()) {
            (Some(recorded), Some(current)) => recorded != current,
            _ => false,
        };

        out.push(TraceNode {
            id: node_id,
            doc,
            kind: parse_kind(&kind_s)?,
            status: parse_status(&status_s)?,
            title,
            display_num,
            depth: u32::try_from(depth_i64).unwrap_or(u32::MAX),
            relation,
            via_id,
            is_suspect,
            normative_hash,
            target_hash,
        });
    }

    Ok(out)
}

fn query_grouped_counts(
    conn: &Connection,
    sql: &str,
    doc: Option<&str>,
) -> Result<BTreeMap<String, usize>, StoreError> {
    let mut stmt = conn.prepare(sql).map_err(sql_err)?;
    let rows = stmt
        .query_map(params![doc], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sql_err)?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (key, count) = row.map_err(sql_err)?;
        map.insert(key, i64_to_usize(count));
    }
    Ok(map)
}

fn read_meta_string_set(conn: &Connection, key: &str) -> Result<BTreeSet<String>, StoreError> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(sql_err)?;
    let Some(json) = raw else {
        return Ok(BTreeSet::new());
    };
    let values: Vec<String> = serde_json::from_str(&json)?;
    Ok(values.into_iter().collect())
}

fn compute_missing_verification(
    conn: &Connection,
    doc: Option<&str>,
    required_kinds: &BTreeSet<String>,
    outgoing_rels: &BTreeSet<String>,
    incoming_rels: &BTreeSet<String>,
) -> Result<Vec<String>, StoreError> {
    let mut verified_ids = BTreeSet::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT l.src_id, l.relation, l.dst_id, s.status, t.status \
                 FROM item_links l \
                 JOIN items s ON s.id = l.src_id \
                 LEFT JOIN items t ON t.id = l.dst_id",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })
            .map_err(sql_err)?;

        for row in rows {
            let (src_id, relation, dst_id, src_status, dst_status) = row.map_err(sql_err)?;
            let dst_active_target = dst_status
                .as_deref()
                .is_some_and(|st| !is_tombstone_str(st));
            if outgoing_rels.contains(&relation) && dst_active_target {
                verified_ids.insert(src_id);
            }
            if incoming_rels.contains(&relation) && !is_tombstone_str(&src_status) {
                verified_ids.insert(dst_id);
            }
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT id, kind FROM items \
             WHERE (?1 IS NULL OR doc_id = ?1) AND status = 'active' \
             ORDER BY id",
        )
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![doc], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_err)?;

    let mut missing = Vec::new();
    for row in rows {
        let (id, kind) = row.map_err(sql_err)?;
        if required_kinds.contains(&kind) && !verified_ids.contains(&id) {
            missing.push(id);
        }
    }
    Ok(missing)
}

fn is_tombstone_str(status: &str) -> bool {
    matches!(status, "split" | "merged" | "retired")
}

/// Escapes arbitrary user search text into a safe FTS5 `MATCH` expression.
///
/// Wraps each whitespace-delimited token containing at least one Unicode
/// alphanumeric character in double quotes (doubling any embedded `"`). This
/// ensures hyphenated IDs (`PV-7K2M9P4X`), colons, quotes, parentheses, and
/// FTS5 keywords (`AND`, `OR`, `NOT`, `NEAR`) never trigger syntax errors.
///
/// Returns `None` if no searchable alphanumeric tokens remain.
pub(crate) fn escape_fts5_query(raw: &str) -> Option<String> {
    let mut terms = Vec::new();
    for token in raw.split_whitespace() {
        if !token.chars().any(char::is_alphanumeric) {
            continue;
        }
        let escaped = token.replace('"', "\"\"");
        terms.push(format!("\"{escaped}\""));
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

fn parse_kind(raw: &str) -> Result<ItemKind, StoreError> {
    ItemKind::from_str(raw).map_err(|message| StoreError::Backend {
        message: format!("invalid stored item kind: {message}"),
    })
}

fn parse_status(raw: &str) -> Result<ItemStatus, StoreError> {
    ItemStatus::from_str(raw).map_err(|message| StoreError::Backend {
        message: format!("invalid stored item status: {message}"),
    })
}
