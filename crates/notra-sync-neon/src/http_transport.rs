//! Neon Serverless HTTP SQL Transport (`POST https://<neon-host>/sql`).
//!
//! Speaks Neon's official stateless SQL-over-HTTPS protocol. Ideal for:
//! - Mobile/native apps behind restrictive networks where TCP port 5432 is blocked
//! - Edge/serverless deployments without connection poolers
//! - Fast one-shot syncs against Neon scale-to-zero databases

use crate::config::NeonConfig;
use crate::schema::NEON_SCHEMA_STATEMENTS;
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use notra_core::{
    BlobMeta, CloudSyncTransport, EntityType, Hlc, NotraError, OpKind, Result, SyncOp,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

#[derive(Serialize)]
struct NeonSqlRequest<'a> {
    query: &'a str,
    params: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct NeonSqlResponse {
    #[serde(default)]
    rows: Vec<serde_json::Map<String, serde_json::Value>>,
}

pub struct NeonHttpTransport {
    config: NeonConfig,
    http: reqwest::Client,
    schema_ready: Mutex<bool>,
}

impl NeonHttpTransport {
    pub fn new(config: NeonConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .build()
            .map_err(|e| NotraError::Sync(format!("HTTP client init failed: {e}")))?;
        Ok(Self {
            config,
            http,
            schema_ready: Mutex::new(false),
        })
    }

    /// Creates a transport targeting a custom HTTP endpoint (useful for mock testing).
    pub fn with_endpoint(mut config: NeonConfig, endpoint: String) -> Result<Self> {
        config.http_sql_endpoint = endpoint;
        Self::new(config)
    }

    async fn query(
        &self,
        sql: &str,
        params: Vec<serde_json::Value>,
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
        let resp = self
            .http
            .post(&self.config.http_sql_endpoint)
            .header("Neon-Connection-String", &self.config.raw_connection_string)
            .header("Neon-Raw-Text-Output", "false")
            .json(&NeonSqlRequest { query: sql, params })
            .send()
            .await
            .map_err(|e| NotraError::Sync(format!("Neon HTTP SQL request failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(NotraError::Sync(format!(
                "Neon HTTP SQL error ({status}): {body}"
            )));
        }

        let parsed: NeonSqlResponse = resp
            .json()
            .await
            .map_err(|e| NotraError::Sync(format!("Neon HTTP SQL decode failed: {e}")))?;
        Ok(parsed.rows)
    }
}

