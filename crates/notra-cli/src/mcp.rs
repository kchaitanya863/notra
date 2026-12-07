use crate::api_catalog::call_api_command;
use crate::client::{build_block_content, resolve_default_db_path, NotraBackend};
use notra_core::markdown::{parse_inline_markdown, parse_markdown_to_blocks};
use notra_core::{
    Block, BlockContent, CreateBlockInput, CreatePageInput, Database, FilterGroup, NotraCommand,
    NotionColor, Page, PageIcon, PagePatch, SortRule,
};
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub async fn run_mcp_stdio(backend: &NotraBackend) -> anyhow::Result<()> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = reader.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = jsonrpc_error(Value::Null, -32700, format!("Parse error: {e}"));
                write_json_line(&mut stdout, &err_resp).await?;
                continue;
            }
        };

        if let Some(resp) = handle_jsonrpc_message(backend, req).await {
            write_json_line(&mut stdout, &resp).await?;
        }
    }

    Ok(())
}

async fn write_json_line(stdout: &mut tokio::io::Stdout, val: &Value) -> anyhow::Result<()> {
    let serialized = serde_json::to_string(val)?;
    stdout.write_all(serialized.as_bytes()).await?;
    stdout.write_all(b"\n").await?;
    stdout.flush().await?;
    Ok(())
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

async fn handle_jsonrpc_message(backend: &NotraBackend, req: Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let Some(method) = req.get("method").and_then(|m| m.as_str()) else {
        return id.map(|req_id| jsonrpc_error(req_id, -32600, "Invalid Request: missing method"));
    };

    // Notifications (no `id` field) must not emit a response.
    let req_id = id?;

    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            let negotiated = if SUPPORTED_VERSIONS.contains(&requested) {
                requested
            } else {
                "2025-03-26"
            };
            jsonrpc_ok(
                req_id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false },
                        "prompts": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "notra",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "Notra offline-first Notion-style workspace & relational database MCP server. Start with notra_list_pages or notra_search, read/edit pages as Markdown via notra_get_page / notra_create_page / notra_update_page, inspect DB columns via notra_query_database before writing rows, and use notra_dispatch for all 49 NotraCommand RPCs."
                }),
            )
        }
        "ping" => jsonrpc_ok(req_id, json!({})),
        "tools/list" => jsonrpc_ok(req_id, json!({ "tools": mcp_tools() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(req_id, -32602, "Missing tool `name`"));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch_mcp_tool(backend, name, args).await {
                Ok(text) => jsonrpc_ok(
                    req_id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }),
                ),
                Err(e) => jsonrpc_ok(
                    req_id,
                    json!({
                        "content": [{ "type": "text", "text": format!("Error: {e}") }],
                        "isError": true
                    }),
                ),
            }
        }
        "resources/list" => match list_mcp_resources(backend).await {
            Ok(resources) => jsonrpc_ok(req_id, json!({ "resources": resources })),
            Err(e) => jsonrpc_error(req_id, -32603, format!("Failed to list resources: {e}")),
        },
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(req_id, -32602, "Missing resource `uri`"));
            };
            match read_mcp_resource(backend, uri).await {
                Ok(contents) => jsonrpc_ok(req_id, json!({ "contents": contents })),
                Err(e) => jsonrpc_error(req_id, -32602, format!("Resource error: {e}")),
            }
        }
        "prompts/list" => jsonrpc_ok(req_id, json!({ "prompts": mcp_prompts() })),
        "prompts/get" => {
            let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(req_id, -32602, "Missing prompt `name`"));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match get_mcp_prompt(backend, name, args).await {
                Ok(res) => jsonrpc_ok(req_id, res),
                Err(e) => jsonrpc_error(req_id, -32602, format!("Prompt error: {e}")),
            }
        }
        other => jsonrpc_error(req_id, -32601, format!("Method not found: {other}")),
    };

    Some(resp)
}

