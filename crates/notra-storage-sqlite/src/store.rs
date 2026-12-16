use crate::migrations::run_migrations;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use notra_core::{
    BacklinkInfo, BlobMeta, Block, Comment, Database, DatabaseRow, EntityType, Hlc, LocalStore,
    NotraError, OpKind, Page, PageSnapshot, Result, SearchHit, SyncConflict, SyncOp, Workspace,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Offline-first SQLite + FTS5 implementation of `notra_core::LocalStore`.
///
/// Works seamlessly on Linux, macOS, Windows, iOS, and Android using bundled SQLite3.
pub struct SqliteStore {
    pub(crate) conn: Arc<Mutex<Connection>>,
    pub(crate) path: Option<std::path::PathBuf>,
}

impl SqliteStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| NotraError::Storage(format!("Failed to create db dir: {e}")))?;
            }
        }
        let conn = Connection::open(&path)
            .map_err(|e| NotraError::Storage(format!("Failed to open SQLite: {e}")))?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(map_err)?;
        let existing: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='pages')",
                [],
                |row| row.get(0),
            )
            .map_err(map_err)?;
        if version < 2 && existing {
            let recovery = path
                .as_ref()
                .with_extension(format!("pre-offline-{}.db", uuid::Uuid::new_v4()));
            conn.backup(rusqlite::DatabaseName::Main, &recovery, None)
                .map_err(map_err)?;
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&recovery)
                .and_then(|file| file.sync_all())
                .map_err(|e| {
                    NotraError::Storage(format!("Cannot preserve pre-migration backup: {e}"))
                })?;
        }
        run_migrations(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: Some(path.as_ref().to_path_buf()),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| NotraError::Storage(format!("Failed to open in-memory SQLite: {e}")))?;
        run_migrations(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: None,
        })
    }

    pub(crate) fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| NotraError::Storage("SQLite connection mutex poisoned".into()))
    }
}

