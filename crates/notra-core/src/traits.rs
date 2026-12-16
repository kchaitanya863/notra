use crate::error::Result;
use crate::model::{
    BacklinkInfo, BlobMeta, Block, Comment, Database, DatabaseRow, Page, PageSnapshot, SearchHit,
    SyncConflict, SyncOp, Workspace,
};
use async_trait::async_trait;

pub trait LocalTransaction: Send {
    fn commit(&mut self) -> Result<()>;
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LocalCommand {
    Status,
    History {
        workspace_id: String,
        before: Option<i64>,
        limit: Option<usize>,
    },
    Revision {
        id: i64,
    },
    RestoreRevision {
        id: i64,
    },
    DeleteRevision {
        id: i64,
    },
    ListReminders {
        workspace_id: String,
    },
    SaveReminder {
        id: Option<String>,
        workspace_id: String,
        page_id: Option<String>,
        title: String,
        due_at: String,
        repeat_minutes: Option<u32>,
    },
    DeleteReminder {
        id: String,
    },
    ListWebhooks {
        workspace_id: String,
    },
    SaveWebhook {
        id: Option<String>,
        workspace_id: String,
        url: String,
        enabled: bool,
    },
    DeleteWebhook {
        id: String,
    },
    RetryWebhook {
        id: String,
    },
}

/// Generic, platform-agnostic offline local storage trait.
///
/// Implement this for SQLite (desktop/mobile/server), IndexedDB/OPFS (WASM web),
/// or in-memory maps (testing) while reusing 100% of `NotraEngine` and `SyncEngine`.
#[async_trait]
pub trait LocalStore: Send + Sync {
    fn begin_transaction(&self) -> Result<Box<dyn LocalTransaction>>;
    fn local_command(&self, command: LocalCommand) -> Result<serde_json::Value>;
    fn export_backup(&self) -> Result<Vec<u8>>;
    fn restore_backup(&self, bytes: &[u8]) -> Result<String>;
    // --- Workspaces ---
    async fn upsert_workspace(&self, ws: &Workspace) -> Result<()>;
    async fn get_workspace(&self, id: &str) -> Result<Option<Workspace>>;
    async fn list_workspaces(&self) -> Result<Vec<Workspace>>;

    // --- Pages ---
    async fn upsert_page(&self, page: &Page) -> Result<()>;
    async fn get_page(&self, id: &str) -> Result<Option<Page>>;
    async fn list_pages(&self, workspace_id: &str, include_deleted: bool) -> Result<Vec<Page>>;
    async fn purge_page(&self, page_id: &str) -> Result<()>;

    // --- Blocks ---
    async fn upsert_block(&self, block: &Block) -> Result<()>;
    async fn get_block(&self, id: &str) -> Result<Option<Block>>;
    async fn list_blocks_for_page(
        &self,
        page_id: &str,
        include_deleted: bool,
    ) -> Result<Vec<Block>>;
    async fn list_blocks_by_parent(&self, parent_block_id: &str) -> Result<Vec<Block>>;
    async fn list_all_blocks_for_workspace(&self, workspace_id: &str) -> Result<Vec<Block>>;

    // --- Databases & Rows ---
    async fn upsert_database(&self, db: &Database) -> Result<()>;
    async fn get_database(&self, id: &str) -> Result<Option<Database>>;
    async fn list_databases(&self, workspace_id: &str) -> Result<Vec<Database>>;

    async fn upsert_database_row(&self, row: &DatabaseRow) -> Result<()>;
    async fn get_database_row(&self, id: &str) -> Result<Option<DatabaseRow>>;
    async fn list_database_rows(
        &self,
        database_id: &str,
        include_deleted: bool,
    ) -> Result<Vec<DatabaseRow>>;

    // --- Comments ---
    async fn upsert_comment(&self, comment: &Comment) -> Result<()>;
    async fn get_comment(&self, id: &str) -> Result<Option<Comment>>;
    async fn list_comments_for_page(&self, page_id: &str) -> Result<Vec<Comment>>;

    // --- Version History Snapshots ---
    async fn save_snapshot(&self, snapshot: &PageSnapshot) -> Result<()>;
    async fn get_snapshot(&self, id: &str) -> Result<Option<PageSnapshot>>;
    async fn list_snapshots(&self, page_id: &str) -> Result<Vec<PageSnapshot>>;

    // --- Blobs / Attachments ---
    async fn put_blob(&self, meta: &BlobMeta, data: &[u8]) -> Result<()>;
    async fn get_blob(&self, id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>>;
    async fn list_blobs(&self, workspace_id: &str) -> Result<Vec<BlobMeta>>;

    // --- Search & Backlinks ---
    async fn search(&self, workspace_id: &str, query: &str, limit: usize)
        -> Result<Vec<SearchHit>>;
    async fn find_backlinks(&self, page_id: &str) -> Result<Vec<BacklinkInfo>>;

    // --- Sync Outbox, Cursors & Conflict Audit ---
    async fn append_sync_op(&self, op: &SyncOp) -> Result<()>;
    async fn get_unsynced_ops(&self, limit: usize) -> Result<Vec<SyncOp>>;
    async fn mark_ops_synced(&self, acked: &[(String, i64)]) -> Result<()>;
    async fn count_unsynced_ops(&self) -> Result<usize>;
    async fn list_recent_ops(&self, limit: usize) -> Result<Vec<SyncOp>>;

    async fn get_sync_meta(&self, key: &str) -> Result<Option<String>>;
    async fn set_sync_meta(&self, key: &str, value: &str) -> Result<()>;

    async fn record_conflict(&self, conflict: &SyncConflict) -> Result<()>;
    async fn list_conflicts(&self, limit: usize) -> Result<Vec<SyncConflict>>;
    async fn count_conflicts(&self) -> Result<usize>;
    async fn clear_conflicts(&self) -> Result<()>;
}

/// Legacy extension trait retained for source compatibility.
/// No cloud transport is shipped or configured by the local-first applications.
#[async_trait]
pub trait CloudSyncTransport: Send + Sync {
    fn provider_name(&self) -> &'static str;

    /// Idempotently creates/migrates remote schema tables.
    async fn ensure_schema(&self) -> Result<()>;

    /// Verifies connectivity and returns a human-readable diagnostic string (e.g. Postgres version).
    async fn health_check(&self) -> Result<String>;

    /// Pushes local ops idempotently (`ON CONFLICT (op_id) DO NOTHING`), returning
    /// `(op_id, server_seq)` pairs assigned by the transport.
    async fn push_ops(&self, ops: &[SyncOp]) -> Result<Vec<(String, i64)>>;

    /// Pulls incremental remote ops strictly newer than `since_server_seq`.
    async fn pull_ops(
        &self,
        workspace_ids: Option<&[String]>,
        since_server_seq: i64,
        limit: usize,
    ) -> Result<Vec<SyncOp>>;

    /// Uploads a binary attachment through a legacy transport.
    async fn upload_blob(&self, meta: &BlobMeta, data: &[u8]) -> Result<()>;

    /// Downloads a blob by ID through a legacy transport.
    async fn download_blob(&self, blob_id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>>;
}
