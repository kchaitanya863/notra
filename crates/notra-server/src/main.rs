use clap::Parser;
use notra_core::NotraEngine;
use notra_server::{build_router, AppState};
use notra_storage_sqlite::SqliteStore;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "notra-server", about = "Notra local-only workspace server")]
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

    /// Path to static web frontend directory
    #[arg(long, env = "NOTRA_WEB_DIR")]
    web_dir: Option<PathBuf>,

    /// Optional explicit device ID
    #[arg(long, env = "NOTRA_DEVICE_ID")]
    device_id: Option<String>,

    /// Deliver due reminders once and exit; used by the desktop's OS scheduler.
    #[arg(long)]
    reminder_worker: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    if args.host != "127.0.0.1" && args.host != "::1" {
        return Err("Notra only binds to a loopback address".into());
    }
    let store = Arc::new(SqliteStore::open(&args.db_path)?);
    if args.reminder_worker {
        notra_server::automation::deliver_reminders(&store).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let engine = Arc::new(NotraEngine::new(store, None, args.device_id).await?);

    // Seed starter workspace on fresh database
    let seeded =
        notra_core::dispatch_command(&engine, notra_core::NotraCommand::EnsureSeeded).await;
    if !seeded.ok {
        return Err(seeded
            .error
            .unwrap_or_else(|| "Workspace initialization failed".into())
            .into());
    }
    let ws: notra_core::Workspace = serde_json::from_value(
        seeded
            .data
            .ok_or("Workspace initialization returned no data")?,
    )?;
    tracing::info!(
        "Loaded workspace '{}' (device: {}, db: {})",
        ws.name,
        engine.device_id(),
        args.db_path.display()
    );

    let state = Arc::new(AppState::new(engine.clone()));
    let worker_store = Arc::new(SqliteStore::open(&args.db_path)?);
    let _worker = notra_server::automation::start_background(worker_store, engine.clone())?;

    // Auto-discover web directory
    let web_dir = args.web_dir.or_else(|| {
        let mut candidates = vec![PathBuf::from("./web")];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                candidates.push(exe_dir.join("../Resources/web"));
                candidates.push(exe_dir.join("web"));
            }
        }
        candidates
            .into_iter()
            .find(|p| p.join("index.html").exists())
    });

    if let Some(ref d) = web_dir {
        tracing::info!("Serving Web UI from {}", d.display());
    } else {
        tracing::info!("Serving embedded frontend");
    }

    let app = build_router(state, web_dir);
    let address = args.host.parse::<std::net::IpAddr>()?;
    let addr = SocketAddr::new(address, args.port);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) if args.fallback_random_port && e.kind() == std::io::ErrorKind::AddrInUse => {
            let fallback_addr = SocketAddr::new(address, 0);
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
