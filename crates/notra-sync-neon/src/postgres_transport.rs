//! PostgreSQL Wire Protocol Sync Transport engineered for Neon DB
//! (supports TLS 1.2/1.3 + SNI via pure-Rust `rustls`, Neon `-pooler` endpoints,
//! automatic reconnect after Neon scale-to-zero suspension, and plain local Postgres).

use crate::config::NeonConfig;
use crate::schema::NEON_SCHEMA_STATEMENTS;
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use notra_core::{
    BlobMeta, CloudSyncTransport, EntityType, Hlc, NotraError, OpKind, Result, SyncOp,
};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio_postgres::{Client, NoTls};
use tokio_postgres_rustls::MakeRustlsConnect;

pub struct NeonPostgresTransport {
    config: NeonConfig,
    client: Mutex<Option<Arc<Client>>>,
    schema_ready: Mutex<bool>,
}

impl NeonPostgresTransport {
    pub fn new(config: NeonConfig) -> Self {
        Self {
            config,
            client: Mutex::new(None),
            schema_ready: Mutex::new(false),
        }
    }

    pub async fn connect(connection_string: &str) -> Result<Self> {
        let cfg = NeonConfig::parse(
            connection_string,
            crate::config::NeonTransportMode::PostgresWire,
        )?;
        let transport = Self::new(cfg);
        let _ = transport.get_client().await?;
        Ok(transport)
    }

    async fn get_client(&self) -> Result<Arc<Client>> {
        let mut guard = self.client.lock().await;
        if let Some(existing) = guard.as_ref() {
            if !existing.is_closed() {
                return Ok(existing.clone());
            }
        }
        let client = open_pg_connection(&self.config).await?;
        let arc = Arc::new(client);
        *guard = Some(arc.clone());
        Ok(arc)
    }
}

async fn open_pg_connection(config: &NeonConfig) -> Result<Client> {
    if config.use_tls {
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)]
        let tls_config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| NotraError::Sync(format!("TLS config error: {e}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();

        let connector = MakeRustlsConnect::new(tls_config);
        let (client, connection) = tokio_postgres::connect(&config.sanitized_pg_url, connector)
            .await
            .map_err(|e| NotraError::Sync(format!("Neon TLS Postgres connect failed: {e}")))?;

        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::warn!("Neon Postgres TLS connection closed: {e}");
            }
        });
        Ok(client)
    } else {
        let (client, connection) = tokio_postgres::connect(&config.sanitized_pg_url, NoTls)
            .await
            .map_err(|e| NotraError::Sync(format!("Postgres connect failed: {e}")))?;

        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::warn!("Postgres connection closed: {e}");
            }
        });
        Ok(client)
    }
}

