mod api_catalog;
mod client;
mod mcp;

use api_catalog::{call_api_command, list_api_commands};
use clap::{Parser, Subcommand};
use client::{build_block_content, parse_kv_arg, property_type_name, NotraBackend};
use notra_core::markdown::{parse_inline_markdown, parse_markdown_to_blocks};
use notra_core::{
    BacklinkInfo, Block, BlockContent, Comment, CreateBlockInput, CreatePageInput, Database,
    FilterGroup, KnowledgeGraph, NotraCommand, NotionColor, Page, PageIcon, PagePatch,
    PageSnapshot, PageTreeNode, PropertyType, QueryResult, SortRule, TemplateSpec, Workspace,
};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

const SKILL_MD: &str = include_str!("../../../skills/notra-cli/SKILL.md");

#[derive(Parser)]
#[command(
    name = "notra",
    version,
    about = "Agent-first CLI & MCP stdio server for Notra (offline-first Notion workspace + Neon DB sync)"
)]
struct Cli {
    /// Local SQLite database file (defaults to ./data/notra.db or macOS App Support)
    #[arg(long, global = true, env = "NOTRA_DB_PATH")]
    db: Option<PathBuf>,

    /// Connect to a running notra-server HTTP endpoint instead of opening SQLite directly
    #[arg(long, global = true, env = "NOTRA_SERVER_URL")]
    server: Option<String>,

    /// Shortcut for `--server http://127.0.0.1:47291` (live macOS Notra.app server)
    #[arg(long, global = true)]
    live: bool,

    /// Workspace ID or name (defaults to first/seeded workspace)
    #[arg(long, short = 'w', global = true, env = "NOTRA_WORKSPACE")]
    workspace: Option<String>,

    /// Emit compact/structured JSON to stdout for programmatic & AI agent consumption
    #[arg(long, short = 'j', global = true)]
    json: bool,

    /// Neon PostgreSQL connection string for cloud sync (local mode)
    #[arg(long, global = true, env = "NEON_DATABASE_URL")]
    neon_url: Option<String>,

    /// Neon transport mode (postgres_wire | neon_http_sql)
    #[arg(
        long,
        global = true,
        env = "NEON_TRANSPORT_MODE",
        default_value = "postgres_wire"
    )]
    neon_mode: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Manage workspaces
    #[command(visible_alias = "ws")]
    Workspace {
        #[command(subcommand)]
        action: WorkspaceCommands,
    },
    /// Read, create, search, and edit pages as Markdown or structured blocks
    #[command(visible_alias = "p")]
    Page {
        #[command(subcommand)]
        action: PageCommands,
    },
    /// Inspect, append, and delete blocks inside a page
    #[command(visible_alias = "b")]
    Block {
        #[command(subcommand)]
        action: BlockCommands,
    },
    /// Inspect schemas, query views, and mutate typed relational database rows
    Db {
        #[command(subcommand)]
        action: DbCommands,
    },
    /// List, add, resolve, or delete page/block comments
    Comment {
        #[command(subcommand)]
        action: CommentCommands,
    },
    /// List, create, or restore page version snapshots
    Snapshot {
        #[command(subcommand)]
        action: SnapshotCommands,
    },
    /// List and instantiate page templates
    Template {
        #[command(subcommand)]
        action: TemplateCommands,
    },
    /// Offline SQLite FTS5 full-text search across pages, blocks, and database rows
    Search {
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Inspect workspace knowledge graph (nodes + hierarchy/mention edges)
    Graph,
    /// Manage offline mode and Neon DB bidirectional HLC sync
    Sync {
        #[command(subcommand)]
        action: Option<SyncCommands>,
    },
    /// Discover and call any of the 49 raw NotraCommand RPC endpoints (`ntn api` style)
    Api {
        #[command(subcommand)]
        action: ApiCommands,
    },
    /// Run a Model Context Protocol (MCP) stdio server or print client configs
    Mcp {
        #[command(subcommand)]
        action: Option<McpCommands>,
    },
    /// Print the bundled SKILL.md agent guide for operating `notra`
    Skill,

    // --- Backward-compatible legacy top-level commands ---
    /// Initialize/seed a starter workspace locally
    Init,
    /// List workspaces and pages (legacy alias)
    List,
    /// Create a new page (legacy alias)
    NewPage {
        title: String,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        parent_id: Option<String>,
    },
    /// Append a paragraph or todo block to a page (legacy alias)
    Append {
        page_id: String,
        text: String,
        #[arg(long)]
        todo: bool,
    },
    /// Export a page as Markdown (legacy alias)
    ExportMd { page_id: String },
    /// Import a Markdown file into a new page (legacy alias)
    ImportMd {
        file: PathBuf,
        #[arg(long)]
        parent: Option<String>,
    },
    /// Show offline/cloud sync status and pending ops (legacy alias)
    Status,
    /// Test connectivity and initialize schema on Neon DB (legacy alias)
    NeonInit,
}