async fn dispatch_mcp_tool(
    backend: &NotraBackend,
    name: &str,
    args: Value,
) -> anyhow::Result<String> {
    let ws_opt = args.get("workspace_id").and_then(|v| v.as_str());

    let out: Value = match name {
        "notra_list_workspaces" => backend.dispatch_raw(NotraCommand::ListWorkspaces).await?,
        "notra_list_pages" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let tree = args.get("tree").and_then(|v| v.as_bool()).unwrap_or(false);
            if tree {
                backend
                    .dispatch_raw(NotraCommand::GetPageTree {
                        workspace_id: ws_id,
                    })
                    .await?
            } else {
                let include_deleted = args
                    .get("include_deleted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                backend
                    .dispatch_raw(NotraCommand::ListPages {
                        workspace_id: ws_id,
                        include_deleted,
                    })
                    .await?
            }
        }
        "notra_search" => {
            let query = req_str(&args, "query")?;
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            backend
                .dispatch_raw(NotraCommand::Search {
                    workspace_id: ws_id,
                    query,
                    limit,
                })
                .await?
        }
        "notra_get_page" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_page = req_str(&args, "page_id")?;
            let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
            let format = args
                .get("format")
                .and_then(|v| v.as_str())
                .unwrap_or("markdown");
            let include_backlinks = args
                .get("include_backlinks")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);

            if format.eq_ignore_ascii_case("json") {
                backend
                    .dispatch_raw(NotraCommand::GetPageBundle { page_id })
                    .await?
            } else {
                let md_val = backend
                    .dispatch_raw(NotraCommand::ExportPageMarkdown {
                        page_id: page_id.clone(),
                    })
                    .await?;
                let markdown = md_val["markdown"].as_str().unwrap_or_default().to_string();
                if include_backlinks {
                    let bundle = backend.fetch_page_bundle(&page_id).await?;
                    json!({
                        "page_id": page_id,
                        "title": bundle.page.title,
                        "word_count": bundle.word_count,
                        "backlinks": bundle.backlinks,
                        "markdown": markdown,
                    })
                } else {
                    return Ok(markdown);
                }
            }
        }
        "notra_create_page" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let title = req_str(&args, "title")?;
            let icon = args
                .get("icon")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| PageIcon::Emoji {
                    emoji: s.trim().to_string(),
                });
            let parent_id = match args.get("parent_id").and_then(|v| v.as_str()) {
                Some(p) if !p.trim().is_empty() => {
                    Some(backend.resolve_page_id(&ws_id, p, false).await?)
                }
                _ => None,
            };

            let initial_blocks = match args.get("markdown").and_then(|v| v.as_str()) {
                Some(md) if !md.trim().is_empty() => {
                    let (extracted, mut blocks) = parse_markdown_to_blocks(md);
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

            backend
                .dispatch_raw(NotraCommand::CreatePage(CreatePageInput {
                    workspace_id: ws_id,
                    parent_id,
                    title,
                    icon,
                    cover: None,
                    initial_blocks,
                }))
                .await?
        }
        "notra_update_page" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_page = req_str(&args, "page_id")?;
            let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;

            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let icon = args.get("icon").map(|v| {
                v.as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| PageIcon::Emoji {
                        emoji: s.trim().to_string(),
                    })
            });
            let is_favorite = args.get("is_favorite").and_then(|v| v.as_bool());
            let parent_id = match args.get("parent_id") {
                Some(Value::Null) => Some(None),
                Some(Value::String(s)) if s.trim().is_empty() => Some(None),
                Some(Value::String(s)) => {
                    Some(Some(backend.resolve_page_id(&ws_id, s, false).await?))
                }
                _ => None,
            };

            let has_patch = title.is_some()
                || icon.is_some()
                || is_favorite.is_some()
                || parent_id.is_some();
            let mut latest_page: Option<Value> = None;
            if has_patch {
                latest_page = Some(
                    backend
                        .dispatch_raw(NotraCommand::UpdatePage {
                            page_id: page_id.clone(),
                            patch: PagePatch {
                                title,
                                icon,
                                is_favorite,
                                parent_id,
                                ..Default::default()
                            },
                        })
                        .await?,
                );
            }

            if let Some(replace_old) = args.get("replace_old").and_then(|v| v.as_str()) {
                let replace_new = req_str(&args, "replace_new")?;
                let replace_all = args
                    .get("replace_all")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let res = backend
                    .edit_page_markdown(&page_id, replace_old, &replace_new, replace_all)
                    .await?;
                return Ok(serde_json::to_string_pretty(&res)?);
            }
            if let Some(md) = args.get("replace_markdown").and_then(|v| v.as_str()) {
                let res = backend.replace_page_markdown(&page_id, md, true).await?;
                return Ok(serde_json::to_string_pretty(&res)?);
            }
            if let Some(md) = args.get("append_markdown").and_then(|v| v.as_str()) {
                let blocks = backend.append_page_markdown(&page_id, md).await?;
                return Ok(serde_json::to_string_pretty(&json!({
                    "page_id": page_id,
                    "appended_blocks": blocks.len(),
                }))?);
            }

            if let Some(p) = latest_page {
                p
            } else {
                anyhow::bail!(
                    "No update fields supplied. Provide title, icon, is_favorite, parent_id, append_markdown, replace_markdown, or replace_old/replace_new."
                )
            }
        }
        "notra_delete_page" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_page = req_str(&args, "page_id")?;
            let restore = args
                .get("restore")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let purge = args.get("purge").and_then(|v| v.as_bool()).unwrap_or(false);
            let page_id = backend
                .resolve_page_id(&ws_id, &raw_page, restore || purge)
                .await?;
            if purge {
                backend
                    .dispatch_raw(NotraCommand::PurgePage { page_id })
                    .await?
            } else if restore {
                backend
                    .dispatch_raw(NotraCommand::RestorePage { page_id })
                    .await?
            } else {
                backend
                    .dispatch_raw(NotraCommand::SoftDeletePage { page_id })
                    .await?
            }
        }
        "notra_append_block" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_page = req_str(&args, "page_id")?;
            let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
            let block_type = req_str(&args, "block_type")?;
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let language = args
                .get("language")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let icon = args
                .get("icon")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let checked = args
                .get("checked")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let parent_block_id = args
                .get("parent_block_id")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);

            let content = build_block_content(&block_type, text, language, icon, checked)?;
            let existing: Vec<Block> = backend
                .dispatch_typed(NotraCommand::ListBlocks {
                    page_id: page_id.clone(),
                })
                .await?;
            let after_block_id = existing
                .iter()
                .rev()
                .find(|b| b.deleted_at.is_none() && b.parent_block_id == parent_block_id)
                .map(|b| b.id.clone());

            backend
                .dispatch_raw(NotraCommand::CreateBlock(CreateBlockInput {
                    page_id,
                    parent_block_id,
                    after_block_id,
                    before_block_id: None,
                    content,
                }))
                .await?
        }
        "notra_list_databases" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            backend
                .dispatch_raw(NotraCommand::ListDatabases {
                    workspace_id: ws_id,
                })
                .await?
        }
        "notra_query_database" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_db = req_str(&args, "database_id")?;
            let database_id = backend.resolve_database_id(&ws_id, &raw_db).await?;
            let view_id = args
                .get("view_id")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let filter: Option<FilterGroup> = args
                .get("filter")
                .filter(|v| !v.is_null())
                .cloned()
                .map(serde_json::from_value)
                .transpose()?;
            let sorts: Option<Vec<SortRule>> = args
                .get("sorts")
                .filter(|v| !v.is_null())
                .cloned()
                .map(serde_json::from_value)
                .transpose()?;

            backend
                .dispatch_raw(NotraCommand::QueryDatabase {
                    database_id,
                    view_id,
                    filter,
                    sorts,
                })
                .await?
        }
        "notra_create_database_row" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_db = req_str(&args, "database_id")?;
            let database_id = backend.resolve_database_id(&ws_id, &raw_db).await?;
            let props_obj = args
                .get("properties")
                .and_then(|v| v.as_object())
                .ok_or_else(|| anyhow::anyhow!("`properties` must be a JSON object"))?;
            let entries: Vec<(String, Value)> = props_obj
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let properties = backend.coerce_properties(&database_id, &entries).await?;
            let icon = args
                .get("icon")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| PageIcon::Emoji {
                    emoji: s.trim().to_string(),
                });
            backend
                .dispatch_raw(NotraCommand::CreateDatabaseRow {
                    database_id,
                    properties,
                    icon,
                })
                .await?
        }
        "notra_update_database_row" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            let raw_db = req_str(&args, "database_id")?;
            let database_id = backend.resolve_database_id(&ws_id, &raw_db).await?;
            let row_id = req_str(&args, "row_id")?;
            let props_obj = args
                .get("properties")
                .and_then(|v| v.as_object())
                .ok_or_else(|| anyhow::anyhow!("`properties` must be a JSON object"))?;
            let entries: Vec<(String, Value)> = props_obj
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let properties = backend.coerce_properties(&database_id, &entries).await?;
            backend
                .dispatch_raw(NotraCommand::UpdateDatabaseRow {
                    row_id,
                    properties,
                    position: None,
                })
                .await?
        }
        "notra_comments" => {
            let action = req_str(&args, "action")?;
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            match action.as_str() {
                "list" => {
                    let raw_page = req_str(&args, "page_id")?;
                    let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
                    backend
                        .dispatch_raw(NotraCommand::ListComments { page_id })
                        .await?
                }
                "add" => {
                    let raw_page = req_str(&args, "page_id")?;
                    let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
                    let body = req_str(&args, "body")?;
                    let author = args
                        .get("author")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Agent")
                        .to_string();
                    let block_id = args
                        .get("block_id")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string);
                    backend
                        .dispatch_raw(NotraCommand::AddComment {
                            page_id,
                            block_id,
                            parent_comment_id: None,
                            author,
                            body,
                        })
                        .await?
                }
                "resolve" => {
                    let comment_id = req_str(&args, "comment_id")?;
                    let resolved = args
                        .get("resolved")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    backend
                        .dispatch_raw(NotraCommand::ResolveComment {
                            comment_id,
                            resolved,
                        })
                        .await?
                }
                "delete" => {
                    let comment_id = req_str(&args, "comment_id")?;
                    backend
                        .dispatch_raw(NotraCommand::DeleteComment { comment_id })
                        .await?
                }
                other => {
                    anyhow::bail!("Unknown comments action '{other}'. Use list|add|resolve|delete.")
                }
            }
        }
        "notra_snapshots" => {
            let action = req_str(&args, "action")?;
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            match action.as_str() {
                "list" => {
                    let raw_page = req_str(&args, "page_id")?;
                    let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
                    backend
                        .dispatch_raw(NotraCommand::ListSnapshots { page_id })
                        .await?
                }
                "create" => {
                    let raw_page = req_str(&args, "page_id")?;
                    let page_id = backend.resolve_page_id(&ws_id, &raw_page, false).await?;
                    let label = args
                        .get("label")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string);
                    let author = args
                        .get("author")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                        .or_else(|| Some("Agent".to_string()));
                    backend
                        .dispatch_raw(NotraCommand::CreateSnapshot {
                            page_id,
                            label,
                            author,
                        })
                        .await?
                }
                "restore" => {
                    let snapshot_id = req_str(&args, "snapshot_id")?;
                    backend
                        .dispatch_raw(NotraCommand::RestoreSnapshot { snapshot_id })
                        .await?
                }
                other => anyhow::bail!("Unknown snapshots action '{other}'. Use list|create|restore."),
            }
        }
        "notra_knowledge_graph" => {
            let ws_id = backend.resolve_workspace_id(ws_opt).await?;
            backend
                .dispatch_raw(NotraCommand::GetKnowledgeGraph {
                    workspace_id: ws_id,
                })
                .await?
        }
        "notra_sync_status" => backend.dispatch_raw(NotraCommand::SyncStatus).await?,
        "notra_sync_now" => {
            if let Some(offline) = args.get("offline_mode").and_then(|v| v.as_bool()) {
                let status = backend
                    .dispatch_raw(NotraCommand::SetOfflineMode { offline })
                    .await?;
                if offline {
                    return Ok(serde_json::to_string_pretty(&status)?);
                }
            }
            backend.dispatch_raw(NotraCommand::SyncNow).await?
        }
        "notra_dispatch" => {
            let cmd = req_str(&args, "cmd")?;
            let inner_args = args.get("args").cloned();
            call_api_command(backend, &cmd, inner_args).await?
        }
        other => anyhow::bail!("Unknown tool '{other}'"),
    };

    Ok(serde_json::to_string_pretty(&out)?)
}

