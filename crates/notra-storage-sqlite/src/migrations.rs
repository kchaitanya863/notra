use notra_core::{NotraError, Result};
use rusqlite::Connection;

const SCHEMA_V1: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 5000;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS workspaces (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS pages (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    parent_id TEXT,
    database_id TEXT,
    title TEXT NOT NULL,
    position TEXT NOT NULL,
    is_favorite INTEGER NOT NULL DEFAULT 0,
    is_template INTEGER NOT NULL DEFAULT 0,
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_pages_ws ON pages(workspace_id, deleted_at, position);
CREATE INDEX IF NOT EXISTS idx_pages_parent ON pages(parent_id);

CREATE TABLE IF NOT EXISTS blocks (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    parent_block_id TEXT,
    block_type TEXT NOT NULL,
    position TEXT NOT NULL,
    plain_text TEXT NOT NULL DEFAULT '',
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_blocks_page ON blocks(page_id, deleted_at, position);
CREATE INDEX IF NOT EXISTS idx_blocks_parent ON blocks(parent_block_id);
CREATE INDEX IF NOT EXISTS idx_blocks_ws ON blocks(workspace_id);

CREATE TABLE IF NOT EXISTS databases_tbl (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    page_id TEXT,
    title TEXT NOT NULL,
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_databases_ws ON databases_tbl(workspace_id, deleted_at);

CREATE TABLE IF NOT EXISTS database_rows (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    database_id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    position TEXT NOT NULL,
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_db_rows_db ON database_rows(database_id, deleted_at, position);

CREATE TABLE IF NOT EXISTS comments (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    block_id TEXT,
    deleted_at TEXT,
    updated_hlc TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_comments_page ON comments(page_id, deleted_at);

CREATE TABLE IF NOT EXISTS snapshots (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_snapshots_page ON snapshots(page_id, created_at DESC);

CREATE TABLE IF NOT EXISTS blobs (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    meta_json TEXT NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_blobs_ws ON blobs(workspace_id);

CREATE TABLE IF NOT EXISTS page_links (
    source_page_id TEXT NOT NULL,
    source_block_id TEXT NOT NULL,
    target_page_id TEXT NOT NULL,
    snippet TEXT NOT NULL,
    PRIMARY KEY (source_block_id, target_page_id)
);
CREATE INDEX IF NOT EXISTS idx_page_links_target ON page_links(target_page_id);

CREATE TABLE IF NOT EXISTS sync_oplog (
    local_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id TEXT NOT NULL UNIQUE,
    server_seq INTEGER,
    workspace_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op_kind TEXT NOT NULL,
    hlc_sortable TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    synced INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_sync_oplog_unsynced ON sync_oplog(synced, local_seq);

CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_conflicts (
    id TEXT PRIMARY KEY,
    resolved_at TEXT NOT NULL,
    data_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sync_conflicts_time ON sync_conflicts(resolved_at DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS search_index USING fts5(
    entity_key UNINDEXED,
    entity_type UNINDEXED,
    workspace_id UNINDEXED,
    page_id UNINDEXED,
    block_id UNINDEXED,
    title,
    body,
    tokenize = 'unicode61'
);
"#;

pub fn run_migrations(conn: &Connection) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_millis(5000))
        .map_err(|e| NotraError::Storage(format!("SQLite busy_timeout failed: {e}")))?;
    conn.execute_batch(SCHEMA_V1)
        .map_err(|e| NotraError::Storage(format!("SQLite migration failed: {e}")))?;
    Ok(())
}
