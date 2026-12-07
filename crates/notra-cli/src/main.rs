use clap::{Parser, Subcommand};
use notra_core::{
    BlockContent, CreateBlockInput, CreatePageInput, NotraEngine, NotionColor, PageIcon,
    RichTextSpan,
};
use notra_storage_sqlite::SqliteStore;
use notra_sync_neon::{build_neon_transport, NeonTransportMode};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "notra", version, about = "Offline-first Notion-style note-taker in Rust with Neon DB cloud sync")]
struct Cli {
    /// Local SQLite database file
    #[arg(long, env = "NOTRA_DB_PATH", default_value = "./data/notra.db")]
    db: PathBuf,

    /// Neon PostgreSQL connection string for cloud sync
    #[arg(long, env = "NEON_DATABASE_URL")]
    neon_url: Option<String>,

    /// Neon transport mode (postgres_wire | neon_http_sql)
    #[arg(long, env = "NEON_TRANSPORT_MODE", default_value = "postgres_wire")]
    neon_mode: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize/seed a starter workspace locally
    Init,
    /// List workspaces and pages
    List,
    /// Create a new page
    NewPage {
        title: String,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        parent_id: Option<String>,
    },
    /// Append a paragraph or todo block to a page
    Append {
        page_id: String,
        text: String,
        #[arg(long)]
        todo: bool,
    },
    /// Full-text search across all notes offline (SQLite FTS5)
    Search { query: String },
    /// Export a page as Markdown
    ExportMd { page_id: String },
    /// Import a Markdown file into a new page
    ImportMd { file: PathBuf },
    /// Show offline/cloud sync status and pending ops
    Status,
    /// Synchronize local SQLite outbox with Neon DB
    Sync,
    /// Test connectivity and initialize schema on Neon DB
    NeonInit,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let store = Arc::new(SqliteStore::open(&cli.db)?);

    let transport = if let Some(url) = &cli.neon_url {
        let mode = match cli.neon_mode.as_str() {
            "neon_http_sql" | "http" => NeonTransportMode::NeonHttpSql,
            _ => NeonTransportMode::PostgresWire,
        };
        Some(build_neon_transport(url, mode)?)
    } else {
        None
    };

    let engine = NotraEngine::new(store, transport, None).await?;

    match cli.command {
        Commands::Init => {
            let ws = engine.ensure_seeded().await?;
            println!("Initialized workspace: {} ({})", ws.name, ws.id);
        }
        Commands::List => {
            let workspaces = engine.list_workspaces().await?;
            for ws in workspaces {
                println!("Workspace: {} [{}]", ws.name, ws.id);
                let pages = engine.list_pages(&ws.id, false).await?;
                for p in pages {
                    let star = if p.is_favorite { "★ " } else { "  " };
                    let emoji = match &p.icon {
                        Some(PageIcon::Emoji { emoji }) => format!("{emoji} "),
                        _ => String::new(),
                    };
                    println!("  {star}{emoji}{}  ({})", p.title, p.id);
                }
            }
        }
        Commands::NewPage {
            title,
            icon,
            parent_id,
        } => {
            let ws = engine.ensure_seeded().await?;
            let page = engine
                .create_page(CreatePageInput {
                    workspace_id: ws.id,
                    parent_id,
                    title,
                    icon: icon.map(|emoji| PageIcon::Emoji { emoji }),
                    cover: None,
                    initial_blocks: None,
                })
                .await?;
            println!("Created page '{}' ({})", page.title, page.id);
        }
        Commands::Append {
            page_id,
            text,
            todo,
        } => {
            let content = if todo {
                BlockContent::Todo {
                    rich_text: vec![RichTextSpan::plain(text)],
                    checked: false,
                    color: NotionColor::Default,
                }
            } else {
                BlockContent::Paragraph {
                    rich_text: vec![RichTextSpan::plain(text)],
                    color: NotionColor::Default,
                }
            };
            let b = engine
                .create_block(CreateBlockInput {
                    page_id,
                    parent_block_id: None,
                    after_block_id: None,
                    before_block_id: None,
                    content,
                })
                .await?;
            println!("Added block {}", b.id);
        }
        Commands::Search { query } => {
            let ws = engine.ensure_seeded().await?;
            let hits = engine.search(&ws.id, &query, 20).await?;
            if hits.is_empty() {
                println!("No results for '{query}'");
            } else {
                for h in hits {
                    println!("- [{}] {} ({}) :: {}", h.page_id, h.title, h.score, h.snippet);
                }
            }
        }
        Commands::ExportMd { page_id } => {
            let md = engine.export_page_markdown(&page_id).await?;
            println!("{md}");
        }
        Commands::ImportMd { file } => {
            let ws = engine.ensure_seeded().await?;
            let md = std::fs::read_to_string(&file)?;
            let fallback = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Page")
                .to_string();
            let page = engine
                .import_markdown(&ws.id, None, fallback, &md)
                .await?;
            println!("Imported '{}' ({})", page.title, page.id);
        }
        Commands::Status => {
            let status = engine.sync_status().await?;
            println!("{}", serde_json::to_string_pretty(&status)?);
        }
        Commands::Sync => {
            let report = engine.sync_now().await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::NeonInit => {
            let info = engine.test_cloud_connection().await?;
            println!("{info}");
            let report = engine.sync_now().await?;
            println!(
                "Neon schema verified and synced: pushed={} pulled={} seq={}",
                report.pushed_ops, report.pulled_ops, report.new_server_seq
            );
        }
    }

    Ok(())
}
