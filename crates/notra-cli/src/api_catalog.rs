use crate::client::NotraBackend;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ApiCommandSpec {
    pub cmd: &'static str,
    pub group: &'static str,
    pub summary: &'static str,
    pub args_example: &'static str,
}

pub const API_COMMANDS: &[ApiCommandSpec] = &[
    // Workspaces
    ApiCommandSpec {
        cmd: "ensure_seeded",
        group: "workspace",
        summary: "Ensure starter demo workspace exists and return it",
        args_example: "{}",
    },
    ApiCommandSpec {
        cmd: "list_workspaces",
        group: "workspace",
        summary: "List all active workspaces",
        args_example: "{}",
    },
    ApiCommandSpec {
        cmd: "create_workspace",
        group: "workspace",
        summary: "Create a new workspace",
        args_example: r#"{"name":"Engineering","icon":"🛠️","description":null}"#,
    },
    ApiCommandSpec {
        cmd: "update_workspace",
        group: "workspace",
        summary: "Update workspace metadata",
        args_example: r#"{"id":"<ws_id>","name":"New Name"}"#,
    },
    // Pages
    ApiCommandSpec {
        cmd: "list_pages",
        group: "page",
        summary: "List pages in a workspace",
        args_example: r#"{"workspace_id":"<ws_id>","include_deleted":false}"#,
    },
    ApiCommandSpec {
        cmd: "get_page_tree",
        group: "page",
        summary: "Get hierarchical sidebar page tree",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "list_trash",
        group: "page",
        summary: "List soft-deleted pages in Trash",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "get_page_bundle",
        group: "page",
        summary: "Get full page with blocks, breadcrumbs, backlinks, comments, and inline DBs",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "create_page",
        group: "page",
        summary: "Create a page (with optional initial blocks)",
        args_example: r#"{"workspace_id":"<ws_id>","parent_id":null,"title":"Spec","icon":null,"cover":null,"initial_blocks":null}"#,
    },
    ApiCommandSpec {
        cmd: "update_page",
        group: "page",
        summary: "Patch page title, icon, favorite, template, or parent",
        args_example: r#"{"page_id":"<page_id>","patch":{"title":"Updated"}}"#,
    },
    ApiCommandSpec {
        cmd: "duplicate_page",
        group: "page",
        summary: "Duplicate a page and its blocks",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "soft_delete_page",
        group: "page",
        summary: "Move a page to Trash",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "restore_page",
        group: "page",
        summary: "Restore a page from Trash",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "purge_page",
        group: "page",
        summary: "Permanently delete a page",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    // Blocks
    ApiCommandSpec {
        cmd: "list_blocks",
        group: "block",
        summary: "List all blocks on a page",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "create_block",
        group: "block",
        summary: "Create a typed block on a page",
        args_example: r#"{"page_id":"<page_id>","parent_block_id":null,"after_block_id":null,"before_block_id":null,"content":{"type":"paragraph","rich_text":[{"text":"Hello"}]}}"#,
    },
    ApiCommandSpec {
        cmd: "update_block",
        group: "block",
        summary: "Patch a block content/parent/position",
        args_example: r#"{"block_id":"<block_id>","patch":{"content":{"type":"todo","rich_text":[{"text":"Done"}],"checked":true}}}"#,
    },
    ApiCommandSpec {
        cmd: "move_block",
        group: "block",
        summary: "Move or reparent a block using fractional indexing",
        args_example: r#"{"block_id":"<block_id>","target_page_id":null,"target_parent_block_id":null,"after_block_id":null,"before_block_id":null}"#,
    },
    ApiCommandSpec {
        cmd: "delete_block",
        group: "block",
        summary: "Soft-delete a block",
        args_example: r#"{"block_id":"<block_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "duplicate_block",
        group: "block",
        summary: "Duplicate a block after itself",
        args_example: r#"{"block_id":"<block_id>"}"#,
    },
    // Databases
    ApiCommandSpec {
        cmd: "list_databases",
        group: "database",
        summary: "List all relational databases in a workspace",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "get_database",
        group: "database",
        summary: "Fetch database schema (properties + views)",
        args_example: r#"{"database_id":"<db_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "create_database",
        group: "database",
        summary: "Create a new relational database",
        args_example: r#"{"workspace_id":"<ws_id>","page_id":null,"title":"Tasks","icon":"🗃️","properties":null,"views":null}"#,
    },
    ApiCommandSpec {
        cmd: "update_database",
        group: "database",
        summary: "Update database title, icon, properties, or views",
        args_example: r#"{"database_id":"<db_id>","patch":{"title":"Renamed DB"}}"#,
    },
    ApiCommandSpec {
        cmd: "create_database_row",
        group: "database",
        summary: "Create a typed row (and backing page) in a database",
        args_example: r#"{"database_id":"<db_id>","properties":{"title":{"type":"title","value":"Item"}},"icon":null}"#,
    },
    ApiCommandSpec {
        cmd: "update_database_row",
        group: "database",
        summary: "Update typed cell properties on a database row",
        args_example: r#"{"row_id":"<row_id>","properties":{"status":{"type":"status","value":"Done"}},"position":null}"#,
    },
    ApiCommandSpec {
        cmd: "delete_database_row",
        group: "database",
        summary: "Soft-delete a database row",
        args_example: r#"{"row_id":"<row_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "query_database",
        group: "database",
        summary: "Query a database with view, filters, sorts, formulas, rollups, and aggregations",
        args_example: r#"{"database_id":"<db_id>","view_id":null,"filter":null,"sorts":null}"#,
    },
    // Comments
    ApiCommandSpec {
        cmd: "list_comments",
        group: "comment",
        summary: "List comments on a page",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "add_comment",
        group: "comment",
        summary: "Add a page or inline block comment",
        args_example: r#"{"page_id":"<page_id>","block_id":null,"parent_comment_id":null,"author":"Agent","body":"Looks good"}"#,
    },
    ApiCommandSpec {
        cmd: "resolve_comment",
        group: "comment",
        summary: "Resolve or reopen a comment thread",
        args_example: r#"{"comment_id":"<comment_id>","resolved":true}"#,
    },
    ApiCommandSpec {
        cmd: "delete_comment",
        group: "comment",
        summary: "Soft-delete a comment",
        args_example: r#"{"comment_id":"<comment_id>"}"#,
    },
    // Snapshots
    ApiCommandSpec {
        cmd: "create_snapshot",
        group: "snapshot",
        summary: "Capture an immutable page version snapshot",
        args_example: r#"{"page_id":"<page_id>","label":"Before agent edit","author":"Agent"}"#,
    },
    ApiCommandSpec {
        cmd: "list_snapshots",
        group: "snapshot",
        summary: "List version snapshots for a page",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "restore_snapshot",
        group: "snapshot",
        summary: "Restore a page from a version snapshot",
        args_example: r#"{"snapshot_id":"<snapshot_id>"}"#,
    },
    // Templates
    ApiCommandSpec {
        cmd: "list_templates",
        group: "template",
        summary: "List built-in and custom page templates",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "apply_template",
        group: "template",
        summary: "Instantiate a template as a new page",
        args_example: r#"{"workspace_id":"<ws_id>","parent_id":null,"template_id":"<template_id>"}"#,
    },
    // Search, Graph & Import/Export
    ApiCommandSpec {
        cmd: "search",
        group: "search",
        summary: "Full-text FTS5 search across pages, blocks, and database rows",
        args_example: r#"{"workspace_id":"<ws_id>","query":"Neon","limit":20}"#,
    },
    ApiCommandSpec {
        cmd: "get_backlinks",
        group: "search",
        summary: "List incoming page backlinks",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "get_knowledge_graph",
        group: "search",
        summary: "Get workspace knowledge graph nodes and edges",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "export_page_markdown",
        group: "export",
        summary: "Export a page and its blocks to GitHub-Flavored Markdown",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "export_page_html",
        group: "export",
        summary: "Export a page to standalone HTML",
        args_example: r#"{"page_id":"<page_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "export_workspace_json",
        group: "export",
        summary: "Export entire workspace as JSON",
        args_example: r#"{"workspace_id":"<ws_id>"}"#,
    },
    ApiCommandSpec {
        cmd: "import_markdown",
        group: "import",
        summary: "Import Markdown text into a new page",
        args_example: r##"{"workspace_id":"<ws_id>","parent_id":null,"fallback_title":"Imported","markdown":"# Heading\nBody"}"##,
    },
    // Sync
    ApiCommandSpec {
        cmd: "sync_status",
        group: "sync",
        summary: "Get local outbox & Neon cloud sync status",
        args_example: "{}",
    },
    ApiCommandSpec {
        cmd: "sync_now",
        group: "sync",
        summary: "Run bidirectional HLC sync cycle with Neon DB",
        args_example: "{}",
    },
    ApiCommandSpec {
        cmd: "set_offline_mode",
        group: "sync",
        summary: "Toggle offline mode on/off",
        args_example: r#"{"offline":true}"#,
    },
    ApiCommandSpec {
        cmd: "list_conflicts",
        group: "sync",
        summary: "List HLC LWW sync conflict audit log",
        args_example: r#"{"limit":50}"#,
    },
    ApiCommandSpec {
        cmd: "clear_conflicts",
        group: "sync",
        summary: "Clear resolved conflict audit entries",
        args_example: "{}",
    },
    ApiCommandSpec {
        cmd: "list_recent_ops",
        group: "sync",
        summary: "Inspect recent HLC sync outbox operations",
        args_example: r#"{"limit":50}"#,
    },
    ApiCommandSpec {
        cmd: "test_cloud_connection",
        group: "sync",
        summary: "Test connectivity to configured Neon DB transport",
        args_example: "{}",
    },
];

pub fn list_api_commands(filter: Option<&str>) -> Vec<&'static ApiCommandSpec> {
    let q = filter.map(|s| s.trim().to_lowercase());
    API_COMMANDS
        .iter()
        .filter(|spec| match &q {
            None => true,
            Some(f) if f.is_empty() => true,
            Some(f) => {
                spec.cmd.contains(f.as_str())
                    || spec.group.contains(f.as_str())
                    || spec.summary.to_lowercase().contains(f.as_str())
            }
        })
        .collect()
}

pub async fn call_api_command(
    backend: &NotraBackend,
    cmd_name: &str,
    args: Option<serde_json::Value>,
) -> anyhow::Result<serde_json::Value> {
    let payload = match args {
        Some(serde_json::Value::Null) | None => serde_json::json!({ "cmd": cmd_name }),
        Some(serde_json::Value::Object(map)) if map.is_empty() => {
            // Commands with no args ignore empty args map if omitted, or deserialize unit variant cleanly
            // when args is omitted; check whether unit variant or struct variant expects args.
            if is_unit_command(cmd_name) {
                serde_json::json!({ "cmd": cmd_name })
            } else {
                serde_json::json!({ "cmd": cmd_name, "args": map })
            }
        }
        Some(v) => serde_json::json!({ "cmd": cmd_name, "args": v }),
    };
    backend.dispatch_json_value(payload).await
}

fn is_unit_command(cmd_name: &str) -> bool {
    matches!(
        cmd_name,
        "ensure_seeded"
            | "list_workspaces"
            | "sync_status"
            | "sync_now"
            | "clear_conflicts"
            | "test_cloud_connection"
    )
}