#[derive(Subcommand)]
enum WorkspaceCommands {
    /// List all workspaces
    Ls,
    /// Create a new workspace
    Create {
        name: String,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
}

#[derive(Subcommand)]
enum PageCommands {
    /// List pages in the workspace
    Ls {
        #[arg(long)]
        tree: bool,
        #[arg(long)]
        deleted: bool,
    },
    /// Print nested page hierarchy tree
    Tree,
    /// Read a page by ID or title as Markdown (default) or JSON bundle
    Get {
        page: String,
        #[arg(long, default_value = "markdown")]
        format: String,
        #[arg(long)]
        backlinks: bool,
    },
    /// Create a new page (optionally populated from Markdown)
    Create {
        title: String,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        markdown: Option<String>,
        #[arg(long)]
        markdown_file: Option<PathBuf>,
        #[arg(long)]
        markdown_stdin: bool,
    },
    /// Update page metadata (title, icon, favorite, parent)
    Update {
        page: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        favorite: Option<bool>,
        #[arg(long)]
        parent: Option<String>,
    },
    /// Edit a page's body using targeted Markdown replacement, full replace, or append
    EditMd {
        page: String,
        #[arg(long, allow_hyphen_values = true)]
        replace_old: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        replace_new: Option<String>,
        #[arg(long)]
        replace_all: bool,
        #[arg(long)]
        replace_file: Option<PathBuf>,
        #[arg(long)]
        replace_stdin: bool,
        #[arg(long, allow_hyphen_values = true)]
        append: Option<String>,
        #[arg(long)]
        append_file: Option<PathBuf>,
    },
    /// Append a paragraph or todo block to a page
    Append {
        page: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
        #[arg(long)]
        todo: bool,
    },
    /// Soft-delete a page to Trash (or permanently purge with --purge)
    Delete {
        page: String,
        #[arg(long)]
        purge: bool,
    },
    /// Restore a page from Trash
    Restore { page: String },
    /// List pages currently in Trash
    Trash,
    /// List incoming backlinks referencing a page
    Backlinks { page: String },
}

#[derive(Subcommand)]
enum BlockCommands {
    /// List blocks on a page
    Ls { page: String },
    /// Append a typed block to a page
    Add {
        page: String,
        #[arg(long = "type", default_value = "paragraph")]
        block_type: String,
        #[arg(long, allow_hyphen_values = true)]
        text: Option<String>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        checked: bool,
        #[arg(long)]
        parent_block_id: Option<String>,
    },
    /// Soft-delete a block by ID
    Delete { block_id: String },
}

#[derive(Subcommand)]
enum DbCommands {
    /// List all relational databases
    Ls,
    /// Inspect columns, types, select options, formulas, and views of a database
    Schema { database: String },
    /// Query rows, computed Formula/Rollup values, and footer aggregations
    Query {
        database: String,
        #[arg(long)]
        view: Option<String>,
        #[arg(long)]
        filter: Option<String>,
        #[arg(long)]
        sort: Option<String>,
    },
    /// Insert a row using schema-aware `-p Key=Value` pairs
    RowAdd {
        database: String,
        #[arg(short = 'p', long = "prop", value_name = "KEY=VALUE", allow_hyphen_values = true)]
        props: Vec<String>,
        #[arg(long)]
        icon: Option<String>,
    },
    /// Update cells on a row using schema-aware `-p Key=Value` pairs
    RowUpdate {
        database: String,
        row_id: String,
        #[arg(short = 'p', long = "prop", value_name = "KEY=VALUE", allow_hyphen_values = true)]
        props: Vec<String>,
    },
    /// Soft-delete a database row by ID
    RowDelete { row_id: String },
}

#[derive(Subcommand)]
enum CommentCommands {
    /// List comments on a page
    Ls { page: String },
    /// Add a comment to a page or inline block
    Add {
        page: String,
        body: String,
        #[arg(long, default_value = "Agent")]
        author: String,
        #[arg(long)]
        block_id: Option<String>,
    },
    /// Resolve (or reopen with --reopen) a comment
    Resolve {
        comment_id: String,
        #[arg(long)]
        reopen: bool,
    },
    /// Delete a comment
    Delete { comment_id: String },
}

#[derive(Subcommand)]
enum SnapshotCommands {
    /// List version snapshots for a page
    Ls { page: String },
    /// Create a point-in-time snapshot of a page
    Create {
        page: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value = "Agent")]
        author: String,
    },
    /// Restore a page from a snapshot
    Restore { snapshot_id: String },
}

#[derive(Subcommand)]
enum TemplateCommands {
    /// List built-in and custom page templates
    Ls,
    /// Create a new page from a template
    Apply {
        template_id: String,
        #[arg(long)]
        parent: Option<String>,
    },
}

