use notra_core::{NotraEngine, Result};
use notra_sync_neon::{build_neon_transport, NeonConfig, NeonTransportMode};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

pub const META_NEON_URL: &str = "neon_database_url";
pub const META_NEON_MODE: &str = "neon_transport_mode";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaskedNeonConfig {
    pub configured: bool,
    pub host: Option<String>,
    pub database: Option<String>,
    pub use_tls: bool,
    pub is_neon_host: bool,
    pub mode: NeonTransportMode,
}

impl Default for MaskedNeonConfig {
    fn default() -> Self {
        Self {
            configured: false,
            host: None,
            database: None,
            use_tls: true,
            is_neon_host: false,
            mode: NeonTransportMode::PostgresWire,
        }
    }
}

pub struct AppState {
    pub engine: Arc<NotraEngine>,
    pub neon_meta: RwLock<MaskedNeonConfig>,
}

impl AppState {
    pub fn new(engine: Arc<NotraEngine>) -> Self {
        Self {
            engine,
            neon_meta: RwLock::new(MaskedNeonConfig::default()),
        }
    }

    pub async fn configure_neon(
        &self,
        connection_string: Option<String>,
        mode: NeonTransportMode,
        persist: bool,
    ) -> Result<MaskedNeonConfig> {
        let trimmed = connection_string
            .as_deref()
            .map(str::trim)
            .unwrap_or("");

        if trimmed.is_empty() {
            self.engine.set_transport(None);
            if persist {
                let _ = self.engine.store().set_sync_meta(META_NEON_URL, "").await;
            }
            let cleared = MaskedNeonConfig::default();
            *self.neon_meta.write().unwrap() = cleared.clone();
            return Ok(cleared);
        }

        let parsed = NeonConfig::parse(trimmed, mode)?;
        let transport = build_neon_transport(trimmed, mode)?;
        self.engine.set_transport(Some(transport));

        if persist {
            let _ = self
                .engine
                .store()
                .set_sync_meta(META_NEON_URL, trimmed)
                .await;
            let mode_str = match mode {
                NeonTransportMode::PostgresWire => "postgres_wire",
                NeonTransportMode::NeonHttpSql => "neon_http_sql",
            };
            let _ = self
                .engine
                .store()
                .set_sync_meta(META_NEON_MODE, mode_str)
                .await;
        }

        let masked = MaskedNeonConfig {
            configured: true,
            host: Some(parsed.host),
            database: Some(parsed.database),
            use_tls: parsed.use_tls,
            is_neon_host: parsed.is_neon_host,
            mode,
        };
        *self.neon_meta.write().unwrap() = masked.clone();
        Ok(masked)
    }

    pub async fn restore_persisted_neon(&self) {
        if let Ok(Some(url)) = self.engine.store().get_sync_meta(META_NEON_URL).await {
            if !url.trim().is_empty() {
                let mode = match self
                    .engine
                    .store()
                    .get_sync_meta(META_NEON_MODE)
                    .await
                    .ok()
                    .flatten()
                    .as_deref()
                {
                    Some("neon_http_sql") => NeonTransportMode::NeonHttpSql,
                    _ => NeonTransportMode::PostgresWire,
                };
                if let Err(e) = self.configure_neon(Some(url), mode, false).await {
                    tracing::warn!("Failed to restore saved Neon config: {e}");
                }
            }
        }
    }
}
