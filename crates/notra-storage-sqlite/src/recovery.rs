use crate::migrations::{run_migrations, CONTENT_TABLES};
use crate::store::{map_err, upsert_search_entry, SqliteStore};
use chrono::DateTime;
use notra_core::{Block, DatabaseRow, LocalCommand, LocalTransaction, NotraError, Result};
use rusqlite::{backup::Backup, params, types::Value as SqlValue, Connection, DatabaseName};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

struct Transaction {
    conn: Arc<Mutex<Connection>>,
    committed: bool,
}

impl LocalTransaction for Transaction {
    fn commit(&mut self) -> Result<()> {
        self.conn
            .lock()
            .map_err(|_| error("SQLite lock poisoned"))?
            .execute_batch("RELEASE notra_command")
            .map_err(map_err)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if !self.committed {
            match self.conn.lock() {
                Ok(conn) => {
                    if let Err(error) =
                        conn.execute_batch("ROLLBACK TO notra_command; RELEASE notra_command")
                    {
                        tracing::error!("Workspace transaction rollback failed: {error}");
                    }
                }
                Err(error) => tracing::error!("Workspace transaction lock poisoned: {error}"),
            }
        }
    }
}

fn error(message: impl Into<String>) -> NotraError {
    NotraError::Storage(message.into())
}

pub fn webhook_secret(id: &str) -> Result<String> {
    require_system_keyring()?;
    keyring::Entry::new("notra.webhook", id)
        .map_err(|e| error(e.to_string()))?
        .get_password()
        .map_err(|e| error(format!("Cannot read webhook signing key: {e}")))
}

fn require_system_keyring() -> Result<()> {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        Ok(())
    } else {
        Err(error(
            "Webhook signing requires the Windows or macOS credential-store adapter",
        ))
    }
}

impl SqliteStore {
    pub(crate) fn start_transaction(&self) -> Result<Box<dyn LocalTransaction>> {
        self.lock()?
            .execute_batch("SAVEPOINT notra_command")
            .map_err(map_err)?;
        Ok(Box::new(Transaction {
            conn: self.conn.clone(),
            committed: false,
        }))
    }