#[derive(Subcommand)]
enum SyncCommands {
    /// Show sync status & outbox count
    Status,
    /// Run bidirectional sync with Neon DB now
    Now,
    /// Switch to offline mode (edits queue in local SQLite)
    Offline,
    /// Switch back to online mode
    Online,
    /// List HLC sync conflicts audit log
    Conflicts {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Inspect recent HLC sync outbox ops
    Ops {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Test connectivity and initialize Neon DB schema
    NeonInit,
}

#[derive(Subcommand)]
enum ApiCommands {
    /// List all supported NotraCommand RPC names and argument examples
    Ls { filter: Option<String> },
    /// Call any raw NotraCommand RPC directly
    Call {
        cmd: String,
        #[arg(long, allow_hyphen_values = true)]
        args: Option<String>,
        #[arg(long)]
        args_file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum McpCommands {
    /// Start the JSON-RPC 2.0 MCP server on stdin/stdout (default)
    Serve,
    /// Print ready-to-paste MCP client configuration snippets
    Config {
        #[arg(long, default_value = "claude")]
        client: String,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let json_err = cli.json;
    if let Err(err) = run(cli).await {
        if json_err {
            let payload = json!({ "ok": false, "error": err.to_string() });
            eprintln!("{payload}");
        } else {
            eprintln!("Error: {err:#}");
        }
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    // Handle zero-DB utility commands cleanly without touching SQLite
    match &cli.command {
        Commands::Skill => {
            print!("{SKILL_MD}");
            return Ok(());
        }
        Commands::Mcp {
            action: Some(McpCommands::Config { client }),
        } => {
            return mcp::print_mcp_config(client, cli.db.as_deref(), cli.live, cli.server.as_deref());
        }
        Commands::Api {
            action: ApiCommands::Ls { filter },
        } => {
            let specs = list_api_commands(filter.as_deref());
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&specs)?);
            } else {
                for spec in specs {
                    println!("[{}] {:24} {}", spec.group, spec.cmd, spec.summary);
                    println!("    args: {}", spec.args_example);
                }
            }
            return Ok(());
        }
        _ => {}
    }

    let backend = NotraBackend::connect(
        cli.db,
        cli.server,
        cli.live,
        cli.neon_url,
        &cli.neon_mode,
    )
    .await?;

    let ws_arg = cli.workspace.as_deref();
    let json_mode = cli.json;

    match cli.command {
        Commands::Mcp {
            action: None | Some(McpCommands::Serve),
        } => mcp::run_mcp_stdio(&backend).await,
        Commands::Mcp {
            action: Some(McpCommands::Config { .. }),
        }
        | Commands::Skill
        | Commands::Api {
            action: ApiCommands::Ls { .. },
        } => unreachable!(),

        Commands::Workspace { action } => match action {
            WorkspaceCommands::Ls => {
                let workspaces: Vec<Workspace> =
                    backend.dispatch_typed(NotraCommand::ListWorkspaces).await?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&workspaces)?);
                } else {
                    for w in workspaces {
                        println!(
                            "{} {}  ({})",
                            w.icon.as_deref().unwrap_or("🧭"),
                            w.name,
                            w.id
                        );
                    }
                }
                Ok(())
            }
            WorkspaceCommands::Create {
                name,
                icon,
                description,
            } => {
                let ws: Workspace = backend
                    .dispatch_typed(NotraCommand::CreateWorkspace {
                        name,
                        icon,
                        description,
                    })
                    .await?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&ws)?);
                } else {
                    println!("Created workspace '{}' ({})", ws.name, ws.id);
                }
                Ok(())
            }
        },

        Commands::Page { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                PageCommands::Ls { tree, deleted } => {
                    if tree {
                        let nodes: Vec<PageTreeNode> = backend
                            .dispatch_typed(NotraCommand::GetPageTree {
                                workspace_id: ws_id,
                            })
                            .await?;
                        if json_mode {
                            println!("{}", serde_json::to_string_pretty(&nodes)?);
                        } else {
                            print_page_tree(&nodes, 0);
                        }
                    } else {
                        let pages: Vec<Page> = backend
                            .dispatch_typed(NotraCommand::ListPages {
                                workspace_id: ws_id,
                                include_deleted: deleted,
                            })
                            .await?;
                        if json_mode {
                            println!("{}", serde_json::to_string_pretty(&pages)?);
                        } else {
                            print_pages_list(&pages);
                        }
                    }
                    Ok(())
                }
                PageCommands::Tree => {
                    let nodes: Vec<PageTreeNode> = backend
                        .dispatch_typed(NotraCommand::GetPageTree {
                            workspace_id: ws_id,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&nodes)?);
                    } else {
                        print_page_tree(&nodes, 0);
                    }
                    Ok(())
                }
                PageCommands::Get {
                    page,
                    format,
                    backlinks,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    if format.eq_ignore_ascii_case("json") {
                        let bundle = backend
                            .dispatch_raw(NotraCommand::GetPageBundle { page_id })
                            .await?;
                        println!("{}", serde_json::to_string_pretty(&bundle)?);
                    } else {
                        let md_val = backend
                            .dispatch_raw(NotraCommand::ExportPageMarkdown {
                                page_id: page_id.clone(),
                            })
                            .await?;
                        let markdown = md_val["markdown"].as_str().unwrap_or_default().to_string();
                        if json_mode {
                            let bl = if backlinks {
                                Some(
                                    backend
                                        .dispatch_typed::<Vec<BacklinkInfo>>(
                                            NotraCommand::GetBacklinks { page_id },
                                        )
                                        .await?,
                                )
                            } else {
                                None
                            };
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&json!({
                                    "markdown": markdown,
                                    "backlinks": bl
                                }))?
                            );
                        } else {
                            print!("{markdown}");
                            if backlinks {
                                let links: Vec<BacklinkInfo> = backend
                                    .dispatch_typed(NotraCommand::GetBacklinks { page_id })
                                    .await?;
                                if !links.is_empty() {
                                    println!("\n--- Backlinks ---");
                                    for l in links {
                                        println!(
                                            "- {} ({}): {}",
                                            l.source_page_title, l.source_page_id, l.snippet
                                        );
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                }
                PageCommands::Create {
                    title,
                    icon,
                    parent,
                    markdown,
                    markdown_file,
                    markdown_stdin,
                } => {
                    let parent_id = match parent {
                        Some(p) => Some(backend.resolve_page_id(&ws_id, &p, false).await?),
                        None => None,
                    };
                    let md_src = read_optional_source(markdown, markdown_file, markdown_stdin)?;
                    let initial_blocks = match md_src {
                        Some(md) if !md.trim().is_empty() => {
                            let (extracted, mut blocks) = parse_markdown_to_blocks(&md);
                            if let Some(h1) = extracted {
                                if !h1.eq_ignore_ascii_case(title.trim()) {
                                    blocks.insert(
                                        0,
                                        BlockContent::Heading1 {
                                            rich_text: parse_inline_markdown(&h1),
                                            color: NotionColor::Default,
                                            is_toggleable: false,
                                            collapsed: false,
                                        },
                                    );
                                }
                            }
                            Some(blocks)
                        }
                        _ => None,
                    };
                    let page: Page = backend
                        .dispatch_typed(NotraCommand::CreatePage(CreatePageInput {
                            workspace_id: ws_id,
                            parent_id,
                            title,
                            icon: icon.map(|emoji| PageIcon::Emoji { emoji }),
                            cover: None,
                            initial_blocks,
                        }))
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&page)?);
                    } else {
                        println!("Created page '{}' ({})", page.title, page.id);
                    }
                    Ok(())
                }
                PageCommands::Update {
                    page,
                    title,
                    icon,
                    favorite,
                    parent,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let parent_patch = match parent {
                        Some(p) if p.eq_ignore_ascii_case("none") || p.is_empty() => Some(None),
                        Some(p) => Some(Some(backend.resolve_page_id(&ws_id, &p, false).await?)),
                        None => None,
                    };
                    let icon_patch = icon.map(|s| {
                        if s.is_empty() || s.eq_ignore_ascii_case("none") {
                            None
                        } else {
                            Some(PageIcon::Emoji { emoji: s })
                        }
                    });
                    let updated: Page = backend
                        .dispatch_typed(NotraCommand::UpdatePage {
                            page_id,
                            patch: PagePatch {
                                title,
                                icon: icon_patch,
                                is_favorite: favorite,
                                parent_id: parent_patch,
                                ..Default::default()
                            },
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&updated)?);
                    } else {
                        println!("Updated page '{}' ({})", updated.title, updated.id);
                    }
                    Ok(())
                }
                PageCommands::EditMd {
                    page,
                    replace_old,
                    replace_new,
                    replace_all,
                    replace_file,
                    replace_stdin,
                    append,
                    append_file,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    if let Some(old_txt) = replace_old {
                        let new_txt = replace_new.ok_or_else(|| {
                            anyhow::anyhow!("--replace-new is required alongside --replace-old")
                        })?;
                        let res = backend
                            .edit_page_markdown(&page_id, &old_txt, &new_txt, replace_all)
                            .await?;
                        if json_mode {
                            println!("{}", serde_json::to_string_pretty(&res)?);
                        } else {
                            println!(
                                "Updated '{}' ({}, {} blocks)",
                                res.page.title, res.page.id, res.blocks_count
                            );
                        }
                        return Ok(());
                    }

                    if let Some(md) = read_optional_source(None, replace_file, replace_stdin)? {
                        let res = backend.replace_page_markdown(&page_id, &md, true).await?;
                        if json_mode {
                            println!("{}", serde_json::to_string_pretty(&res)?);
                        } else {
                            println!(
                                "Replaced body of '{}' ({}, {} blocks)",
                                res.page.title, res.page.id, res.blocks_count
                            );
                        }
                        return Ok(());
                    }

                    if let Some(md) = read_optional_source(append, append_file, false)? {
                        let created = backend.append_page_markdown(&page_id, &md).await?;
                        if json_mode {
                            println!("{}", serde_json::to_string_pretty(&created)?);
                        } else {
                            println!(
                                "Appended {} block(s) to page {}",
                                created.len(),
                                page_id
                            );
                        }
                        return Ok(());
                    }

                    anyhow::bail!(
                        "Specify --replace-old/--replace-new, --replace-file, --replace-stdin, --append, or --append-file."
                    )
                }
                PageCommands::Append { page, text, todo } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let btype = if todo { "todo" } else { "paragraph" };
                    let content = build_block_content(btype, Some(text), None, None, false)?;
                    let blk = append_block_to_page(&backend, &page_id, None, content).await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&blk)?);
                    } else {
                        println!("Added block {}", blk.id);
                    }
                    Ok(())
                }
                PageCommands::Delete { page, purge } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, purge).await?;
                    let res = if purge {
                        backend
                            .dispatch_raw(NotraCommand::PurgePage {
                                page_id: page_id.clone(),
                            })
                            .await?
                    } else {
                        backend
                            .dispatch_raw(NotraCommand::SoftDeletePage {
                                page_id: page_id.clone(),
                            })
                            .await?
                    };
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else if purge {
                        println!("Purged page {page_id}");
                    } else {
                        println!("Moved page {page_id} to Trash");
                    }
                    Ok(())
                }
                PageCommands::Restore { page } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, true).await?;
                    let restored: Page = backend
                        .dispatch_typed(NotraCommand::RestorePage { page_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&restored)?);
                    } else {
                        println!("Restored page '{}' ({})", restored.title, restored.id);
                    }
                    Ok(())
                }
                PageCommands::Trash => {
                    let trash: Vec<Page> = backend
                        .dispatch_typed(NotraCommand::ListTrash {
                            workspace_id: ws_id,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&trash)?);
                    } else if trash.is_empty() {
                        println!("Trash is empty.");
                    } else {
                        print_pages_list(&trash);
                    }
                    Ok(())
                }
                PageCommands::Backlinks { page } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let links: Vec<BacklinkInfo> = backend
                        .dispatch_typed(NotraCommand::GetBacklinks { page_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&links)?);
                    } else if links.is_empty() {
                        println!("No backlinks.");
                    } else {
                        for l in links {
                            println!(
                                "- {} ({}) :: {}",
                                l.source_page_title, l.source_page_id, l.snippet
                            );
                        }
                    }
                    Ok(())
                }
            }
        }

        Commands::Block { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                BlockCommands::Ls { page } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let blocks: Vec<Block> = backend
                        .dispatch_typed(NotraCommand::ListBlocks { page_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&blocks)?);
                    } else {
                        for b in blocks {
                            if b.deleted_at.is_some() {
                                continue;
                            }
                            let txt = b.content.plain_text();
                            let preview = txt.lines().next().unwrap_or("");
                            println!(
                                "[{}] ({}) {}",
                                b.content.block_type_name(),
                                b.id,
                                preview
                            );
                        }
                    }
                    Ok(())
                }
                BlockCommands::Add {
                    page,
                    block_type,
                    text,
                    language,
                    icon,
                    checked,
                    parent_block_id,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let content = build_block_content(&block_type, text, language, icon, checked)?;
                    let blk =
                        append_block_to_page(&backend, &page_id, parent_block_id, content).await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&blk)?);
                    } else {
                        println!(
                            "Added {} block ({}) to page {}",
                            blk.content.block_type_name(),
                            blk.id,
                            page_id
                        );
                    }
                    Ok(())
                }
                BlockCommands::Delete { block_id } => {
                    let blk: Block = backend
                        .dispatch_typed(NotraCommand::DeleteBlock { block_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&blk)?);
                    } else {
                        println!("Deleted block {}", blk.id);
                    }
                    Ok(())
                }
            }
        }

        Commands::Db { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                DbCommands::Ls => {
                    let dbs: Vec<Database> = backend
                        .dispatch_typed(NotraCommand::ListDatabases {
                            workspace_id: ws_id,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&dbs)?);
                    } else {
                        for d in dbs {
                            println!(
                                "{} {} ({}) — {} columns, {} views",
                                d.icon.as_deref().unwrap_or("🗃️"),
                                d.title,
                                d.id,
                                d.properties.len(),
                                d.views.len()
                            );
                        }
                    }
                    Ok(())
                }
                DbCommands::Schema { database } => {
                    let database_id = backend.resolve_database_id(&ws_id, &database).await?;
                    let schema: Database = backend
                        .dispatch_typed(NotraCommand::GetDatabase { database_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&schema)?);
                    } else {
                        println!(
                            "{} {} ({})",
                            schema.icon.as_deref().unwrap_or("🗃️"),
                            schema.title,
                            schema.id
                        );
                        println!("Columns:");
                        for p in &schema.properties {
                            let extra = match &p.property_type {
                                PropertyType::Select { options }
                                | PropertyType::MultiSelect { options } => {
                                    let names: Vec<&str> =
                                        options.iter().map(|o| o.name.as_str()).collect();
                                    format!(" [options: {}]", names.join(", "))
                                }
                                PropertyType::Status { options } => {
                                    let names: Vec<&str> =
                                        options.iter().map(|o| o.name.as_str()).collect();
                                    format!(" [statuses: {}]", names.join(", "))
                                }
                                PropertyType::Formula { expression } => {
                                    format!(" [formula: {expression}]")
                                }
                                PropertyType::Relation { target_database_id } => {
                                    format!(" [target: {target_database_id}]")
                                }
                                _ => String::new(),
                            };
                            println!(
                                "  - {} (id={}, type={}){}",
                                p.name,
                                p.id,
                                property_type_name(&p.property_type),
                                extra
                            );
                        }
                        println!("Views:");
                        for v in &schema.views {
                            println!("  - {} (id={}, type={:?})", v.name, v.id, v.view_type);
                        }
                    }
                    Ok(())
                }
                DbCommands::Query {
                    database,
                    view,
                    filter,
                    sort,
                } => {
                    let database_id = backend.resolve_database_id(&ws_id, &database).await?;
                    let parsed_filter: Option<FilterGroup> =
                        filter.as_deref().map(serde_json::from_str).transpose()?;
                    let parsed_sorts: Option<Vec<SortRule>> =
                        sort.as_deref().map(serde_json::from_str).transpose()?;
                    let res: QueryResult = backend
                        .dispatch_typed(NotraCommand::QueryDatabase {
                            database_id,
                            view_id: view,
                            filter: parsed_filter,
                            sorts: parsed_sorts,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!(
                            "{} {} ({} rows)",
                            res.database.icon.as_deref().unwrap_or("🗃️"),
                            res.database.title,
                            res.total_count
                        );
                        for cr in &res.rows {
                            let mut cells = Vec::new();
                            for p in &res.database.properties {
                                if let Some(val) = cr
                                    .row
                                    .properties
                                    .get(&p.id)
                                    .or_else(|| cr.computed.get(&p.id))
                                {
                                    let txt = val.as_text();
                                    if !txt.is_empty() {
                                        cells.push(format!("{}: {}", p.name, txt));
                                    }
                                }
                            }
                            println!("- [{}] {}", cr.row.id, cells.join(" | "));
                        }
                    }
                    Ok(())
                }
                DbCommands::RowAdd { database, props, icon } => {
                    let database_id = backend.resolve_database_id(&ws_id, &database).await?;
                    let entries = props
                        .iter()
                        .map(|s| parse_kv_arg(s))
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let properties = backend.coerce_properties(&database_id, &entries).await?;
                    let row = backend
                        .dispatch_raw(NotraCommand::CreateDatabaseRow {
                            database_id,
                            properties,
                            icon: icon.map(|emoji| PageIcon::Emoji { emoji }),
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&row)?);
                    } else {
                        println!("Created row {}", row["id"].as_str().unwrap_or(""));
                    }
                    Ok(())
                }
                DbCommands::RowUpdate { database, row_id, props } => {
                    let database_id = backend.resolve_database_id(&ws_id, &database).await?;
                    let entries = props
                        .iter()
                        .map(|s| parse_kv_arg(s))
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let properties = backend.coerce_properties(&database_id, &entries).await?;
                    let row = backend
                        .dispatch_raw(NotraCommand::UpdateDatabaseRow {
                            row_id,
                            properties,
                            position: None,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&row)?);
                    } else {
                        println!("Updated row {}", row["id"].as_str().unwrap_or(""));
                    }
                    Ok(())
                }
                DbCommands::RowDelete { row_id } => {
                    let res = backend
                        .dispatch_raw(NotraCommand::DeleteDatabaseRow {
                            row_id: row_id.clone(),
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!("Deleted row {row_id}");
                    }
                    Ok(())
                }
            }
        }

        Commands::Comment { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                CommentCommands::Ls { page } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let comments: Vec<Comment> = backend
                        .dispatch_typed(NotraCommand::ListComments { page_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&comments)?);
                    } else {
                        for c in comments {
                            let mark = if c.resolved { "✓" } else { "•" };
                            println!("{} [{}] {}: {}", mark, c.id, c.author, c.body);
                        }
                    }
                    Ok(())
                }
                CommentCommands::Add {
                    page,
                    body,
                    author,
                    block_id,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let comment: Comment = backend
                        .dispatch_typed(NotraCommand::AddComment {
                            page_id,
                            block_id,
                            parent_comment_id: None,
                            author,
                            body,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&comment)?);
                    } else {
                        println!("Added comment {}", comment.id);
                    }
                    Ok(())
                }
                CommentCommands::Resolve { comment_id, reopen } => {
                    let comment: Comment = backend
                        .dispatch_typed(NotraCommand::ResolveComment {
                            comment_id,
                            resolved: !reopen,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&comment)?);
                    } else {
                        println!(
                            "Comment {} resolved={}",
                            comment.id, comment.resolved
                        );
                    }
                    Ok(())
                }
                CommentCommands::Delete { comment_id } => {
                    let res = backend
                        .dispatch_raw(NotraCommand::DeleteComment {
                            comment_id: comment_id.clone(),
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!("Deleted comment {comment_id}");
                    }
                    Ok(())
                }
            }
        }

        Commands::Snapshot { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                SnapshotCommands::Ls { page } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let snaps: Vec<PageSnapshot> = backend
                        .dispatch_typed(NotraCommand::ListSnapshots { page_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&snaps)?);
                    } else {
                        for s in snaps {
                            println!(
                                "- [{}] {} ({} blocks, by {})",
                                s.id,
                                s.label,
                                s.blocks.len(),
                                s.author
                            );
                        }
                    }
                    Ok(())
                }
                SnapshotCommands::Create {
                    page,
                    label,
                    author,
                } => {
                    let page_id = backend.resolve_page_id(&ws_id, &page, false).await?;
                    let snap: PageSnapshot = backend
                        .dispatch_typed(NotraCommand::CreateSnapshot {
                            page_id,
                            label,
                            author: Some(author),
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&snap)?);
                    } else {
                        println!("Created snapshot '{}' ({})", snap.label, snap.id);
                    }
                    Ok(())
                }
                SnapshotCommands::Restore { snapshot_id } => {
                    let res = backend
                        .dispatch_raw(NotraCommand::RestoreSnapshot { snapshot_id })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!("Restored page snapshot.");
                    }
                    Ok(())
                }
            }
        }

        Commands::Template { action } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            match action {
                TemplateCommands::Ls => {
                    let templates: Vec<TemplateSpec> = backend
                        .dispatch_typed(NotraCommand::ListTemplates {
                            workspace_id: ws_id,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&templates)?);
                    } else {
                        for t in templates {
                            println!("- [{}] {} ({}) — {}", t.id, t.name, t.category, t.description);
                        }
                    }
                    Ok(())
                }
                TemplateCommands::Apply {
                    template_id,
                    parent,
                } => {
                    let parent_id = match parent {
                        Some(p) => Some(backend.resolve_page_id(&ws_id, &p, false).await?),
                        None => None,
                    };
                    let page: Page = backend
                        .dispatch_typed(NotraCommand::ApplyTemplate {
                            workspace_id: ws_id,
                            parent_id,
                            template_id,
                        })
                        .await?;
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&page)?);
                    } else {
                        println!("Created page '{}' ({}) from template", page.title, page.id);
                    }
                    Ok(())
                }
            }
        }

        Commands::Search { query, limit } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            let hits: Vec<notra_core::SearchHit> = backend
                .dispatch_typed(NotraCommand::Search {
                    workspace_id: ws_id,
                    query: query.clone(),
                    limit,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else if hits.is_empty() {
                println!("No results for '{query}'");
            } else {
                for h in hits {
                    println!("- [{}] {} ({}) :: {}", h.page_id, h.title, h.score, h.snippet);
                }
            }
            Ok(())
        }

        Commands::Graph => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            let graph: KnowledgeGraph = backend
                .dispatch_typed(NotraCommand::GetKnowledgeGraph {
                    workspace_id: ws_id,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&graph)?);
            } else {
                println!(
                    "Knowledge Graph: {} nodes, {} edges",
                    graph.nodes.len(),
                    graph.edges.len()
                );
                for n in &graph.nodes {
                    println!(
                        "  {} {} ({}) [links={}]",
                        n.icon.as_deref().unwrap_or("📄"),
                        n.title,
                        n.id,
                        n.link_count
                    );
                }
            }
            Ok(())
        }

        Commands::Sync { action } => match action.unwrap_or(SyncCommands::Now) {
            SyncCommands::Status => {
                let status = backend.dispatch_raw(NotraCommand::SyncStatus).await?;
                println!("{}", serde_json::to_string_pretty(&status)?);
                Ok(())
            }
            SyncCommands::Now => {
                let report = backend.dispatch_raw(NotraCommand::SyncNow).await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                Ok(())
            }
            SyncCommands::Offline => {
                let status = backend
                    .dispatch_raw(NotraCommand::SetOfflineMode { offline: true })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&status)?);
                Ok(())
            }
            SyncCommands::Online => {
                let status = backend
                    .dispatch_raw(NotraCommand::SetOfflineMode { offline: false })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&status)?);
                Ok(())
            }
            SyncCommands::Conflicts { limit } => {
                let conflicts = backend
                    .dispatch_raw(NotraCommand::ListConflicts { limit })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&conflicts)?);
                Ok(())
            }
            SyncCommands::Ops { limit } => {
                let ops = backend
                    .dispatch_raw(NotraCommand::ListRecentOps { limit })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&ops)?);
                Ok(())
            }
            SyncCommands::NeonInit => run_neon_init(&backend).await,
        },

        Commands::Api { action } => match action {
            ApiCommands::Ls { .. } => unreachable!(),
            ApiCommands::Call {
                cmd,
                args,
                args_file,
            } => {
                let parsed_args: Option<Value> = match (args, args_file) {
                    (Some(s), _) => Some(serde_json::from_str(&s)?),
                    (None, Some(path)) => Some(serde_json::from_str(&std::fs::read_to_string(path)?)?),
                    (None, None) => None,
                };
                let res = call_api_command(&backend, &cmd, parsed_args).await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
                Ok(())
            }
        },

        // --- Legacy Top-Level Commands (100% backward compatible) ---
        Commands::Init => {
            let ws: Workspace = backend.dispatch_typed(NotraCommand::EnsureSeeded).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&ws)?);
            } else {
                println!("Initialized workspace: {} ({})", ws.name, ws.id);
            }
            Ok(())
        }
        Commands::List => {
            let workspaces: Vec<Workspace> =
                backend.dispatch_typed(NotraCommand::ListWorkspaces).await?;
            if json_mode {
                let mut out = Vec::new();
                for ws in workspaces {
                    let pages: Vec<Page> = backend
                        .dispatch_typed(NotraCommand::ListPages {
                            workspace_id: ws.id.clone(),
                            include_deleted: false,
                        })
                        .await?;
                    out.push(json!({ "workspace": ws, "pages": pages }));
                }
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                for ws in workspaces {
                    println!("Workspace: {} [{}]", ws.name, ws.id);
                    let pages: Vec<Page> = backend
                        .dispatch_typed(NotraCommand::ListPages {
                            workspace_id: ws.id,
                            include_deleted: false,
                        })
                        .await?;
                    print_pages_list(&pages);
                }
            }
            Ok(())
        }
        Commands::NewPage {
            title,
            icon,
            parent_id,
        } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            let page: Page = backend
                .dispatch_typed(NotraCommand::CreatePage(CreatePageInput {
                    workspace_id: ws_id,
                    parent_id,
                    title,
                    icon: icon.map(|emoji| PageIcon::Emoji { emoji }),
                    cover: None,
                    initial_blocks: None,
                }))
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                println!("Created page '{}' ({})", page.title, page.id);
            }
            Ok(())
        }
        Commands::Append {
            page_id,
            text,
            todo,
        } => {
            let btype = if todo { "todo" } else { "paragraph" };
            let content = build_block_content(btype, Some(text), None, None, false)?;
            let b = append_block_to_page(&backend, &page_id, None, content).await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&b)?);
            } else {
                println!("Added block {}", b.id);
            }
            Ok(())
        }
        Commands::ExportMd { page_id } => {
            let md_val = backend
                .dispatch_raw(NotraCommand::ExportPageMarkdown { page_id })
                .await?;
            let md = md_val["markdown"].as_str().unwrap_or_default();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&md_val)?);
            } else {
                println!("{md}");
            }
            Ok(())
        }
        Commands::ImportMd { file, parent } => {
            let ws_id = backend.resolve_workspace_id(ws_arg).await?;
            let parent_id = match parent {
                Some(p) => Some(backend.resolve_page_id(&ws_id, &p, false).await?),
                None => None,
            };
            let md = std::fs::read_to_string(&file)?;
            let fallback = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Page")
                .to_string();
            let page: Page = backend
                .dispatch_typed(NotraCommand::ImportMarkdown {
                    workspace_id: ws_id,
                    parent_id,
                    fallback_title: fallback,
                    markdown: md,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                println!("Imported '{}' ({})", page.title, page.id);
            }
            Ok(())
        }
        Commands::Status => {
            let status = backend.dispatch_raw(NotraCommand::SyncStatus).await?;
            println!("{}", serde_json::to_string_pretty(&status)?);
            Ok(())
        }
        Commands::NeonInit => run_neon_init(&backend).await,
    }
}

