pub mod config;
pub mod http_transport;
pub mod memory_transport;
pub mod postgres_transport;
pub mod schema;

pub use config::{NeonConfig, NeonTransportMode};
pub use http_transport::NeonHttpTransport;
pub use memory_transport::InMemoryCloudTransport;
pub use postgres_transport::NeonPostgresTransport;

use notra_core::{CloudSyncTransport, Result};
use std::sync::Arc;

/// Factory helper to construct the requested Neon transport from a connection string.
pub fn build_neon_transport(
    connection_string: &str,
    mode: NeonTransportMode,
) -> Result<Arc<dyn CloudSyncTransport>> {
    let cfg = NeonConfig::parse(connection_string, mode)?;
    match mode {
        NeonTransportMode::PostgresWire => Ok(Arc::new(NeonPostgresTransport::new(cfg))),
        NeonTransportMode::NeonHttpSql => Ok(Arc::new(NeonHttpTransport::new(cfg)?)),
    }
}