fn req_str(args: &Value, key: &str) -> anyhow::Result<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| anyhow::anyhow!("Missing required string argument `{key}`"))
}

async fn list_mcp_resources(backend: &NotraBackend) -> anyhow::Result<Vec<Value>> {
    let ws_id = backend.resolve_workspace_id(None).await?;
    let pages: Vec<Page> = backend
        .dispatch_typed(NotraCommand::ListPages {
            workspace_id: ws_id.clone(),
            include_deleted: false,
        })
        .await?;
    let dbs: Vec<Database> = backend
        .dispatch_typed(NotraCommand::ListDatabases {
            workspace_id: ws_id,
        })
        .await?;

    let mut resources = vec![json!({
        "uri": "notra://workspace/tree",
        "name": "Workspace Page Tree",
        "description": "Hierarchical page navigation tree for the active Notra workspace",
        "mimeType": "application/json"
    })];

    for p in pages {
        if p.database_id.is_some() {
            continue;
        }
        resources.push(json!({
            "uri": format!("notra://page/{}", p.id),
            "name": p.title,
            "description": format!("Notra page '{}'", p.title),
            "mimeType": "text/markdown"
        }));
    }

    for db in dbs {
        resources.push(json!({
            "uri": format!("notra://database/{}", db.id),
            "name": format!("Database: {}", db.title),
            "description": format!("Relational database '{}' ({} columns)", db.title, db.properties.len()),
            "mimeType": "application/json"
        }));
    }

    Ok(resources)
}