async fn run_neon_init(backend: &NotraBackend) -> anyhow::Result<()> {
    if let Some(engine) = backend.local_engine() {
        let info = engine.test_cloud_connection().await?;
        println!("{info}");
        let report = engine.sync_now().await?;
        println!(
            "Neon schema verified and synced: pushed={} pulled={} seq={}",
            report.pushed_ops, report.pulled_ops, report.new_server_seq
        );
    } else {
        let info = backend
            .dispatch_raw(NotraCommand::TestCloudConnection)
            .await?;
        let report = backend.dispatch_raw(NotraCommand::SyncNow).await?;
        println!("{}", serde_json::to_string_pretty(&json!({ "info": info, "sync": report }))?);
    }
    Ok(())
}

async fn append_block_to_page(
    backend: &NotraBackend,
    page_id: &str,
    parent_block_id: Option<String>,
    content: BlockContent,
) -> anyhow::Result<Block> {
    let existing: Vec<Block> = backend
        .dispatch_typed(NotraCommand::ListBlocks {
            page_id: page_id.to_string(),
        })
        .await?;
    let after_block_id = existing
        .iter()
        .rev()
        .find(|b| b.deleted_at.is_none() && b.parent_block_id == parent_block_id)
        .map(|b| b.id.clone());

    backend
        .dispatch_typed(NotraCommand::CreateBlock(CreateBlockInput {
            page_id: page_id.to_string(),
            parent_block_id,
            after_block_id,
            before_block_id: None,
            content,
        }))
        .await
}

fn read_optional_source(
    inline: Option<String>,
    file: Option<PathBuf>,
    from_stdin: bool,
) -> anyhow::Result<Option<String>> {
    if let Some(s) = inline {
        return Ok(Some(s));
    }
    if let Some(path) = file {
        return Ok(Some(std::fs::read_to_string(path)?));
    }
    if from_stdin {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        return Ok(Some(buf));
    }
    Ok(None)
}

fn print_pages_list(pages: &[Page]) {
    for p in pages {
        let star = if p.is_favorite { "★ " } else { "  " };
        let emoji = match &p.icon {
            Some(PageIcon::Emoji { emoji }) => format!("{emoji} "),
            _ => String::new(),
        };
        println!("  {star}{emoji}{}  ({})", p.title, p.id);
    }
}

fn print_page_tree(nodes: &[PageTreeNode], depth: usize) {
    let indent = "  ".repeat(depth);
    for n in nodes {
        let emoji = match &n.page.icon {
            Some(PageIcon::Emoji { emoji }) => format!("{emoji} "),
            _ => String::new(),
        };
        println!("{indent}- {emoji}{} ({})", n.page.title, n.page.id);
        if !n.children.is_empty() {
            print_page_tree(&n.children, depth + 1);
        }
    }
}