#[async_trait]
impl CloudSyncTransport for NeonPostgresTransport {
    fn provider_name(&self) -> &'static str {
        if self.config.is_neon_host {
            "neon-postgres"
        } else {
            "postgres-wire"
        }
    }

    async fn ensure_schema(&self) -> Result<()> {
        let mut ready = self.schema_ready.lock().await;
        if *ready {
            return Ok(());
        }
        let client = self.get_client().await?;
        for stmt in NEON_SCHEMA_STATEMENTS {
            client
                .batch_execute(stmt)
                .await
                .map_err(|e| NotraError::Sync(format!("Neon schema migration error: {e}")))?;
        }
        *ready = true;
        Ok(())
    }

    async fn health_check(&self) -> Result<String> {
        let client = self.get_client().await?;
        let row = client
            .query_one("SELECT version(), current_database()", &[])
            .await
            .map_err(|e| NotraError::Sync(format!("Health check failed: {e}")))?;
        let ver: String = row.get(0);
        let db: String = row.get(1);
        Ok(format!("Connected to {db} ({})", ver.split(',').next().unwrap_or(&ver)))
    }

    async fn push_ops(&self, ops: &[SyncOp]) -> Result<Vec<(String, i64)>> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_schema().await?;
        let client = self.get_client().await?;
        let mut acked = Vec::with_capacity(ops.len());
        let mut touched_ws: Vec<String> = Vec::new();

        for op in ops {
            let entity_type_str = serde_json::to_string(&op.entity_type)?
                .trim_matches('"')
                .to_string();
            let op_kind_str = serde_json::to_string(&op.op_kind)?
                .trim_matches('"')
                .to_string();
            let hlc_str = op.hlc.to_sortable_string();

            // Idempotent insert into notra_ops
            let seq_opt = client
                .query_opt(
                    "INSERT INTO notra_ops
                     (op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                     ON CONFLICT (op_id) DO NOTHING
                     RETURNING server_seq",
                    &[
                        &op.op_id,
                        &op.workspace_id,
                        &op.device_id,
                        &entity_type_str,
                        &op.entity_id,
                        &op_kind_str,
                        &hlc_str,
                        &op.payload,
                        &op.created_at,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("push_ops insert failed: {e}")))?;

            let server_seq: i64 = match seq_opt {
                Some(row) => row.get(0),
                None => {
                    let existing = client
                        .query_one(
                            "SELECT server_seq FROM notra_ops WHERE op_id = $1",
                            &[&op.op_id],
                        )
                        .await
                        .map_err(|e| NotraError::Sync(format!("push_ops lookup failed: {e}")))?;
                    existing.get(0)
                }
            };

            // Materialize latest entity snapshot into SQL-queryable Neon table
            materialize_entity_pg(&client, op, &hlc_str).await?;

            acked.push((op.op_id.clone(), server_seq));
            if !touched_ws.contains(&op.workspace_id) {
                touched_ws.push(op.workspace_id.clone());
            }
        }

        // Notify live listeners (best-effort; works on direct Postgres/Neon endpoints)
        for ws_id in touched_ws {
            let _ = client
                .execute("SELECT pg_notify('notra_sync_events', $1)", &[&ws_id])
                .await;
        }

        Ok(acked)
    }

    async fn pull_ops(
        &self,
        workspace_ids: Option<&[String]>,
        since_server_seq: i64,
        limit: usize,
    ) -> Result<Vec<SyncOp>> {
        self.ensure_schema().await?;
        let client = self.get_client().await?;
        let limit_i64 = limit as i64;

        let rows = match workspace_ids {
            Some(ids) if !ids.is_empty() => {
                client
                    .query(
                        "SELECT server_seq, op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at
                         FROM notra_ops
                         WHERE server_seq > $1 AND workspace_id = ANY($2)
                         ORDER BY server_seq ASC
                         LIMIT $3",
                        &[&since_server_seq, &ids, &limit_i64],
                    )
                    .await
            }
            _ => {
                client
                    .query(
                        "SELECT server_seq, op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at
                         FROM notra_ops
                         WHERE server_seq > $1
                         ORDER BY server_seq ASC
                         LIMIT $2",
                        &[&since_server_seq, &limit_i64],
                    )
                    .await
            }
        }
        .map_err(|e| NotraError::Sync(format!("pull_ops query failed: {e}")))?;

        let mut ops = Vec::with_capacity(rows.len());
        for row in rows {
            let server_seq: i64 = row.get(0);
            let op_id: String = row.get(1);
            let workspace_id: String = row.get(2);
            let device_id: String = row.get(3);
            let entity_type_str: String = row.get(4);
            let entity_id: String = row.get(5);
            let op_kind_str: String = row.get(6);
            let hlc_str: String = row.get(7);
            let payload: serde_json::Value = row.get(8);
            let created_at: DateTime<Utc> = row.get(9);

            let entity_type: EntityType =
                serde_json::from_str(&format!("\"{entity_type_str}\""))?;
            let op_kind: OpKind = serde_json::from_str(&format!("\"{op_kind_str}\""))?;
            let hlc = Hlc::parse_sortable(&hlc_str)
                .ok_or_else(|| NotraError::Sync(format!("Invalid HLC in Neon DB: {hlc_str}")))?;

            ops.push(SyncOp {
                op_id,
                server_seq: Some(server_seq),
                workspace_id,
                device_id,
                entity_type,
                entity_id,
                op_kind,
                hlc,
                payload,
                created_at,
                synced: true,
            });
        }
        Ok(ops)
    }

    async fn upload_blob(&self, meta: &BlobMeta, data: &[u8]) -> Result<()> {
        self.ensure_schema().await?;
        let client = self.get_client().await?;
        let meta_val = serde_json::to_value(meta)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        let size_i64 = meta.size_bytes as i64;
        client
            .execute(
                "INSERT INTO notra_blobs (id, workspace_id, filename, mime_type, size_bytes, sha256, meta, data_base64)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (id) DO NOTHING",
                &[
                    &meta.id,
                    &meta.workspace_id,
                    &meta.filename,
                    &meta.mime_type,
                    &size_i64,
                    &meta.sha256,
                    &meta_val,
                    &encoded,
                ],
            )
            .await
            .map_err(|e| NotraError::Sync(format!("upload_blob failed: {e}")))?;
        Ok(())
    }

    async fn download_blob(&self, blob_id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>> {
        self.ensure_schema().await?;
        let client = self.get_client().await?;
        let row_opt = client
            .query_opt(
                "SELECT meta, data_base64 FROM notra_blobs WHERE id = $1",
                &[&blob_id],
            )
            .await
            .map_err(|e| NotraError::Sync(format!("download_blob failed: {e}")))?;
        match row_opt {
            Some(row) => {
                let meta_val: serde_json::Value = row.get(0);
                let b64: String = row.get(1);
                let meta: BlobMeta = serde_json::from_value(meta_val)?;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| NotraError::Sync(format!("Corrupt blob base64: {e}")))?;
                Ok(Some((meta, bytes)))
            }
            None => Ok(None),
        }
    }
}

