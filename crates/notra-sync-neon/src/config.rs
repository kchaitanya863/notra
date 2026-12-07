use notra_core::{NotraError, Result};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NeonTransportMode {
    /// Standard PostgreSQL wire protocol over TLS+SNI (works with Neon direct, Neon -pooler, and local Postgres).
    #[default]
    PostgresWire,
    /// Neon Serverless HTTP SQL API (`POST https://<host>/sql`), ideal for firewalls, mobile, and serverless cold starts.
    NeonHttpSql,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeonConfig {
    pub raw_connection_string: String,
    pub sanitized_pg_url: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub use_tls: bool,
    pub is_neon_host: bool,
    pub http_sql_endpoint: String,
    pub mode: NeonTransportMode,
}

impl NeonConfig {
    /// Parses a Neon DB or PostgreSQL connection string.
    ///
    /// Automatically handles:
    /// - `postgres://` and `postgresql://` schemes
    /// - Neon's `channel_binding=require` query param (sanitized for `tokio-postgres`)
    /// - Auto-TLS for `*.neon.tech` hosts even if `sslmode` is omitted
    /// - `sslmode=disable` for local PostgreSQL instances
    /// - Computing the Neon HTTP SQL endpoint (`https://<host>/sql`)
    pub fn parse(connection_string: &str, mode: NeonTransportMode) -> Result<Self> {
        let trimmed = connection_string.trim();
        if trimmed.is_empty() {
            return Err(NotraError::InvalidInput(
                "Neon connection string cannot be empty".into(),
            ));
        }

        let normalized = if let Some(rest) = trimmed.strip_prefix("postgresql://") {
            format!("postgres://{rest}")
        } else if trimmed.starts_with("postgres://") {
            trimmed.to_string()
        } else {
            return Err(NotraError::InvalidInput(
                "Connection string must start with postgres:// or postgresql://".into(),
            ));
        };

        let mut parsed = Url::parse(&normalized)
            .map_err(|e| NotraError::InvalidInput(format!("Invalid Postgres URL: {e}")))?;

        let host = parsed
            .host_str()
            .ok_or_else(|| NotraError::InvalidInput("Missing host in connection string".into()))?
            .to_string();
        let port = parsed.port().unwrap_or(5432);
        let database = parsed.path().trim_start_matches('/').to_string();
        let database = if database.is_empty() {
            "neondb".to_string()
        } else {
            database
        };

        let is_neon_host = host.ends_with(".neon.tech") || host.contains(".neon.");

        let mut sslmode: Option<String> = None;
        let mut kept_pairs: Vec<(String, String)> = Vec::new();
        for (k, v) in parsed.query_pairs() {
            let k_lower = k.to_lowercase();
            if k_lower == "sslmode" {
                sslmode = Some(v.to_lowercase());
                kept_pairs.push((k.into_owned(), v.into_owned()));
            } else if k_lower == "channel_binding" {
                // Neon dashboard URLs include `channel_binding=require`, which tokio-postgres
                // does not parse in its URI parser. Strip it for wire protocol while preserving
                // it in `raw_connection_string` for Neon HTTP SQL.
                continue;
            } else {
                kept_pairs.push((k.into_owned(), v.into_owned()));
            }
        }

        let use_tls = match sslmode.as_deref() {
            Some("disable") => false,
            Some("require") | Some("verify-ca") | Some("verify-full") | Some("prefer") => true,
            _ => is_neon_host,
        };

        if kept_pairs.is_empty() {
            parsed.set_query(None);
        } else {
            let qs: String = kept_pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");
            parsed.set_query(Some(&qs));
        }

        let http_sql_endpoint = format!("https://{host}/sql");

        Ok(Self {
            raw_connection_string: trimmed.to_string(),
            sanitized_pg_url: parsed.to_string(),
            host,
            port,
            database,
            use_tls,
            is_neon_host,
            http_sql_endpoint,
            mode,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_neon_pooler_url_with_channel_binding() {
        let url = "postgresql://neondb_owner:secret@ep-cool-leaf-a51234-pooler.us-east-2.aws.neon.tech/neondb?sslmode=require&channel_binding=require";
        let cfg = NeonConfig::parse(url, NeonTransportMode::PostgresWire).unwrap();
        assert!(cfg.is_neon_host);
        assert!(cfg.use_tls);
        assert_eq!(cfg.database, "neondb");
        assert!(!cfg.sanitized_pg_url.contains("channel_binding"));
        assert_eq!(
            cfg.http_sql_endpoint,
            "https://ep-cool-leaf-a51234-pooler.us-east-2.aws.neon.tech/sql"
        );
    }

    #[test]
    fn parses_local_postgres_without_tls() {
        let url = "postgres://postgres:postgres@127.0.0.1:5432/notra?sslmode=disable";
        let cfg = NeonConfig::parse(url, NeonTransportMode::PostgresWire).unwrap();
        assert!(!cfg.is_neon_host);
        assert!(!cfg.use_tls);
        assert_eq!(cfg.port, 5432);
    }
}