    pub(crate) fn run_local_command(&self, command: LocalCommand) -> Result<Value> {
        let mut transaction = self.start_transaction()?;
        let conn = self.lock()?;
        let result = match command {
            LocalCommand::Status => {
                let id: String = conn
                    .query_row(
                        "SELECT value FROM local_meta WHERE key='instance_id'",
                        [],
                        |r| r.get(0),
                    )
                    .map_err(map_err)?;
                let versions: i64 = conn
                    .query_row("SELECT count(*) FROM history", [], |r| r.get(0))
                    .map_err(map_err)?;
                let pages: i64 = conn
                    .query_row("PRAGMA page_count", [], |r| r.get(0))
                    .map_err(map_err)?;
                let page_size: i64 = conn
                    .query_row("PRAGMA page_size", [], |r| r.get(0))
                    .map_err(map_err)?;
                json!({"instance_id":id,"schema_version":2,"versions":versions,"size_bytes":pages*page_size,"storage":"local_sqlite"})
            }
            LocalCommand::History {
                workspace_id,
                before,
                limit,
            } => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id,entity_type,entity_id,operation,created_at FROM history
                     WHERE workspace_id=?1 AND id<?2 ORDER BY id DESC LIMIT ?3",
                    )
                    .map_err(map_err)?;
                let rows = stmt.query_map(params![workspace_id, before.unwrap_or(i64::MAX), limit.unwrap_or(50).clamp(1,200) as i64], |r| {
                    Ok(json!({"id":r.get::<_,i64>(0)?,"entity_type":r.get::<_,String>(1)?,
                        "entity_id":r.get::<_,String>(2)?,"operation":r.get::<_,String>(3)?,"created_at":r.get::<_,String>(4)?}))
                }).map_err(map_err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(map_err)?;
                json!(rows)
            }
            LocalCommand::Revision { id } => {
                let row: String = conn
                    .query_row("SELECT row_json FROM history WHERE id=?1", [id], |r| {
                        r.get(0)
                    })
                    .map_err(map_err)?;
                serde_json::from_str(&row)?
            }
            LocalCommand::DeleteRevision { id } => {
                conn.execute("DELETE FROM history WHERE id=?1", [id])
                    .map_err(map_err)?;
                json!({"deleted":true})
            }
            LocalCommand::RestoreRevision { id } => {
                let (table, row): (String, String) = conn
                    .query_row(
                        "SELECT entity_type,row_json FROM history WHERE id=?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(map_err)?;
                if !CONTENT_TABLES.contains(&table.as_str()) {
                    return Err(error("Unknown history entity"));
                }
                let row: Value = serde_json::from_str(&row)?;
                validate_revision_dependencies(&conn, &table, &row)?;
                let mut stmt = conn
                    .prepare(&format!("PRAGMA table_info(\"{table}\")"))
                    .map_err(map_err)?;
                let columns = stmt
                    .query_map([], |r| r.get::<_, String>(1))
                    .map_err(map_err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(map_err)?;
                let values = columns
                    .iter()
                    .map(|column| {
                        if column == "data" {
                            let hex = row
                                .get("data_hex")
                                .and_then(Value::as_str)
                                .ok_or_else(|| error("Missing attachment history"))?;
                            return hex::decode(hex)
                                .map(SqlValue::Blob)
                                .map_err(|e| error(e.to_string()));
                        }
                        match row
                            .get(column)
                            .ok_or_else(|| error("Incomplete revision"))?
                        {
                            Value::Null => Ok(SqlValue::Null),
                            Value::String(value) => Ok(SqlValue::Text(value.clone())),
                            Value::Number(value) => value
                                .as_i64()
                                .map(SqlValue::Integer)
                                .ok_or_else(|| error("Invalid revision number")),
                            _ => Err(error("Invalid revision data")),
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                let names = columns
                    .iter()
                    .map(|c| format!("\"{c}\""))
                    .collect::<Vec<_>>()
                    .join(",");
                let placeholders = vec!["?"; columns.len()].join(",");
                let object = columns
                    .iter()
                    .map(|column| {
                        if column == "data" {
                            "'data_hex',hex(data)".to_string()
                        } else {
                            format!("'{column}',\"{column}\"")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let workspace_column = if table == "workspaces" {
                    "id"
                } else {
                    "workspace_id"
                };
                conn.execute(&format!("INSERT INTO history(workspace_id,entity_type,entity_id,operation,row_json)
                    SELECT \"{workspace_column}\",?1,id,'before_restore',json_object({object}) FROM \"{table}\" WHERE id=?2"),
                    params![table,row["id"].as_str().ok_or_else(||error("Revision has no entity ID"))?]).map_err(map_err)?;
                conn.execute(
                    &format!(
                        "INSERT OR REPLACE INTO \"{table}\" ({names}) VALUES ({placeholders})"
                    ),
                    rusqlite::params_from_iter(values),
                )
                .map_err(map_err)?;
                rebuild_indexes(&conn)?;
                json!({"restored":true,"revision":id})
            }
            LocalCommand::ListReminders { workspace_id } => {
                let mut stmt = conn.prepare("SELECT id,page_id,title,due_at,repeat_minutes,delivered_at,last_error,
                    (SELECT MAX(sent_at) FROM reminder_log l WHERE l.reminder_id=reminders.id AND l.missed=1)
                    FROM reminders WHERE workspace_id=?1 ORDER BY due_at").map_err(map_err)?;
                let rows = stmt.query_map([workspace_id], |r| Ok(json!({
                    "id":r.get::<_,String>(0)?,"page_id":r.get::<_,Option<String>>(1)?,"title":r.get::<_,String>(2)?,
                    "due_at":r.get::<_,i64>(3)?,"repeat_minutes":r.get::<_,Option<i64>>(4)?,
                    "delivered_at":r.get::<_,Option<i64>>(5)?,"last_error":r.get::<_,Option<String>>(6)?,
                    "last_missed_at":r.get::<_,Option<i64>>(7)?
                }))).map_err(map_err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(map_err)?;
                json!(rows)
            }
            LocalCommand::SaveReminder {
                id,
                workspace_id,
                page_id,
                title,
                due_at,
                repeat_minutes,
            } => {
                require_workspace(&conn, &workspace_id)?;
                if title.trim().is_empty() || title.len() > 500 || repeat_minutes == Some(0) {
                    return Err(error(
                        "A reminder needs a title and a positive repeat interval",
                    ));
                }
                if let Some(page) = &page_id {
                    let valid: bool = conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM pages WHERE id=?1 AND workspace_id=?2)",
                            params![page, workspace_id],
                            |r| r.get(0),
                        )
                        .map_err(map_err)?;
                    if !valid {
                        return Err(error("Reminder page does not belong to this workspace"));
                    }
                }
                let due = DateTime::parse_from_rfc3339(&due_at)
                    .map_err(|e| error(e.to_string()))?
                    .timestamp();
                let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
                let changed=conn.execute("INSERT INTO reminders(id,workspace_id,page_id,title,due_at,repeat_minutes,generation) VALUES (?1,?2,?3,?4,?5,?6,?7)
                    ON CONFLICT(id) DO UPDATE SET page_id=excluded.page_id,title=excluded.title,due_at=excluded.due_at,
                    repeat_minutes=excluded.repeat_minutes,generation=excluded.generation,delivered_at=NULL,lease_until=0,last_error=NULL
                    WHERE reminders.workspace_id=excluded.workspace_id",
                    params![id,workspace_id,page_id,title,due,repeat_minutes,Uuid::new_v4().to_string()]).map_err(map_err)?;
                if changed == 0 {
                    return Err(error("Reminder belongs to another workspace"));
                }
                json!({"id":id})
            }
            LocalCommand::DeleteReminder { id } => {
                conn.execute("DELETE FROM reminders WHERE id=?1", [id])
                    .map_err(map_err)?;
                json!({"deleted":true})
            }
            LocalCommand::ListWebhooks { workspace_id } => {
                let mut stmt = conn.prepare("SELECT w.id,w.url,w.enabled,
                    (SELECT count(*) FROM webhook_deliveries d WHERE d.webhook_id=w.id AND d.delivered_at IS NULL),
                    (SELECT last_error FROM webhook_deliveries d WHERE d.webhook_id=w.id AND d.last_error IS NOT NULL ORDER BY d.id DESC LIMIT 1)
                    FROM webhooks w WHERE workspace_id=?1").map_err(map_err)?;
                let rows=stmt.query_map([workspace_id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"url":r.get::<_,String>(1)?,
                    "enabled":r.get::<_,bool>(2)?,"pending":r.get::<_,i64>(3)?,"last_error":r.get::<_,Option<String>>(4)?})))
                    .map_err(map_err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(map_err)?;
                json!(rows)
            }
            LocalCommand::SaveWebhook {
                id,
                workspace_id,
                url,
                enabled,
            } => {
                require_workspace(&conn, &workspace_id)?;
                let parsed = url::Url::parse(&url).map_err(|e| error(e.to_string()))?;
                if parsed.scheme() != "https"
                    || parsed.host_str().is_none()
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.fragment().is_some()
                {
                    return Err(error(
                        "Webhook URL must be HTTPS without credentials or a fragment",
                    ));
                }
                let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
                let mut secret = None;
                if enabled {
                    require_system_keyring()?;
                    let entry = keyring::Entry::new("notra.webhook", &id)
                        .map_err(|e| error(e.to_string()))?;
                    match entry.get_password() {
                        Ok(_) => {}
                        Err(keyring::Error::NoEntry) => {
                            let key =
                                format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
                            entry.set_password(&key).map_err(|e| {
                                error(format!("Cannot securely store webhook signing key: {e}"))
                            })?;
                            secret = Some(key);
                        }
                        Err(e) => return Err(error(format!("Cannot access webhook key: {e}"))),
                    }
                }
                let changed=conn.execute("INSERT INTO webhooks VALUES (?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET url=excluded.url,enabled=excluded.enabled WHERE webhooks.workspace_id=excluded.workspace_id",
                    params![id,workspace_id,url,enabled]).map_err(map_err)?;
                if changed == 0 {
                    return Err(error("Webhook belongs to another workspace"));
                }
                json!({"id":id,"signing_secret":secret})
            }
            LocalCommand::DeleteWebhook { id } => {
                match keyring::Entry::new("notra.webhook", &id)
                    .and_then(|entry| entry.delete_credential())
                {
                    Ok(()) | Err(keyring::Error::NoEntry) => {}
                    Err(e) => return Err(error(format!("Cannot delete webhook signing key: {e}"))),
                }
                conn.execute("DELETE FROM webhook_deliveries WHERE webhook_id=?1", [&id])
                    .map_err(map_err)?;
                conn.execute("DELETE FROM webhooks WHERE id=?1", [&id])
                    .map_err(map_err)?;
                json!({"deleted":true})
            }
            LocalCommand::RetryWebhook { id } => {
                conn.execute("UPDATE webhook_deliveries SET next_attempt_at=0,last_error=NULL WHERE webhook_id=?1 AND delivered_at IS NULL",[id]).map_err(map_err)?;
                json!({"retrying":true})
            }
        };
        drop(conn);
        transaction.commit()?;
        Ok(result)
    }

    pub(crate) fn create_backup(&self) -> Result<Vec<u8>> {
        let file = tempfile::NamedTempFile::new().map_err(|e| error(e.to_string()))?;
        self.lock()?
            .backup(DatabaseName::Main, file.path(), None)
            .map_err(map_err)?;
        {
            let copy = Connection::open(file.path()).map_err(map_err)?;
            copy.execute_batch(
                "UPDATE webhooks SET enabled=0; DELETE FROM webhook_deliveries;
                DELETE FROM sync_meta WHERE key IN ('neon_database_url','neon_transport_mode');",
            )
            .map_err(map_err)?;
        }
        std::fs::read(file.path()).map_err(|e| error(e.to_string()))
    }

    pub(crate) fn import_backup(&self, bytes: &[u8]) -> Result<String> {
        let mut staged = tempfile::NamedTempFile::new().map_err(|e| error(e.to_string()))?;
        staged.write_all(bytes).map_err(|e| error(e.to_string()))?;
        staged
            .as_file()
            .sync_all()
            .map_err(|e| error(e.to_string()))?;
        let source = Connection::open(staged.path()).map_err(map_err)?;
        let application: i64 = source
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .map_err(map_err)?;
        let version: i64 = source
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(map_err)?;
        if application != 0x4E545241 || version != 2 {
            return Err(error("This is not a supported Notra backup"));
        }
        let integrity: String = source
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(map_err)?;
        if integrity != "ok" {
            return Err(error(format!("Backup integrity check failed: {integrity}")));
        }
        let expected = Connection::open_in_memory().map_err(map_err)?;
        run_migrations(&expected)?;
        if schema(&source)? != schema(&expected)? {
            return Err(error("Backup schema does not match this Notra version"));
        }
        source
            .execute_batch("PRAGMA trusted_schema=OFF")
            .map_err(map_err)?;
        rebuild_indexes(&source)?;
        source
            .execute_batch(
                "UPDATE webhooks SET enabled=0; DELETE FROM webhook_deliveries;
            UPDATE reminders SET lease_until=0,generation=lower(hex(randomblob(16)))",
            )
            .map_err(map_err)?;
        source
            .execute(
                "UPDATE local_meta SET value=?1 WHERE key='instance_id'",
                [Uuid::new_v4().to_string()],
            )
            .map_err(map_err)?;

        let mut conn = self.lock()?;
        let directory = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let recovery = tempfile::Builder::new()
            .prefix("notra-before-restore-")
            .suffix(".notra")
            .tempfile_in(directory)
            .map_err(|e| error(e.to_string()))?;
        conn.backup(DatabaseName::Main, recovery.path(), None)
            .map_err(map_err)?;
        recovery
            .as_file()
            .sync_all()
            .map_err(|e| error(e.to_string()))?;
        let (_, recovery_path) = recovery.keep().map_err(|e| error(e.to_string()))?;
        let backup = Backup::new(&source, &mut conn).map_err(map_err)?;
        backup
            .run_to_completion(128, Duration::from_millis(10), None)
            .map_err(map_err)?;
        drop(backup);
        Ok(recovery_path.to_string_lossy().to_string())
    }
}

fn require_workspace(conn: &Connection, id: &str) -> Result<()> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id=?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(map_err)?;
    if !exists {
        return Err(error("Workspace not found"));
    }
    Ok(())
}

fn validate_revision_dependencies(conn: &Connection, table: &str, row: &Value) -> Result<()> {
    let workspace = row[if table == "workspaces" {
        "id"
    } else {
        "workspace_id"
    }]
    .as_str()
    .ok_or_else(|| error("Revision has no workspace ID"))?;
    if table != "workspaces" {
        require_workspace(conn, workspace)?;
    }
    let references: &[(&str, &str)] = match table {
        "pages" => &[("parent_id", "pages"), ("database_id", "databases_tbl")],
        "blocks" => &[("page_id", "pages"), ("parent_block_id", "blocks")],
        "databases_tbl" => &[("page_id", "pages")],
        "database_rows" => &[("database_id", "databases_tbl"), ("page_id", "pages")],
        "comments" => &[("page_id", "pages"), ("block_id", "blocks")],
        // A retained manual snapshot may intentionally reference a purged page.
        _ => &[],
    };
    for (column, parent_table) in references {
        if let Some(id) = row[*column].as_str() {
            let exists:bool=conn.query_row(&format!("SELECT EXISTS(SELECT 1 FROM \"{parent_table}\" WHERE id=?1 AND workspace_id=?2)"),
                params![id,workspace],|r|r.get(0)).map_err(map_err)?;
            if !exists {
                return Err(error(format!("Restore the missing {parent_table} revision {id} first; no content was changed")));
            }
            if matches!(*column, "parent_block_id" | "block_id") {
                let same_page: bool = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM blocks WHERE id=?1 AND page_id=?2)",
                        params![id, row["page_id"].as_str()],
                        |r| r.get(0),
                    )
                    .map_err(map_err)?;
                if !same_page {
                    return Err(error("Referenced block belongs to another page"));
                }
            }
        }
    }
    let parent_column = match table {
        "pages" => Some("parent_id"),
        "blocks" => Some("parent_block_id"),
        _ => None,
    };
    if let Some(column) = parent_column {
        let mut next = row[column].as_str().map(str::to_string);
        let mut visited = std::collections::HashSet::new();
        while let Some(parent) = next {
            if Some(parent.as_str()) == row["id"].as_str() || !visited.insert(parent.clone()) {
                return Err(error("This revision would create a parent cycle; restore or move its ancestors first"));
            }
            next = conn
                .query_row(
                    &format!("SELECT \"{column}\" FROM \"{table}\" WHERE id=?1"),
                    [parent],
                    |r| r.get(0),
                )
                .map_err(map_err)?;
        }
    }
    Ok(())
}

fn schema(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt=conn.prepare("SELECT name,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name").map_err(map_err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(map_err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(map_err)?;
    Ok(rows)
}

fn rebuild_indexes(conn: &Connection) -> Result<()> {
    conn.execute_batch("DELETE FROM search_index; DELETE FROM page_links;")
        .map_err(map_err)?;
    let pages: Vec<notra_core::Page> = models(conn, "pages")?;
    for page in &pages {
        upsert_search_entry(
            conn,
            &format!("page:{}", page.id),
            "page",
            &page.workspace_id,
            &page.id,
            "",
            &page.title,
            "",
            page.deleted_at.is_some(),
        )?;
    }
    for block in models::<Block>(conn, "blocks")? {
        let title = pages
            .iter()
            .find(|p| p.id == block.page_id)
            .map(|p| p.title.as_str())
            .unwrap_or("");
        let text = block.content.plain_text();
        upsert_search_entry(
            conn,
            &format!("block:{}", block.id),
            "block",
            &block.workspace_id,
            &block.page_id,
            &block.id,
            title,
            &text,
            block.deleted_at.is_some(),
        )?;
        if block.deleted_at.is_none() {
            for target in block.content.mentioned_page_ids() {
                if target != block.page_id {
                    conn.execute(
                        "INSERT OR REPLACE INTO page_links VALUES (?1,?2,?3,?4)",
                        params![
                            block.page_id,
                            block.id,
                            target,
                            text.chars().take(180).collect::<String>()
                        ],
                    )
                    .map_err(map_err)?;
                }
            }
        }
    }
    for row in models::<DatabaseRow>(conn, "database_rows")? {
        let body = row
            .properties
            .values()
            .map(|v| v.as_text())
            .collect::<Vec<_>>()
            .join(" ");
        let title = row
            .properties
            .get("title")
            .map(|v| v.as_text())
            .unwrap_or_default();
        upsert_search_entry(
            conn,
            &format!("row:{}", row.id),
            "database_row",
            &row.workspace_id,
            &row.page_id,
            "",
            &title,
            &body,
            row.deleted_at.is_some(),
        )?;
    }
    // Validate the remaining serialized content before it can replace the active database.
    let _: Vec<notra_core::Workspace> = models(conn, "workspaces")?;
    let _: Vec<notra_core::Database> = models(conn, "databases_tbl")?;
    let _: Vec<notra_core::Comment> = models(conn, "comments")?;
    let _: Vec<notra_core::PageSnapshot> = models(conn, "snapshots")?;
    Ok(())
}

fn models<T: serde::de::DeserializeOwned>(conn: &Connection, table: &str) -> Result<Vec<T>> {
    let mut stmt = conn
        .prepare(&format!("SELECT data_json FROM \"{table}\""))
        .map_err(map_err)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(map_err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(map_err)?;
    rows.into_iter()
        .map(|s| serde_json::from_str(&s).map_err(Into::into))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStore;
    use notra_core::{LocalStore, NotraEngine};
    use std::sync::Arc;

    #[tokio::test]
    async fn rejected_backups_leave_the_live_workspace_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("live.db");
        let store = Arc::new(SqliteStore::open(&database).unwrap());
        let engine = NotraEngine::new(store.clone(), None, None).await.unwrap();
        let workspace = engine
            .create_workspace("Retained workspace".into(), None, None)
            .await
            .unwrap();

        assert!(store.restore_backup(b"not a SQLite backup").is_err());
        let invalid = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        let invalid_connection = Connection::open(invalid.path()).unwrap();
        invalid_connection
            .execute_batch("PRAGMA application_id=0x4E545241; PRAGMA user_version=99;")
            .unwrap();
        drop(invalid_connection);
        assert!(store
            .restore_backup(&std::fs::read(invalid.path()).unwrap())
            .is_err());

        let retained = store.get_workspace(&workspace.id).await.unwrap().unwrap();
        assert_eq!(retained.name, "Retained workspace");
        let recovery_files = std::fs::read_dir(directory.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("notra-before-restore-")
            })
            .count();
        assert_eq!(recovery_files, 0);
    }

    #[tokio::test]
    async fn backup_restore_preserves_multi_megabyte_attachments() {
        let source_directory = tempfile::tempdir().unwrap();
        let source = Arc::new(SqliteStore::open_in_memory().unwrap());
        let engine = NotraEngine::new(source.clone(), None, None).await.unwrap();
        let workspace = engine
            .create_workspace("Attachment workspace".into(), None, None)
            .await
            .unwrap();
        let content = vec![0xA5; 8 * 1024 * 1024];
        let blob = engine
            .put_blob(
                &workspace.id,
                "large.bin".into(),
                "application/octet-stream".into(),
                content.clone(),
            )
            .await
            .unwrap();
        let backup = source.export_backup().unwrap();

        let restored = SqliteStore::open(source_directory.path().join("restored.db")).unwrap();
        restored.restore_backup(&backup).unwrap();
        let (_, actual) = restored.get_blob(&blob.id).await.unwrap().unwrap();
        assert_eq!(actual, content);
    }
}
