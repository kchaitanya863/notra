use notra_core::{NotraError, Result};
use rusqlite::Connection;

const SCHEMA_V1: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 5000;
PRAGMA synchronous = FULL;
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
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| NotraError::Storage(e.to_string()))?;
    let application: i64 = conn
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(|e| NotraError::Storage(e.to_string()))?;
    if version > 2 || (application != 0 && application != 0x4E545241) {
        return Err(NotraError::Storage(
            "Unsupported workspace database version or application".into(),
        ));
    }
    conn.busy_timeout(std::time::Duration::from_millis(5000))
        .map_err(|e| NotraError::Storage(format!("SQLite busy_timeout failed: {e}")))?;
    conn.execute_batch(SCHEMA_V1)
        .map_err(|e| NotraError::Storage(format!("SQLite migration failed: {e}")))?;
    if version < 2 {
        conn.execute_batch("BEGIN IMMEDIATE").map_err(storage)?;
        let migration = migrate_offline(conn);
        match migration {
            Ok(()) => conn.execute_batch("COMMIT").map_err(storage)?,
            Err(error) => {
                conn.execute_batch("ROLLBACK").map_err(storage)?;
                return Err(error);
            }
        }
    }
    Ok(())
}

fn storage(error: rusqlite::Error) -> NotraError {
    NotraError::Storage(error.to_string())
}

pub(crate) const CONTENT_TABLES: &[&str] = &[
    "workspaces",
    "pages",
    "blocks",
    "databases_tbl",
    "database_rows",
    "comments",
    "snapshots",
    "blobs",
];

