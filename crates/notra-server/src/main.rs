use clap::Parser;
use notra_core::NotraEngine;
use notra_server::{build_router, AppState};
use notra_storage_sqlite::SqliteStore;
use notra_sync_neon::NeonTransportMode;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "notra-server", about = "Notra Offline-First + Neon DB Sync Server")]
struct Args {
    /// Port to bind HTTP & WebSocket server
    #[arg(long, env = "NOTRA_PORT", default_value_t = 3030)]
    port: u16,

    /// Host interface to bind
    #[arg(long, env = "NOTRA_HOST", default_value = "127.0.0.1")]
    host: String,

    /// Fall back to an OS-assigned ephemeral port if the requested port is in use
    #[arg(long, env = "NOTRA_FALLBACK_RANDOM_PORT", default_value_t = false)]
    fallback_random_port: bool,

    /// Local SQLite database path
    #[arg(long, env = "NOTRA_DB_PATH", default_value = "./data/notra.db")]
    db_path: PathBuf,

    /// Optional Neon DB PostgreSQL connection string
    #[arg(long, env = "NEON_DATABASE_URL")]
    neon_url: Option<String>,

    /// Neon transport mode: postgres_wire or neon_http_sql
    #[arg(long, env = "NEON_TRANSPORT_MODE", default_value = "postgres_wire")]
    neon_mode: String,

    /// Path to static web frontend directory
    #[arg(long, env = "NOTRA_WEB_DIR")]
    web_dir: Option<PathBuf>,

    /// Optional explicit device ID
    #[arg(long, env = "NOTRA_DEVICE_ID")]
    device_id: Option<String>,

    /// Auto-sync interval in seconds (0 disables background polling)
    #[arg(long, env = "NOTRA_SYNC_INTERVAL_SECS", default_value_t = 15)]
    sync_interval_secs: u64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let store = Arc::new(SqliteStore::open(&args.db_path)?);
    let engine = Arc::new(NotraEngine::new(store, None, args.device_id).await?);

    // Seed starter workspace on fresh database
    let ws = engine.ensure_seeded().await?;
    tracing::info!(
        "Loaded workspace '{}' (device: {}, db: {})",
        ws.name,
        engine.device_id(),
        args.db_path.display()
    );

    let state = Arc::new(AppState::new(engine.clone()));

    if let Some(url) = args.neon_url {
        let mode = match args.neon_mode.as_str() {
            "neon_http_sql" | "http" => NeonTransportMode::NeonHttpSql,
            _ => NeonTransportMode::PostgresWire,
        };
        match state.configure_neon(Some(url), mode, true).await {
            Ok(cfg) => {
                tracing::info!(
                    "Configured Neon cloud sync ({:?}) -> host={:?} db={:?}",
                    cfg.mode,
                    cfg.host,
                    cfg.database
                );
            }
            Err(e) => tracing::warn!("Failed to configure NEON_DATABASE_URL: {e}"),
        }
    } else {
        state.restore_persisted_neon().await;
    }

    // Background auto-sync loop when online + Neon configured
    if args.sync_interval_secs > 0 {
        let bg_engine = engine.clone();
        let interval = args.sync_interval_secs;
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval));
            loop {
                ticker.tick().await;
                if bg_engine.is_offline_mode() {
                    continue;
                }
                if let Ok(st) = bg_engine.sync_status().await {
                    if st.cloud_configured {
                        if let Err(e) = bg_engine.sync_now().await {
                            tracing::debug!("Background Neon sync skipped/error: {e}");
                        }
                    }
                }
            }
        });
    }

    // Auto-discover web directory
    let web_dir = args.web_dir.or_else(|| {
        let mut candidates = vec![PathBuf::from("./web")];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                candidates.push(exe_dir.join("../Resources/web"));
                candidates.push(exe_dir.join("web"));
            }
        }
        candidates.into_iter().find(|p| p.join("index.html").exists())
    });

    if let Some(ref d) = web_dir {
        tracing::info!("Serving Web UI from {}", d.display());
    } else {
        tracing::warn!("No web directory found; running in API-only mode");
    }

    let app = build_router(state, web_dir);
    let addr: SocketAddr = format!("{}:{}", args.host, args.port).parse()?;
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) if args.fallback_random_port && e.kind() == std::io::ErrorKind::AddrInUse => {
            let fallback_addr: SocketAddr = format!("{}:0", args.host).parse()?;
            tokio::net::TcpListener::bind(fallback_addr).await?
        }
        Err(e) => return Err(e.into()),
    };
    let actual_addr = listener.local_addr()?;
    let shutdown = shutdown_signal();
    tracing::info!("Notra server listening on http://{actual_addr}");
    println!("NOTRA_READY_URL=http://{actual_addr}");
    let _ = std::io::stdout().flush();

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

fn shutdown_signal() -> impl std::future::Future<Output = ()> + Send {
    #[cfg(unix)]
    let sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();

    async move {
        let ctrl_c = async {
            let _ = tokio::signal::ctrl_c().await;
        };

        #[cfg(unix)]
        let terminate = async move {
            match sigterm {
                Some(mut sig) => {
                    sig.recv().await;
                }
                None => std::future::pending::<()>().await,
            }
        };

        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();

        tokio::select! {
            _ = ctrl_c => {},
            _ = terminate => {},
        }
    }
}