pub(crate) fn map_err(e: rusqlite::Error) -> NotraError {
    NotraError::Storage(e.to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn upsert_search_entry(
    conn: &Connection,
    entity_key: &str,
    entity_type: &str,
    workspace_id: &str,
    page_id: &str,
    block_id: &str,
    title: &str,
    body: &str,
    deleted: bool,
) -> Result<()> {
    conn.execute(
        "DELETE FROM search_index WHERE entity_key = ?1",
        params![entity_key],
    )
    .map_err(map_err)?;
    if !deleted && (!title.trim().is_empty() || !body.trim().is_empty()) {
        conn.execute(
            "INSERT INTO search_index (entity_key, entity_type, workspace_id, page_id, block_id, title, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![entity_key, entity_type, workspace_id, page_id, block_id, title, body],
        )
        .map_err(map_err)?;
    }
    Ok(())
}

#[async_trait]
impl LocalStore for SqliteStore {
    fn begin_transaction(&self) -> Result<Box<dyn notra_core::LocalTransaction>> {
        self.start_transaction()
    }

    fn local_command(&self, command: notra_core::LocalCommand) -> Result<serde_json::Value> {
        self.run_local_command(command)
    }

    fn export_backup(&self) -> Result<Vec<u8>> {
        self.create_backup()
    }

    fn restore_backup(&self, bytes: &[u8]) -> Result<String> {
        self.import_backup(bytes)
    }
    async fn upsert_workspace(&self, ws: &Workspace) -> Result<()> {
        let conn = self.lock()?;
        let data_json = serde_json::to_string(ws)?;
        conn.execute(
            "INSERT INTO workspaces (id, name, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                ws.id,
                ws.name,
                ws.deleted_at.map(|d| d.to_rfc3339()),
                ws.updated_hlc.to_sortable_string(),
                data_json
            ],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_workspace(&self, id: &str) -> Result<Option<Workspace>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM workspaces WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM workspaces ORDER BY name ASC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn upsert_page(&self, page: &Page) -> Result<()> {
        let mut connection = self.lock()?;
        let conn = connection.savepoint().map_err(map_err)?;
        let data_json = serde_json::to_string(page)?;
        conn.execute(
            "INSERT INTO pages (id, workspace_id, parent_id, database_id, title, position, is_favorite, is_template, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                parent_id = excluded.parent_id,
                database_id = excluded.database_id,
                title = excluded.title,
                position = excluded.position,
                is_favorite = excluded.is_favorite,
                is_template = excluded.is_template,
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                page.id,
                page.workspace_id,
                page.parent_id,
                page.database_id,
                page.title,
                page.position,
                if page.is_favorite { 1 } else { 0 },
                if page.is_template { 1 } else { 0 },
                page.deleted_at.map(|d| d.to_rfc3339()),
                page.updated_hlc.to_sortable_string(),
                data_json,
            ],
        )
        .map_err(map_err)?;

        upsert_search_entry(
            &conn,
            &format!("page:{}", page.id),
            "page",
            &page.workspace_id,
            &page.id,
            "",
            &page.title,
            "",
            page.deleted_at.is_some(),
        )?;
        conn.commit().map_err(map_err)
    }

    async fn get_page(&self, id: &str) -> Result<Option<Page>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM pages WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_pages(&self, workspace_id: &str, include_deleted: bool) -> Result<Vec<Page>> {
        let conn = self.lock()?;
        let sql = if include_deleted {
            "SELECT data_json FROM pages WHERE workspace_id = ?1 ORDER BY position ASC"
        } else {
            "SELECT data_json FROM pages WHERE workspace_id = ?1 AND deleted_at IS NULL ORDER BY position ASC"
        };
        let mut stmt = conn.prepare(sql).map_err(map_err)?;
        let rows = stmt
            .query_map(params![workspace_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn purge_page(&self, page_id: &str) -> Result<()> {
        let mut connection = self.lock()?;
        let conn = connection.savepoint().map_err(map_err)?;
        conn.execute(
            "DELETE FROM search_index WHERE page_id = ?1",
            params![page_id],
        )
        .map_err(map_err)?;
        conn.execute(
            "DELETE FROM page_links WHERE source_page_id = ?1 OR target_page_id = ?1",
            params![page_id],
        )
        .map_err(map_err)?;
        conn.execute("DELETE FROM blocks WHERE page_id = ?1", params![page_id])
            .map_err(map_err)?;
        conn.execute("DELETE FROM comments WHERE page_id = ?1", params![page_id])
            .map_err(map_err)?;
        conn.execute("DELETE FROM pages WHERE id = ?1", params![page_id])
            .map_err(map_err)?;
        conn.commit().map_err(map_err)
    }

    async fn upsert_block(&self, block: &Block) -> Result<()> {
        let mut connection = self.lock()?;
        let conn = connection.savepoint().map_err(map_err)?;
        let data_json = serde_json::to_string(block)?;
        let plain_text = block.content.plain_text();
        let block_type = block.content.block_type_name();
        conn.execute(
            "INSERT INTO blocks (id, workspace_id, page_id, parent_block_id, block_type, position, plain_text, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                page_id = excluded.page_id,
                parent_block_id = excluded.parent_block_id,
                block_type = excluded.block_type,
                position = excluded.position,
                plain_text = excluded.plain_text,
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                block.id,
                block.workspace_id,
                block.page_id,
                block.parent_block_id,
                block_type,
                block.position,
                plain_text,
                block.deleted_at.map(|d| d.to_rfc3339()),
                block.updated_hlc.to_sortable_string(),
                data_json,
            ],
        )
        .map_err(map_err)?;

        // Update backlinks index
        conn.execute(
            "DELETE FROM page_links WHERE source_block_id = ?1",
            params![block.id],
        )
        .map_err(map_err)?;
        if block.deleted_at.is_none() {
            for target_id in block.content.mentioned_page_ids() {
                if target_id != block.page_id {
                    let snippet: String = plain_text.chars().take(180).collect();
                    conn.execute(
                        "INSERT OR REPLACE INTO page_links (source_page_id, source_block_id, target_page_id, snippet) VALUES (?1, ?2, ?3, ?4)",
                        params![block.page_id, block.id, target_id, snippet],
                    )
                    .map_err(map_err)?;
                }
            }
        }

        // Update FTS5 index
        let page_title: String = conn
            .query_row(
                "SELECT title FROM pages WHERE id = ?1",
                params![block.page_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?
            .unwrap_or_default();

        upsert_search_entry(
            &conn,
            &format!("block:{}", block.id),
            "block",
            &block.workspace_id,
            &block.page_id,
            &block.id,
            &page_title,
            &plain_text,
            block.deleted_at.is_some(),
        )?;
        conn.commit().map_err(map_err)
    }

    async fn get_block(&self, id: &str) -> Result<Option<Block>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM blocks WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_blocks_for_page(
        &self,
        page_id: &str,
        include_deleted: bool,
    ) -> Result<Vec<Block>> {
        let conn = self.lock()?;
        let sql = if include_deleted {
            "SELECT data_json FROM blocks WHERE page_id = ?1 ORDER BY position ASC"
        } else {
            "SELECT data_json FROM blocks WHERE page_id = ?1 AND deleted_at IS NULL ORDER BY position ASC"
        };
        let mut stmt = conn.prepare(sql).map_err(map_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn list_blocks_by_parent(&self, parent_block_id: &str) -> Result<Vec<Block>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM blocks WHERE parent_block_id = ?1 AND deleted_at IS NULL ORDER BY position ASC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![parent_block_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn list_all_blocks_for_workspace(&self, workspace_id: &str) -> Result<Vec<Block>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM blocks WHERE workspace_id = ?1 AND deleted_at IS NULL ORDER BY position ASC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![workspace_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn upsert_database(&self, db: &Database) -> Result<()> {
        let conn = self.lock()?;
        let data_json = serde_json::to_string(db)?;
        conn.execute(
            "INSERT INTO databases_tbl (id, workspace_id, page_id, title, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                page_id = excluded.page_id,
                title = excluded.title,
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                db.id,
                db.workspace_id,
                db.page_id,
                db.title,
                db.deleted_at.map(|d| d.to_rfc3339()),
                db.updated_hlc.to_sortable_string(),
                data_json
            ],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_database(&self, id: &str) -> Result<Option<Database>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM databases_tbl WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_databases(&self, workspace_id: &str) -> Result<Vec<Database>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM databases_tbl WHERE workspace_id = ?1 AND deleted_at IS NULL ORDER BY title ASC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![workspace_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn upsert_database_row(&self, row: &DatabaseRow) -> Result<()> {
        let mut connection = self.lock()?;
        let conn = connection.savepoint().map_err(map_err)?;
        let data_json = serde_json::to_string(row)?;
        conn.execute(
            "INSERT INTO database_rows (id, workspace_id, database_id, page_id, position, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                position = excluded.position,
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                row.id,
                row.workspace_id,
                row.database_id,
                row.page_id,
                row.position,
                row.deleted_at.map(|d| d.to_rfc3339()),
                row.updated_hlc.to_sortable_string(),
                data_json
            ],
        )
        .map_err(map_err)?;

        let combined_text: String = row
            .properties
            .values()
            .map(|v| v.as_text())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let title_str = row
            .properties
            .get("title")
            .map(|v| v.as_text())
            .unwrap_or_default();

        upsert_search_entry(
            &conn,
            &format!("row:{}", row.id),
            "database_row",
            &row.workspace_id,
            &row.page_id,
            "",
            &title_str,
            &combined_text,
            row.deleted_at.is_some(),
        )?;
        conn.commit().map_err(map_err)
    }

    async fn get_database_row(&self, id: &str) -> Result<Option<DatabaseRow>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM database_rows WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_database_rows(
        &self,
        database_id: &str,
        include_deleted: bool,
    ) -> Result<Vec<DatabaseRow>> {
        let conn = self.lock()?;
        let sql = if include_deleted {
            "SELECT data_json FROM database_rows WHERE database_id = ?1 ORDER BY position ASC"
        } else {
            "SELECT data_json FROM database_rows WHERE database_id = ?1 AND deleted_at IS NULL ORDER BY position ASC"
        };
        let mut stmt = conn.prepare(sql).map_err(map_err)?;
        let rows = stmt
            .query_map(params![database_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn upsert_comment(&self, comment: &Comment) -> Result<()> {
        let conn = self.lock()?;
        let data_json = serde_json::to_string(comment)?;
        conn.execute(
            "INSERT INTO comments (id, workspace_id, page_id, block_id, deleted_at, updated_hlc, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                deleted_at = excluded.deleted_at,
                updated_hlc = excluded.updated_hlc,
                data_json = excluded.data_json",
            params![
                comment.id,
                comment.workspace_id,
                comment.page_id,
                comment.block_id,
                comment.deleted_at.map(|d| d.to_rfc3339()),
                comment.updated_hlc.to_sortable_string(),
                data_json
            ],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_comment(&self, id: &str) -> Result<Option<Comment>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM comments WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_comments_for_page(&self, page_id: &str) -> Result<Vec<Comment>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM comments WHERE page_id = ?1 AND deleted_at IS NULL ORDER BY updated_hlc ASC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn save_snapshot(&self, snapshot: &PageSnapshot) -> Result<()> {
        let conn = self.lock()?;
        let data_json = serde_json::to_string(snapshot)?;
        conn.execute(
            "INSERT OR REPLACE INTO snapshots (id, workspace_id, page_id, created_at, data_json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                snapshot.id,
                snapshot.workspace_id,
                snapshot.page_id,
                snapshot.created_at.to_rfc3339(),
                data_json
            ],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_snapshot(&self, id: &str) -> Result<Option<PageSnapshot>> {
        let conn = self.lock()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT data_json FROM snapshots WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    async fn list_snapshots(&self, page_id: &str) -> Result<Vec<PageSnapshot>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM snapshots WHERE page_id = ?1 ORDER BY created_at DESC")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn put_blob(&self, meta: &BlobMeta, data: &[u8]) -> Result<()> {
        let conn = self.lock()?;
        let meta_json = serde_json::to_string(meta)?;
        conn.execute(
            "INSERT OR REPLACE INTO blobs (id, workspace_id, meta_json, data) VALUES (?1, ?2, ?3, ?4)",
            params![meta.id, meta.workspace_id, meta_json, data],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_blob(&self, id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>> {
        let conn = self.lock()?;
        let row: Option<(String, Vec<u8>)> = conn
            .query_row(
                "SELECT meta_json, data FROM blobs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_err)?;
        match row {
            Some((meta_json, bytes)) => Ok(Some((serde_json::from_str(&meta_json)?, bytes))),
            None => Ok(None),
        }
    }

    async fn list_blobs(&self, workspace_id: &str) -> Result<Vec<BlobMeta>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT meta_json FROM blobs WHERE workspace_id = ?1")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![workspace_id], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn search(
        &self,
        workspace_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let conn = self.lock()?;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            // Return recent pages when query is empty
            let mut stmt = conn
                .prepare("SELECT id, title FROM pages WHERE workspace_id = ?1 AND deleted_at IS NULL ORDER BY updated_hlc DESC LIMIT ?2")
                .map_err(map_err)?;
            let rows = stmt
                .query_map(params![workspace_id, limit as i64], |r| {
                    Ok(SearchHit {
                        entity_type: EntityType::Page,
                        page_id: r.get(0)?,
                        block_id: None,
                        title: r.get(1)?,
                        snippet: String::new(),
                        score: 1.0,
                    })
                })
                .map_err(map_err)?;
            return rows
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(map_err);
        }

        // Build safe FTS5 prefix query from whitespace-separated tokens
        let fts_query: String = trimmed
            .split_whitespace()
            .filter_map(|tok| {
                let clean: String = tok
                    .chars()
                    .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                if clean.is_empty() {
                    None
                } else {
                    Some(format!("\"{clean}\"*"))
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        if fts_query.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = conn
            .prepare(
                "SELECT entity_type, page_id, block_id, title,
                        snippet(search_index, 6, '<mark>', '</mark>', '…', 24),
                        bm25(search_index, 0.0, 0.0, 0.0, 0.0, 0.0, 5.0, 1.0)
                 FROM search_index
                 WHERE workspace_id = ?1 AND search_index MATCH ?2
                 ORDER BY bm25(search_index, 0.0, 0.0, 0.0, 0.0, 0.0, 5.0, 1.0) ASC
                 LIMIT ?3",
            )
            .map_err(map_err)?;

        let rows = stmt
            .query_map(params![workspace_id, fts_query, limit as i64], |r| {
                let et_str: String = r.get(0)?;
                let entity_type = match et_str.as_str() {
                    "page" => EntityType::Page,
                    "block" => EntityType::Block,
                    "database_row" => EntityType::DatabaseRow,
                    _ => EntityType::Page,
                };
                let bid: String = r.get(2)?;
                Ok(SearchHit {
                    entity_type,
                    page_id: r.get(1)?,
                    block_id: if bid.is_empty() { None } else { Some(bid) },
                    title: r.get(3)?,
                    snippet: r.get(4)?,
                    score: r.get(5)?,
                })
            })
            .map_err(map_err)?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_err)
    }

    async fn find_backlinks(&self, page_id: &str) -> Result<Vec<BacklinkInfo>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT l.source_page_id, l.source_block_id, l.snippet, p.data_json
                 FROM page_links l
                 JOIN pages p ON p.id = l.source_page_id
                 WHERE l.target_page_id = ?1 AND p.deleted_at IS NULL",
            )
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| {
                let sp_id: String = r.get(0)?;
                let sb_id: String = r.get(1)?;
                let snippet: String = r.get(2)?;
                let p_json: String = r.get(3)?;
                Ok((sp_id, sb_id, snippet, p_json))
            })
            .map_err(map_err)?;

        let mut out = Vec::new();
        for row in rows {
            let (sp_id, sb_id, snippet, p_json) = row.map_err(map_err)?;
            if let Ok(page) = serde_json::from_str::<Page>(&p_json) {
                out.push(BacklinkInfo {
                    source_page_id: sp_id,
                    source_page_title: page.title,
                    source_page_icon: page.icon,
                    source_block_id: Some(sb_id),
                    snippet,
                });
            }
        }
        Ok(out)
    }

    async fn append_sync_op(&self, op: &SyncOp) -> Result<()> {
        let conn = self.lock()?;
        let entity_type = serde_json::to_string(&op.entity_type)?;
        let op_kind = serde_json::to_string(&op.op_kind)?;
        let payload_json = serde_json::to_string(&op.payload)?;
        conn.execute(
            "INSERT OR IGNORE INTO sync_oplog
             (op_id, server_seq, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload_json, created_at, synced)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                op.op_id,
                op.server_seq,
                op.workspace_id,
                op.device_id,
                entity_type.trim_matches('"'),
                op.entity_id,
                op_kind.trim_matches('"'),
                op.hlc.to_sortable_string(),
                payload_json,
                op.created_at.to_rfc3339(),
                if op.synced { 1 } else { 0 }
            ],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn get_unsynced_ops(&self, limit: usize) -> Result<Vec<SyncOp>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT op_id, server_seq, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload_json, created_at, synced
                 FROM sync_oplog
                 WHERE synced = 0
                 ORDER BY local_seq ASC
                 LIMIT ?1",
            )
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![limit as i64], decode_sync_op_row)
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(map_err)??);
        }
        Ok(out)
    }

    async fn mark_ops_synced(&self, acked: &[(String, i64)]) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(map_err)?;
        for (op_id, seq) in acked {
            tx.execute(
                "UPDATE sync_oplog SET synced = 1, server_seq = ?2 WHERE op_id = ?1",
                params![op_id, seq],
            )
            .map_err(map_err)?;
        }
        tx.commit().map_err(map_err)?;
        Ok(())
    }

    async fn count_unsynced_ops(&self) -> Result<usize> {
        let conn = self.lock()?;
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_oplog WHERE synced = 0",
                [],
                |r| r.get(0),
            )
            .map_err(map_err)?;
        Ok(cnt.max(0) as usize)
    }

    async fn list_recent_ops(&self, limit: usize) -> Result<Vec<SyncOp>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT op_id, server_seq, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload_json, created_at, synced
                 FROM sync_oplog
                 ORDER BY local_seq DESC
                 LIMIT ?1",
            )
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![limit as i64], decode_sync_op_row)
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(map_err)??);
        }
        Ok(out)
    }

    async fn get_sync_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT value FROM sync_meta WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_err)
    }

    async fn set_sync_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO sync_meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn record_conflict(&self, conflict: &SyncConflict) -> Result<()> {
        let conn = self.lock()?;
        let json = serde_json::to_string(conflict)?;
        conn.execute(
            "INSERT OR REPLACE INTO sync_conflicts (id, resolved_at, data_json) VALUES (?1, ?2, ?3)",
            params![conflict.id, conflict.resolved_at.to_rfc3339(), json],
        )
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_conflicts(&self, limit: usize) -> Result<Vec<SyncConflict>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM sync_conflicts ORDER BY resolved_at DESC LIMIT ?1")
            .map_err(map_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |r| r.get::<_, String>(0))
            .map_err(map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(map_err)?)?);
        }
        Ok(out)
    }

    async fn count_conflicts(&self) -> Result<usize> {
        let conn = self.lock()?;
        let cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))
            .map_err(map_err)?;
        Ok(cnt.max(0) as usize)
    }

    async fn clear_conflicts(&self) -> Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM sync_conflicts", [])
            .map_err(map_err)?;
        Ok(())
    }
}