async fn read_mcp_resource(backend: &NotraBackend, uri: &str) -> anyhow::Result<Vec<Value>> {
    if uri == "notra://workspace/tree" {
        let ws_id = backend.resolve_workspace_id(None).await?;
        let tree = backend
            .dispatch_raw(NotraCommand::GetPageTree {
                workspace_id: ws_id,
            })
            .await?;
        return Ok(vec![json!({
            "uri": uri,
            "mimeType": "application/json",
            "text": serde_json::to_string_pretty(&tree)?
        })]);
    }
    if let Some(page_id) = uri.strip_prefix("notra://page/") {
        let md_val = backend
            .dispatch_raw(NotraCommand::ExportPageMarkdown {
                page_id: page_id.to_string(),
            })
            .await?;
        let markdown = md_val["markdown"].as_str().unwrap_or_default();
        return Ok(vec![json!({
            "uri": uri,
            "mimeType": "text/markdown",
            "text": markdown
        })]);
    }
    if let Some(db_id) = uri.strip_prefix("notra://database/") {
        let res = backend
            .dispatch_raw(NotraCommand::QueryDatabase {
                database_id: db_id.to_string(),
                view_id: None,
                filter: None,
                sorts: None,
            })
            .await?;
        return Ok(vec![json!({
            "uri": uri,
            "mimeType": "application/json",
            "text": serde_json::to_string_pretty(&res)?
        })]);
    }
    anyhow::bail!("Unknown Notra resource URI: {uri}")
}

