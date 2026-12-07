use crate::hlc::Hlc;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    Workspace,
    Page,
    Block,
    Database,
    DatabaseRow,
    Comment,
    Snapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Upsert,
    Delete,
    Restore,
}

/// An immutable, idempotent synchronization operation stored in the local outbox
/// and replicated to/from Neon DB's `notra_ops` log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncOp {
    /// Globally unique UUID for idempotency (`ON CONFLICT (op_id) DO NOTHING`).
    pub op_id: String,
    /// Monotonic server-assigned sequence number once persisted to Neon DB (None while local-only).
    pub server_seq: Option<i64>,
    pub workspace_id: String,
    pub device_id: String,
    pub entity_type: EntityType,
    pub entity_id: String,
    pub op_kind: OpKind,
    pub hlc: Hlc,
    /// Full serialized entity state or field patch payload.
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
    /// Whether this local op has been acknowledged by the cloud server.
    #[serde(default)]
    pub synced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConnectionState {
    Offline,
    Disconnected,
    Idle,
    Syncing,
    Synced,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatus {
    pub device_id: String,
    pub state: SyncConnectionState,
    pub offline_mode: bool,
    pub cloud_configured: bool,
    pub cloud_provider: Option<String>,
    pub last_server_seq: i64,
    pub pending_ops_count: usize,
    pub conflicts_count: usize,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

/// Audit record whenever two devices concurrently edited the exact same field
/// while offline and deterministic HLC LWW resolved the conflict.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConflict {
    pub id: String,
    pub workspace_id: String,
    pub entity_type: EntityType,
    pub entity_id: String,
    pub field_name: String,
    pub local_hlc: Hlc,
    pub remote_hlc: Hlc,
    pub local_value: serde_json::Value,
    pub remote_value: serde_json::Value,
    pub winner: String,
    pub resolved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub pushed_ops: usize,
    pub pulled_ops: usize,
    pub applied_ops: usize,
    pub conflicts_detected: usize,
    pub new_server_seq: i64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlobMeta {
    pub id: String,
    pub workspace_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub entity_type: EntityType,
    pub page_id: String,
    pub block_id: Option<String>,
    pub title: String,
    pub snippet: String,
    pub score: f64,
}

/// Real-time event emitted by NotraEngine so native UIs (SwiftUI, Compose, Tauri, WebSocket)
/// can reactively refresh without polling.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum NotraEvent {
    WorkspaceChanged { workspace_id: String },
    PageChanged { workspace_id: String, page_id: String },
    PageDeleted { workspace_id: String, page_id: String },
    BlocksChanged { workspace_id: String, page_id: String },
    DatabaseChanged { workspace_id: String, database_id: String },
    CommentsChanged { workspace_id: String, page_id: String },
    SyncStatusChanged { status: SyncStatus },
    SyncCompleted { report: SyncReport },
}

/// Knowledge graph representation of pages and links between them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub parent_id: Option<String>,
    pub is_database_row: bool,
    pub link_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub kind: String, // "hierarchy" | "mention"
}