fn decode_sync_op_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<SyncOp>> {
    let op_id: String = r.get(0)?;
    let server_seq: Option<i64> = r.get(1)?;
    let workspace_id: String = r.get(2)?;
    let device_id: String = r.get(3)?;
    let entity_type_str: String = r.get(4)?;
    let entity_id: String = r.get(5)?;
    let op_kind_str: String = r.get(6)?;
    let hlc_str: String = r.get(7)?;
    let payload_str: String = r.get(8)?;
    let created_at_str: String = r.get(9)?;
    let synced_int: i64 = r.get(10)?;

    let parse = || -> Result<SyncOp> {
        let entity_type: EntityType = serde_json::from_str(&format!("\"{entity_type_str}\""))?;
        let op_kind: OpKind = serde_json::from_str(&format!("\"{op_kind_str}\""))?;
        let hlc = Hlc::parse_sortable(&hlc_str)
            .ok_or_else(|| NotraError::Storage(format!("Corrupt HLC: {hlc_str}")))?;
        let payload: serde_json::Value = serde_json::from_str(&payload_str)?;
        let created_at = DateTime::parse_from_rfc3339(&created_at_str)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        Ok(SyncOp {
            op_id,
            server_seq,
            workspace_id,
            device_id,
            entity_type,
            entity_id,
            op_kind,
            hlc,
            payload,
            created_at,
            synced: synced_int != 0,
        })
    };
    Ok(parse())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notra_core::{
        BlockContent, CreateBlockInput, CreatePageInput, NotionColor, NotraEngine, RichTextSpan,
    };
    use std::sync::Arc;

    #[tokio::test]
    async fn sqlite_fts5_search_and_backlinks() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let engine = NotraEngine::new(store, None, Some("dev-test".into()))
            .await
            .unwrap();
        let ws = engine
            .create_workspace("Test WS".into(), None, None)
            .await
            .unwrap();
        let p_target = engine
            .create_page(CreatePageInput {
                workspace_id: ws.id.clone(),
                parent_id: None,
                title: "Neon Postgres Architecture".into(),
                icon: None,
                cover: None,
                initial_blocks: None,
            })
            .await
            .unwrap();
        let p_source = engine
            .create_page(CreatePageInput {
                workspace_id: ws.id.clone(),
                parent_id: None,
                title: "Sync Notes".into(),
                icon: None,
                cover: None,
                initial_blocks: None,
            })
            .await
            .unwrap();
        engine
            .create_block(CreateBlockInput {
                page_id: p_source.id.clone(),
                parent_block_id: None,
                after_block_id: None,
                before_block_id: None,
                content: BlockContent::Paragraph {
                    rich_text: vec![
                        RichTextSpan::plain("See detailed design in "),
                        RichTextSpan::page_mention("Neon Postgres Architecture", &p_target.id),
                    ],
                    color: NotionColor::Default,
                },
            })
            .await
            .unwrap();

        let hits = engine.search(&ws.id, "Neon", 10).await.unwrap();
        assert!(!hits.is_empty(), "expected FTS5 search hit for 'Neon'");

        let backlinks = engine.get_backlinks(&p_target.id).await.unwrap();
        assert_eq!(backlinks.len(), 1);
        assert_eq!(backlinks[0].source_page_id, p_source.id);
    }
}