fn migrate_offline(conn: &Connection) -> Result<()> {
    conn.execute_batch(r#"
        CREATE TABLE local_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace_id TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            operation TEXT NOT NULL,
            row_json TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
        );
        CREATE INDEX history_workspace ON history(workspace_id, id DESC);
        CREATE TABLE reminders (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            page_id TEXT,
            title TEXT NOT NULL,
            due_at INTEGER NOT NULL CHECK(due_at BETWEEN -62135596800 AND 253402300799),
            repeat_minutes INTEGER CHECK(repeat_minutes IS NULL OR repeat_minutes BETWEEN 1 AND 4294967295),
            generation TEXT NOT NULL,
            delivered_at INTEGER,
            lease_until INTEGER NOT NULL DEFAULT 0,
            last_error TEXT
        );
        CREATE INDEX reminders_due ON reminders(due_at, delivered_at);
        CREATE TABLE reminder_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            reminder_id TEXT NOT NULL,
            due_at INTEGER NOT NULL,
            sent_at INTEGER NOT NULL,
            missed INTEGER NOT NULL
        );
        CREATE TABLE webhooks (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            url TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE webhook_deliveries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            webhook_id TEXT NOT NULL,
            event_id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            next_attempt_at INTEGER NOT NULL DEFAULT 0,
            delivered_at INTEGER,
            last_error TEXT,
            UNIQUE(webhook_id, event_id)
        );
        CREATE INDEX webhook_due ON webhook_deliveries(delivered_at, next_attempt_at);
        DELETE FROM sync_meta WHERE key IN ('neon_database_url','neon_transport_mode');
        PRAGMA application_id = 0x4E545241;
        PRAGMA user_version = 2;
    "#).map_err(storage)?;
    conn.execute(
        "INSERT INTO local_meta VALUES ('instance_id', ?1)",
        [uuid::Uuid::new_v4().to_string()],
    )
    .map_err(storage)?;
    for table in CONTENT_TABLES {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info(\"{table}\")"))
            .map_err(storage)?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(storage)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(storage)?;
        let row_object = |prefix: &str| {
            columns
                .iter()
                .map(|column| {
                    if column == "data" {
                        format!("'data_hex',hex({prefix}\"data\")")
                    } else {
                        format!("'{column}',{prefix}\"{column}\"")
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let workspace_column = if *table == "workspaces" {
            "id"
        } else {
            "workspace_id"
        };
        conn.execute_batch(&format!(
            "INSERT INTO history(workspace_id,entity_type,entity_id,operation,row_json)
             SELECT \"{workspace_column}\",'{table}',id,'baseline',json_object({}) FROM \"{table}\";",
            row_object("")
        )).map_err(storage)?;
        for (event, source, condition) in [
            ("INSERT", "NEW.", String::new()),
            (
                "UPDATE",
                "NEW.",
                format!(
                    " WHEN {} != {}",
                    row_json(&row_object, "OLD."),
                    row_json(&row_object, "NEW.")
                ),
            ),
            ("DELETE", "OLD.", String::new()),
        ] {
            let operation = event.to_lowercase();
            conn.execute_batch(&format!(r#"
                CREATE TRIGGER "history_{table}_{operation}" AFTER {event} ON "{table}"{condition}
                BEGIN
                    INSERT INTO history(workspace_id,entity_type,entity_id,operation,row_json)
                    VALUES ({source}"{workspace_column}",'{table}',{source}id,'{operation}',json_object({row}));
                    INSERT INTO webhook_deliveries(webhook_id,event_id,payload_json)
                    SELECT id, (SELECT value FROM local_meta WHERE key='instance_id') || ':' || (SELECT MAX(id) FROM history),
                        json_object('version',1,'event_id',(SELECT value FROM local_meta WHERE key='instance_id') || ':' || (SELECT MAX(id) FROM history),
                          'workspace_id',{source}"{workspace_column}",'entity_type','{table}',
                          'entity_id',{source}id,'operation','{operation}')
                    FROM webhooks WHERE enabled=1 AND workspace_id={source}"{workspace_column}";
                END;
            "#, row=row_object(source))).map_err(storage)?;
        }
    }
    Ok(())
}

fn row_json(row_object: &impl Fn(&str) -> String, prefix: &str) -> String {
    format!("json_object({})", row_object(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStore;
    use notra_core::{dispatch_command, LocalCommand, LocalStore, NotraCommand, NotraEngine};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn legacy_database_migration_preserves_all_content_and_creates_a_safety_copy() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.db");
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(SCHEMA_V1).unwrap();
        let old = Arc::new(SqliteStore {
            conn: Arc::new(Mutex::new(connection)),
            path: Some(path.clone()),
        });
        let engine = NotraEngine::new(old.clone(), None, None).await.unwrap();
        let seeded = dispatch_command(&engine, NotraCommand::EnsureSeeded).await;
        assert!(seeded.ok);
        let workspace: notra_core::Workspace =
            serde_json::from_value(seeded.data.unwrap()).unwrap();
        let blob = engine
            .put_blob(
                &workspace.id,
                "offline.bin".into(),
                "application/octet-stream".into(),
                vec![1, 0, 255],
            )
            .await
            .unwrap();
        old.set_sync_meta("neon_database_url", "obsolete-test-setting")
            .await
            .unwrap();
        let counts: Vec<i64> = CONTENT_TABLES
            .iter()
            .map(|table| {
                old.lock()
                    .unwrap()
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                    .unwrap()
            })
            .collect();
        assert!(counts.iter().all(|count| *count > 0));
        drop(engine);
        drop(old);
        let upgraded = SqliteStore::open(&path).unwrap();
        assert_eq!(
            upgraded.get_blob(&blob.id).await.unwrap().unwrap().1,
            vec![1, 0, 255]
        );
        assert!(upgraded
            .get_sync_meta("neon_database_url")
            .await
            .unwrap()
            .is_none());
        for (table, count) in CONTENT_TABLES.iter().zip(counts) {
            let retained: i64 = upgraded
                .lock()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM history WHERE entity_type=?1 AND operation='baseline'",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(retained, count);
        }
        let instance = upgraded.local_command(LocalCommand::Status).unwrap()["instance_id"].clone();
        drop(upgraded);
        assert_eq!(
            SqliteStore::open(&path)
                .unwrap()
                .local_command(LocalCommand::Status)
                .unwrap()["instance_id"],
            instance
        );
        let copies: Vec<_> = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|file| file.to_string_lossy().contains(".pre-offline-"))
            .collect();
        assert_eq!(copies.len(), 1);
        let original = Connection::open(&copies[0]).unwrap();
        assert_eq!(
            original
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn failed_legacy_migration_rolls_back_schema_and_version_changes() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE workspaces (unexpected TEXT);")
            .unwrap();

        assert!(run_migrations(&connection).is_err());
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let created: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='local_meta')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!created);
    }
}