#[async_trait]
impl CloudSyncTransport for NeonHttpTransport {
    fn provider_name(&self) -> &'static str {
        "neon-http-sql"
    }

    async fn ensure_schema(&self) -> Result<()> {
        let mut ready = self.schema_ready.lock().await;
        if *ready {
            return Ok(());
        }
        for stmt in NEON_SCHEMA_STATEMENTS {
            self.query(stmt, vec![]).await?;
        }
        *ready = true;
        Ok(())
    }

    async fn health_check(&self) -> Result<String> {
        let rows = self
            .query("SELECT version() AS ver, current_database() AS db", vec![])
            .await?;
        if let Some(r) = rows.first() {
            let db = r.get("db").and_then(|v| v.as_str()).unwrap_or("neondb");
            let ver = r.get("ver").and_then(|v| v.as_str()).unwrap_or("PostgreSQL");
            Ok(format!(
                "Neon HTTP SQL connected to {db} ({})",
                ver.split(',').next().unwrap_or(ver)
            ))
        } else {
            Ok("Neon HTTP SQL connected".into())
        }
    }

    async fn push_ops(&self, ops: &[SyncOp]) -> Result<Vec<(String, i64)>> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_schema().await?;
        let mut acked = Vec::with_capacity(ops.len());

        for op in ops {
            let entity_type_str = serde_json::to_string(&op.entity_type)?
                .trim_matches('"')
                .to_string();
            let op_kind_str = serde_json::to_string(&op.op_kind)?
                .trim_matches('"')
                .to_string();
            let hlc_str = op.hlc.to_sortable_string();
            let payload_str = serde_json::to_string(&op.payload)?;

            let rows = self
                .query(
                    "INSERT INTO notra_ops
                     (op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb, $9::timestamptz)
                     ON CONFLICT (op_id) DO NOTHING
                     RETURNING server_seq",
                    vec![
                        serde_json::json!(op.op_id),
                        serde_json::json!(op.workspace_id),
                        serde_json::json!(op.device_id),
                        serde_json::json!(entity_type_str),
                        serde_json::json!(op.entity_id),
                        serde_json::json!(op_kind_str),
                        serde_json::json!(hlc_str),
                        serde_json::json!(payload_str),
                        serde_json::json!(op.created_at.to_rfc3339()),
                    ],
                )
                .await?;

            let server_seq = if let Some(r) = rows.first() {
                parse_i64_field(r.get("server_seq"))?
            } else {
                let existing = self
                    .query(
                        "SELECT server_seq FROM notra_ops WHERE op_id = $1",
                        vec![serde_json::json!(op.op_id)],
                    )
                    .await?;
                let first = existing
                    .first()
                    .ok_or_else(|| NotraError::Sync("Missing server_seq on duplicate op".into()))?;
                parse_i64_field(first.get("server_seq"))?
            };

            // Also materialize Pages & Workspaces for SQL visibility in Neon Console
            if op.entity_type == EntityType::Page {
                let title = op
                    .payload
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Untitled");
                let position = op
                    .payload
                    .get("position")
                    .and_then(|v| v.as_str())
                    .unwrap_or("V");
                let parent_id = op
                    .payload
                    .get("parent_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let database_id = op
                    .payload
                    .get("database_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let is_favorite = op
                    .payload
                    .get("is_favorite")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let deleted_at = op
                    .payload
                    .get("deleted_at")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);

                let _ = self
                    .query(
                        "INSERT INTO notra_pages (id, workspace_id, parent_id, database_id, title, position, is_favorite, deleted_at, updated_hlc, data)
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::timestamptz, $9, $10::jsonb)
                         ON CONFLICT (id) DO UPDATE SET
                            parent_id = EXCLUDED.parent_id,
                            title = EXCLUDED.title,
                            position = EXCLUDED.position,
                            is_favorite = EXCLUDED.is_favorite,
                            deleted_at = EXCLUDED.deleted_at,
                            updated_hlc = EXCLUDED.updated_hlc,
                            data = EXCLUDED.data,
                            updated_at = NOW()
                         WHERE EXCLUDED.updated_hlc >= notra_pages.updated_hlc",
                        vec![
                            serde_json::json!(op.entity_id),
                            serde_json::json!(op.workspace_id),
                            parent_id,
                            database_id,
                            serde_json::json!(title),
                            serde_json::json!(position),
                            serde_json::json!(is_favorite),
                            deleted_at,
                            serde_json::json!(hlc_str),
                            serde_json::json!(payload_str),
                        ],
                    )
                    .await;
            }

            acked.push((op.op_id.clone(), server_seq));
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
        let rows = match workspace_ids {
            Some(ids) if !ids.is_empty() => {
                self.query(
                    "SELECT server_seq, op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at
                     FROM notra_ops
                     WHERE server_seq > $1 AND workspace_id = ANY($2::text[])
                     ORDER BY server_seq ASC
                     LIMIT $3",
                    vec![
                        serde_json::json!(since_server_seq),
                        serde_json::json!(ids),
                        serde_json::json!(limit as i64),
                    ],
                )
                .await?
            }
            _ => {
                self.query(
                    "SELECT server_seq, op_id, workspace_id, device_id, entity_type, entity_id, op_kind, hlc_sortable, payload, created_at
                     FROM notra_ops
                     WHERE server_seq > $1
                     ORDER BY server_seq ASC
                     LIMIT $2",
                    vec![
                        serde_json::json!(since_server_seq),
                        serde_json::json!(limit as i64),
                    ],
                )
                .await?
            }
        };

        let mut ops = Vec::with_capacity(rows.len());
        for r in rows {
            let server_seq = parse_i64_field(r.get("server_seq"))?;
            let str_field = |k: &str| -> Result<String> {
                r.get(k)
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .ok_or_else(|| NotraError::Sync(format!("Missing field {k} in Neon HTTP row")))
            };
            let op_id = str_field("op_id")?;
            let workspace_id = str_field("workspace_id")?;
            let device_id = str_field("device_id")?;
            let entity_type_str = str_field("entity_type")?;
            let entity_id = str_field("entity_id")?;
            let op_kind_str = str_field("op_kind")?;
            let hlc_str = str_field("hlc_sortable")?;
            let payload_val = r
                .get("payload")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let payload = match payload_val {
                serde_json::Value::String(s) => serde_json::from_str(&s)?,
                other => other,
            };
            let created_at = r
                .get("created_at")
                .and_then(|v| v.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(Utc::now);

            let entity_type: EntityType =
                serde_json::from_str(&format!("\"{entity_type_str}\""))?;
            let op_kind: OpKind = serde_json::from_str(&format!("\"{op_kind_str}\""))?;
            let hlc = Hlc::parse_sortable(&hlc_str)
                .ok_or_else(|| NotraError::Sync(format!("Invalid HLC: {hlc_str}")))?;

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
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        let meta_str = serde_json::to_string(meta)?;
        self.query(
            "INSERT INTO notra_blobs (id, workspace_id, filename, mime_type, size_bytes, sha256, meta, data_base64)
             VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8)
             ON CONFLICT (id) DO NOTHING",
            vec![
                serde_json::json!(meta.id),
                serde_json::json!(meta.workspace_id),
                serde_json::json!(meta.filename),
                serde_json::json!(meta.mime_type),
                serde_json::json!(meta.size_bytes as i64),
                serde_json::json!(meta.sha256),
                serde_json::json!(meta_str),
                serde_json::json!(encoded),
            ],
        )
        .await?;
        Ok(())
    }

    async fn download_blob(&self, blob_id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>> {
        self.ensure_schema().await?;
        let rows = self
            .query(
                "SELECT meta, data_base64 FROM notra_blobs WHERE id = $1",
                vec![serde_json::json!(blob_id)],
            )
            .await?;
        if let Some(r) = rows.first() {
            let meta_val = r.get("meta").cloned().unwrap_or(serde_json::Value::Null);
            let meta: BlobMeta = match meta_val {
                serde_json::Value::String(s) => serde_json::from_str(&s)?,
                other => serde_json::from_value(other)?,
            };
            let b64 = r
                .get("data_base64")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| NotraError::Sync(format!("Blob decode failed: {e}")))?;
            Ok(Some((meta, bytes)))
        } else {
            Ok(None)
        }
    }
}

fn parse_i64_field(val: Option<&serde_json::Value>) -> Result<i64> {
    match val {
        Some(serde_json::Value::Number(n)) => n
            .as_i64()
            .ok_or_else(|| NotraError::Sync("Expected i64 server_seq".into())),
        Some(serde_json::Value::String(s)) => s
            .parse::<i64>()
            .map_err(|e| NotraError::Sync(format!("Invalid i64 string: {e}"))),
        _ => Err(NotraError::Sync("Missing server_seq in Neon HTTP response".into())),
    }
}
