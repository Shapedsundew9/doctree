PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;

CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
); -- schema_version, indexed_head_sha, build_digest, config_digest

CREATE TABLE documents (
  doc_id  TEXT PRIMARY KEY,
  prefix  TEXT NOT NULL UNIQUE,
  title   TEXT NOT NULL,
  path    TEXT NOT NULL
);

CREATE TABLE outline_nodes (
  node_id      TEXT PRIMARY KEY,
  doc_id       TEXT NOT NULL REFERENCES documents(doc_id),
  parent_id    TEXT REFERENCES outline_nodes(node_id),
  item_id      TEXT,
  title        TEXT,
  display_num  TEXT,
  depth        INTEGER NOT NULL,
  sort_order   INTEGER NOT NULL,
  node_type    TEXT NOT NULL
);

CREATE TABLE items (
  id              TEXT PRIMARY KEY,
  doc_id          TEXT NOT NULL REFERENCES documents(doc_id),
  kind            TEXT NOT NULL,
  status          TEXT NOT NULL,
  title           TEXT NOT NULL,
  statement       TEXT NOT NULL,
  rationale       TEXT,
  notes           TEXT,
  origin_author   TEXT NOT NULL,
  normative_hash  TEXT NOT NULL,
  reviewed_hash   TEXT,
  ratified_by     TEXT,
  ratified_at     TEXT,
  meta_labels     TEXT,
  normative_notes TEXT,
  path            TEXT NOT NULL,
  contributors    TEXT,
  source_system   TEXT,
  lifecycle_json  TEXT,
  provenance_json TEXT
);

CREATE TABLE item_links (
  src_id       TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
  relation     TEXT NOT NULL,
  dst_id       TEXT NOT NULL,
  target_hash  TEXT,
  reviewed_by  TEXT,
  note         TEXT,
  reviewed_at  TEXT,
  PRIMARY KEY (src_id, relation, dst_id)
);

CREATE TABLE item_tags (
  item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
  tag     TEXT NOT NULL,
  PRIMARY KEY (item_id, tag)
);

CREATE TABLE item_extensions (
  item_id    TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
  namespace  TEXT NOT NULL,
  payload    TEXT NOT NULL,
  PRIMARY KEY (item_id, namespace)
);

CREATE TABLE git_provenance (
  item_id           TEXT PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
  last_commit_sha   TEXT NOT NULL,
  last_commit_at    TEXT NOT NULL,
  first_commit_sha  TEXT NOT NULL,
  last_committer    TEXT NOT NULL
);

CREATE VIRTUAL TABLE items_fts USING fts5(
  id, title, statement, rationale, notes, tags
);

CREATE VIEW v_suspect_links AS
  SELECT l.src_id, l.relation, l.dst_id, l.target_hash,
         t.normative_hash AS current_target_hash
  FROM item_links l
  JOIN items t ON t.id = l.dst_id
  WHERE l.target_hash IS NOT NULL
    AND l.target_hash != t.normative_hash;

CREATE VIEW v_unratified_items AS
  SELECT id, doc_id, kind, status, normative_hash, reviewed_hash
  FROM items
  WHERE status = 'active'
    AND (reviewed_hash IS NULL OR reviewed_hash != normative_hash);

CREATE INDEX idx_item_links_dst_id ON item_links(dst_id);
CREATE INDEX idx_items_doc_kind_status ON items(doc_id, kind, status);
CREATE INDEX idx_outline_nodes_doc_parent_sort ON outline_nodes(doc_id, parent_id, sort_order);
CREATE INDEX idx_outline_nodes_item_id ON outline_nodes(item_id);