fn mcp_prompts() -> Vec<Value> {
    vec![
        json!({
            "name": "workspace_briefing",
            "description": "Summarize the active Notra workspace pages, databases, and pending sync state",
            "arguments": []
        }),
        json!({
            "name": "draft_meeting_notes",
            "description": "Draft structured Markdown meeting notes ready to save with notra_create_page",
            "arguments": [
                { "name": "topic", "description": "Meeting title or topic", "required": true }
            ]
        }),
        json!({
            "name": "triage_database_tasks",
            "description": "Review rows in a Notra database and propose status/priority updates",
            "arguments": [
                { "name": "database_id", "description": "Database title or UUID", "required": true }
            ]
        }),
    ]
}

async fn get_mcp_prompt(backend: &NotraBackend, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "workspace_briefing" => {
            let ws_id = backend.resolve_workspace_id(None).await?;
            let tree = backend
                .dispatch_raw(NotraCommand::GetPageTree {
                    workspace_id: ws_id.clone(),
                })
                .await?;
            let status = backend.dispatch_raw(NotraCommand::SyncStatus).await?;
            let text = format!(
                "Provide a concise briefing of this Notra workspace.\n\nSync Status:\n{}\n\nPage Tree:\n{}",
                serde_json::to_string_pretty(&status)?,
                serde_json::to_string_pretty(&tree)?
            );
            Ok(json!({
                "description": "Workspace status & page overview",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "draft_meeting_notes" => {
            let topic = args
                .get("topic")
                .and_then(|v| v.as_str())
                .unwrap_or("Team Sync");
            let text = format!(
                "Draft structured Markdown meeting notes for '{topic}' (Agenda, Discussion, Action Items as `- [ ]` checkboxes) and save them into Notra using `notra_create_page`."
            );
            Ok(json!({
                "description": "Meeting notes template prompt",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "triage_database_tasks" => {
            let ws_id = backend.resolve_workspace_id(None).await?;
            let raw_db = args
                .get("database_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let db_id = backend.resolve_database_id(&ws_id, raw_db).await?;
            let data = backend
                .dispatch_raw(NotraCommand::QueryDatabase {
                    database_id: db_id,
                    view_id: None,
                    filter: None,
                    sorts: None,
                })
                .await?;
            let text = format!(
                "Review the tasks in this Notra database and propose updates using `notra_update_database_row`:\n\n{}",
                serde_json::to_string_pretty(&data)?
            );
            Ok(json!({
                "description": "Database task triage prompt",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        other => anyhow::bail!("Unknown prompt '{other}'"),
    }
}

fn mcp_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "notra_list_workspaces",
            "description": "List all Notra workspaces.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "notra_list_pages",
            "description": "List pages (or hierarchical page tree) in a Notra workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace_id": { "type": "string" },
                    "tree": { "type": "boolean", "description": "Return nested sidebar tree when true" },
                    "include_deleted": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "notra_search",
            "description": "Offline SQLite FTS5 full-text search across pages, blocks, and database rows.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "workspace_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }
        }),
        json!({
            "name": "notra_get_page",
            "description": "Read a page by ID or title as clean Markdown (default) or full JSON PageBundle.",
            "inputSchema": {
                "type": "object",
                "required": ["page_id"],
                "properties": {
                    "page_id": { "type": "string", "description": "Page UUID, UUID prefix, or exact/unique title" },
                    "format": { "type": "string", "enum": ["markdown", "json"], "default": "markdown" },
                    "include_backlinks": { "type": "boolean", "default": true },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_create_page",
            "description": "Create a new Notra page, optionally populating its body from Markdown.",
            "inputSchema": {
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": { "type": "string" },
                    "markdown": { "type": "string" },
                    "icon": { "type": "string", "description": "Emoji icon" },
                    "parent_id": { "type": "string", "description": "Parent page ID or title" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_update_page",
            "description": "Update page metadata (title/icon/favorite/parent) or edit body via append_markdown, replace_markdown, or targeted replace_old/replace_new.",
            "inputSchema": {
                "type": "object",
                "required": ["page_id"],
                "properties": {
                    "page_id": { "type": "string" },
                    "title": { "type": "string" },
                    "icon": { "type": "string" },
                    "is_favorite": { "type": "boolean" },
                    "parent_id": { "type": ["string", "null"] },
                    "append_markdown": { "type": "string" },
                    "replace_markdown": { "type": "string" },
                    "replace_old": { "type": "string" },
                    "replace_new": { "type": "string" },
                    "replace_all": { "type": "boolean" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_delete_page",
            "description": "Move a page to Trash (default), restore from Trash (restore=true), or purge permanently (purge=true).",
            "inputSchema": {
                "type": "object",
                "required": ["page_id"],
                "properties": {
                    "page_id": { "type": "string" },
                    "restore": { "type": "boolean" },
                    "purge": { "type": "boolean" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_append_block",
            "description": "Append a typed block (paragraph, heading_1..3, bulleted_list, numbered_list, todo, toggle, quote, callout, code, divider) to a page.",
            "inputSchema": {
                "type": "object",
                "required": ["page_id", "block_type"],
                "properties": {
                    "page_id": { "type": "string" },
                    "block_type": { "type": "string" },
                    "text": { "type": "string" },
                    "language": { "type": "string" },
                    "checked": { "type": "boolean" },
                    "icon": { "type": "string" },
                    "parent_block_id": { "type": "string" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_list_databases",
            "description": "List all relational databases in the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": { "workspace_id": { "type": "string" } }
            }
        }),
        json!({
            "name": "notra_query_database",
            "description": "Query a database by ID or title (returns schema, views, computed Formula/Rollup rows, and footer aggregations).",
            "inputSchema": {
                "type": "object",
                "required": ["database_id"],
                "properties": {
                    "database_id": { "type": "string" },
                    "view_id": { "type": "string" },
                    "filter": { "type": "object" },
                    "sorts": { "type": "array" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_create_database_row",
            "description": "Insert a row into a Notra database using schema-aware property names and plain JSON values.",
            "inputSchema": {
                "type": "object",
                "required": ["database_id", "properties"],
                "properties": {
                    "database_id": { "type": "string" },
                    "properties": { "type": "object", "description": "Map of column name/ID to plain value (e.g. {\"Name\":\"Ship CLI\",\"Status\":\"In progress\",\"Points\":5})" },
                    "icon": { "type": "string" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_update_database_row",
            "description": "Update typed cells on an existing database row using column names and plain JSON values.",
            "inputSchema": {
                "type": "object",
                "required": ["database_id", "row_id", "properties"],
                "properties": {
                    "database_id": { "type": "string" },
                    "row_id": { "type": "string" },
                    "properties": { "type": "object" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_comments",
            "description": "List, add, resolve, or delete page/block comments.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "add", "resolve", "delete"] },
                    "page_id": { "type": "string" },
                    "block_id": { "type": "string" },
                    "comment_id": { "type": "string" },
                    "author": { "type": "string" },
                    "body": { "type": "string" },
                    "resolved": { "type": "boolean" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_snapshots",
            "description": "List, create, or restore page version history snapshots.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "create", "restore"] },
                    "page_id": { "type": "string" },
                    "snapshot_id": { "type": "string" },
                    "label": { "type": "string" },
                    "author": { "type": "string" },
                    "workspace_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "notra_knowledge_graph",
            "description": "Fetch workspace knowledge graph nodes and hierarchy/mention edges.",
            "inputSchema": {
                "type": "object",
                "properties": { "workspace_id": { "type": "string" } }
            }
        }),
        json!({
            "name": "notra_sync_status",
            "description": "Get offline/online state, pending op-log count, conflicts count, and Neon DB status.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "notra_sync_now",
            "description": "Toggle offline mode and/or run a bidirectional HLC sync with Neon DB.",
            "inputSchema": {
                "type": "object",
                "properties": { "offline_mode": { "type": "boolean" } }
            }
        }),
        json!({
            "name": "notra_dispatch",
            "description": "Raw NotraCommand RPC escape hatch supporting all 49 engine commands.",
            "inputSchema": {
                "type": "object",
                "required": ["cmd"],
                "properties": {
                    "cmd": { "type": "string" },
                    "args": { "type": "object" }
                }
            }
        }),
    ]
}

pub fn print_mcp_config(
    client: &str,
    db: Option<&Path>,
    live: bool,
    server: Option<&str>,
) -> anyhow::Result<()> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(ToString::to_string))
        .unwrap_or_else(|| "notra".to_string());

    let mut args = Vec::new();
    if let Some(url) = server {
        args.push("--server".to_string());
        args.push(url.to_string());
    } else if live {
        args.push("--live".to_string());
    } else if let Some(db_path) = db {
        args.push("--db".to_string());
        args.push(db_path.display().to_string());
    } else {
        let resolved = resolve_default_db_path();
        args.push("--db".to_string());
        args.push(resolved.display().to_string());
    }
    args.push("mcp".to_string());

    let mcp_entry = json!({
        "command": exe,
        "args": args
    });

    match client.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            println!("# Claude Code CLI:");
            println!(
                "claude mcp add notra -- \"{}\" {}",
                exe,
                args.iter()
                    .map(|a| if a.contains(' ') {
                        format!("\"{a}\"")
                    } else {
                        a.clone()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            println!("\n# Claude Desktop (~/Library/Application Support/Claude/claude_desktop_config.json):");
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "mcpServers": { "notra": mcp_entry } }))?
            );
        }
        "cursor" => {
            println!("# Cursor (.cursor/mcp.json):");
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "mcpServers": { "notra": mcp_entry } }))?
            );
        }
        _ => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "mcpServers": { "notra": mcp_entry } }))?
            );
        }
    }
    Ok(())
}