async fn materialize_entity_pg(client: &Client, op: &SyncOp, hlc_str: &str) -> Result<()> {
    use notra_core::sync_engine::{
        merge_block, merge_comment, merge_database, merge_database_row, merge_page,
        merge_workspace,
    };
    use notra_core::{Block, Comment, Database, DatabaseRow, Page, Workspace};

    match op.entity_type {
        EntityType::Workspace => {
            let incoming: Workspace = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_workspaces WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select workspace failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<Workspace>(v).ok()) {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_workspace(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            client
                .execute(
                    "INSERT INTO notra_workspaces (id, name, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (id) DO UPDATE SET
                        name = EXCLUDED.name,
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.name,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize workspace failed: {e}")))?;
        }
        EntityType::Page => {
            let incoming: Page = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_pages WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select page failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<Page>(v).ok()) {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_page(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            client
                .execute(
                    "INSERT INTO notra_pages (id, workspace_id, parent_id, database_id, title, position, is_favorite, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                     ON CONFLICT (id) DO UPDATE SET
                        parent_id = EXCLUDED.parent_id,
                        database_id = EXCLUDED.database_id,
                        title = EXCLUDED.title,
                        position = EXCLUDED.position,
                        is_favorite = EXCLUDED.is_favorite,
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.workspace_id,
                        &merged.parent_id,
                        &merged.database_id,
                        &merged.title,
                        &merged.position,
                        &merged.is_favorite,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize page failed: {e}")))?;
        }
        EntityType::Block => {
            let incoming: Block = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_blocks WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select block failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<Block>(v).ok()) {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_block(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            let block_type = merged.content.block_type_name();
            client
                .execute(
                    "INSERT INTO notra_blocks (id, workspace_id, page_id, parent_block_id, block_type, position, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                     ON CONFLICT (id) DO UPDATE SET
                        page_id = EXCLUDED.page_id,
                        parent_block_id = EXCLUDED.parent_block_id,
                        block_type = EXCLUDED.block_type,
                        position = EXCLUDED.position,
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.workspace_id,
                        &merged.page_id,
                        &merged.parent_block_id,
                        &block_type,
                        &merged.position,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize block failed: {e}")))?;
        }
        EntityType::Database => {
            let incoming: Database = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_databases WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select database failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<Database>(v).ok()) {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_database(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            client
                .execute(
                    "INSERT INTO notra_databases (id, workspace_id, page_id, title, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)
                     ON CONFLICT (id) DO UPDATE SET
                        page_id = EXCLUDED.page_id,
                        title = EXCLUDED.title,
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.workspace_id,
                        &merged.page_id,
                        &merged.title,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize database failed: {e}")))?;
        }
        EntityType::DatabaseRow => {
            let incoming: DatabaseRow = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_database_rows WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select db row failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<DatabaseRow>(v).ok())
            {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_database_row(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            client
                .execute(
                    "INSERT INTO notra_database_rows (id, workspace_id, database_id, page_id, position, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (id) DO UPDATE SET
                        position = EXCLUDED.position,
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.workspace_id,
                        &merged.database_id,
                        &merged.page_id,
                        &merged.position,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize db row failed: {e}")))?;
        }
        EntityType::Comment => {
            let incoming: Comment = serde_json::from_value(op.payload.clone())?;
            let existing: Option<serde_json::Value> = client
                .query_opt(
                    "SELECT data FROM notra_comments WHERE id = $1",
                    &[&op.entity_id],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("select comment failed: {e}")))?
                .map(|r| r.get(0));
            let merged = match existing.and_then(|v| serde_json::from_value::<Comment>(v).ok()) {
                Some(cur) => {
                    let mut c = Vec::new();
                    merge_comment(&cur, &incoming, "__cloud__", None, &mut c).0
                }
                None => incoming,
            };
            let merged_val = serde_json::to_value(&merged)?;
            let merged_hlc = merged.updated_hlc.to_sortable_string();
            client
                .execute(
                    "INSERT INTO notra_comments (id, workspace_id, page_id, block_id, deleted_at, updated_hlc, data)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)
                     ON CONFLICT (id) DO UPDATE SET
                        deleted_at = EXCLUDED.deleted_at,
                        updated_hlc = EXCLUDED.updated_hlc,
                        data = EXCLUDED.data,
                        updated_at = NOW()",
                    &[
                        &merged.id,
                        &merged.workspace_id,
                        &merged.page_id,
                        &merged.block_id,
                        &merged.deleted_at,
                        &merged_hlc,
                        &merged_val,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize comment failed: {e}")))?;
        }
        EntityType::Snapshot => {
            let _ = hlc_str;
            let page_id = op
                .payload
                .get("page_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            client
                .execute(
                    "INSERT INTO notra_snapshots (id, workspace_id, page_id, created_at, data)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (id) DO NOTHING",
                    &[
                        &op.entity_id,
                        &op.workspace_id,
                        &page_id,
                        &op.created_at,
                        &op.payload,
                    ],
                )
                .await
                .map_err(|e| NotraError::Sync(format!("materialize snapshot failed: {e}")))?;
        }
    }
    Ok(())
}
