//! Generic Serializable Command/Response RPC Protocol.
//!
//! Any native host (Swift/iOS/macOS, Kotlin/Android, C/C++, Tauri IPC, WASM,
//! Web HTTP/WS) can drive 100% of `NotraEngine` by sending JSON-encoded
//! `NotraCommand` payloads and receiving `NotraResponse` JSON — zero duplicated
//! business logic across native platforms!

use crate::engine::{CreateBlockInput, CreateDatabaseInput, CreatePageInput, NotraEngine};
use crate::model::{
    BlockPatch, DatabasePatch, FilterGroup, PageIcon, PagePatch, PropertyValue, SortRule,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum NotraCommand {
    Local {
        operation: crate::LocalCommand,
    },
    // Workspaces
    EnsureSeeded,
    ListWorkspaces,
    CreateWorkspace {
        name: String,
        icon: Option<String>,
        description: Option<String>,
    },
    UpdateWorkspace {
        id: String,
        name: Option<String>,
        icon: Option<Option<String>>,
        description: Option<Option<String>>,
    },

    // Pages
    ListPages {
        workspace_id: String,
        #[serde(default)]
        include_deleted: bool,
    },
    GetPageTree {
        workspace_id: String,
    },
    ListTrash {
        workspace_id: String,
    },
    GetPageBundle {
        page_id: String,
    },
    CreatePage(CreatePageInput),
    UpdatePage {
        page_id: String,
        patch: PagePatch,
    },
    DuplicatePage {
        page_id: String,
    },
    SoftDeletePage {
        page_id: String,
    },
    RestorePage {
        page_id: String,
    },
    PurgePage {
        page_id: String,
    },

    // Blocks
    ListBlocks {
        page_id: String,
    },
    CreateBlock(CreateBlockInput),
    UpdateBlock {
        block_id: String,
        patch: BlockPatch,
    },
    MoveBlock {
        block_id: String,
        target_page_id: Option<String>,
        target_parent_block_id: Option<String>,
        after_block_id: Option<String>,
        before_block_id: Option<String>,
    },
    DeleteBlock {
        block_id: String,
    },
    DuplicateBlock {
        block_id: String,
    },

    // Databases
    ListDatabases {
        workspace_id: String,
    },
    GetDatabase {
        database_id: String,
    },
    CreateDatabase(CreateDatabaseInput),
    UpdateDatabase {
        database_id: String,
        patch: DatabasePatch,
    },
    CreateDatabaseRow {
        database_id: String,
        properties: BTreeMap<String, PropertyValue>,
        icon: Option<PageIcon>,
    },
    UpdateDatabaseRow {
        row_id: String,
        properties: BTreeMap<String, PropertyValue>,
        position: Option<String>,
    },
    DeleteDatabaseRow {
        row_id: String,
    },
    QueryDatabase {
        database_id: String,
        view_id: Option<String>,
        filter: Option<FilterGroup>,
        sorts: Option<Vec<SortRule>>,
    },

    // Comments
    ListComments {
        page_id: String,
    },
    AddComment {
        page_id: String,
        block_id: Option<String>,
        parent_comment_id: Option<String>,
        author: String,
        body: String,
    },
    ResolveComment {
        comment_id: String,
        resolved: bool,
    },
    DeleteComment {
        comment_id: String,
    },

    // Snapshots / Version History
    CreateSnapshot {
        page_id: String,
        label: Option<String>,
        author: Option<String>,
    },
    ListSnapshots {
        page_id: String,
    },
    RestoreSnapshot {
        snapshot_id: String,
    },

    // Templates
    ListTemplates {
        workspace_id: String,
    },
    ApplyTemplate {
        workspace_id: String,
        parent_id: Option<String>,
        template_id: String,
    },

    // Search, Graph, Import/Export
    Search {
        workspace_id: String,
        query: String,
        #[serde(default = "default_search_limit")]
        limit: usize,
    },
    GetBacklinks {
        page_id: String,
    },
    GetKnowledgeGraph {
        workspace_id: String,
    },
    ExportPageMarkdown {
        page_id: String,
    },
    ExportPageHtml {
        page_id: String,
    },
    ExportWorkspaceJson {
        workspace_id: String,
    },
    ImportMarkdown {
        workspace_id: String,
        parent_id: Option<String>,
        fallback_title: String,
        markdown: String,
    },

    // Sync
    SyncStatus,
    SyncNow,
    SetOfflineMode {
        offline: bool,
    },
    ListConflicts {
        #[serde(default = "default_list_limit")]
        limit: usize,
    },
    ClearConflicts,
    ListRecentOps {
        #[serde(default = "default_list_limit")]
        limit: usize,
    },
    TestCloudConnection,
}

fn default_search_limit() -> usize {
    30
}

fn default_list_limit() -> usize {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotraResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl NotraResponse {
    pub fn success<T: Serialize>(val: T) -> Self {
        match serde_json::to_value(val) {
            Ok(data) => Self {
                ok: true,
                data: Some(data),
                error: None,
            },
            Err(e) => Self::err(e.to_string()),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(msg.into()),
        }
    }
}

/// Dispatches any `NotraCommand` against `NotraEngine` and returns a uniform `NotraResponse`.
pub fn dispatch_command(
    engine: &NotraEngine,
    cmd: NotraCommand,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = NotraResponse> + Send + '_>> {
    Box::pin(async move {
        let _command_lock = engine.command_lock.lock().await;
        let events = match engine.stage_events() {
            Ok(events) => events,
            Err(error) => return NotraResponse::err(error.to_string()),
        };
        let mut transaction = if matches!(&cmd, NotraCommand::Local { .. }) {
            None
        } else {
            match engine.store().begin_transaction() {
                Ok(transaction) => Some(transaction),
                Err(error) => return NotraResponse::err(error.to_string()),
            }
        };
        let result: crate::error::Result<serde_json::Value> = async {
            match cmd {
                NotraCommand::Local { operation } => engine.store().local_command(operation),
                NotraCommand::EnsureSeeded => {
                    Ok(serde_json::to_value(engine.ensure_seeded().await?)?)
                }
                NotraCommand::ListWorkspaces => {
                    Ok(serde_json::to_value(engine.list_workspaces().await?)?)
                }
                NotraCommand::CreateWorkspace {
                    name,
                    icon,
                    description,
                } => Ok(serde_json::to_value(
                    engine.create_workspace(name, icon, description).await?,
                )?),
                NotraCommand::UpdateWorkspace {
                    id,
                    name,
                    icon,
                    description,
                } => Ok(serde_json::to_value(
                    engine
                        .update_workspace(&id, name, icon, description)
                        .await?,
                )?),
                NotraCommand::ListPages {
                    workspace_id,
                    include_deleted,
                } => Ok(serde_json::to_value(
                    engine.list_pages(&workspace_id, include_deleted).await?,
                )?),
                NotraCommand::GetPageTree { workspace_id } => Ok(serde_json::to_value(
                    engine.get_page_tree(&workspace_id).await?,
                )?),
                NotraCommand::ListTrash { workspace_id } => Ok(serde_json::to_value(
                    engine.list_trash(&workspace_id).await?,
                )?),
                NotraCommand::GetPageBundle { page_id } => Ok(serde_json::to_value(
                    engine.get_page_bundle(&page_id).await?,
                )?),
                NotraCommand::CreatePage(input) => {
                    Ok(serde_json::to_value(engine.create_page(input).await?)?)
                }
                NotraCommand::UpdatePage { page_id, patch } => Ok(serde_json::to_value(
                    engine.update_page(&page_id, patch).await?,
                )?),
                NotraCommand::DuplicatePage { page_id } => Ok(serde_json::to_value(
                    engine.duplicate_page(&page_id).await?,
                )?),
                NotraCommand::SoftDeletePage { page_id } => Ok(serde_json::to_value(
                    engine.soft_delete_page(&page_id).await?,
                )?),
                NotraCommand::RestorePage { page_id } => {
                    Ok(serde_json::to_value(engine.restore_page(&page_id).await?)?)
                }
                NotraCommand::PurgePage { page_id } => {
                    engine.purge_page(&page_id).await?;
                    Ok(serde_json::json!({ "purged": true }))
                }
                NotraCommand::ListBlocks { page_id } => {
                    Ok(serde_json::to_value(engine.list_blocks(&page_id).await?)?)
                }
                NotraCommand::CreateBlock(input) => {
                    Ok(serde_json::to_value(engine.create_block(input).await?)?)
                }
                NotraCommand::UpdateBlock { block_id, patch } => Ok(serde_json::to_value(
                    engine.update_block(&block_id, patch).await?,
                )?),
                NotraCommand::MoveBlock {
                    block_id,
                    target_page_id,
                    target_parent_block_id,
                    after_block_id,
                    before_block_id,
                } => Ok(serde_json::to_value(
                    engine
                        .move_block(
                            &block_id,
                            target_page_id,
                            target_parent_block_id,
                            after_block_id,
                            before_block_id,
                        )
                        .await?,
                )?),
                NotraCommand::DeleteBlock { block_id } => {
                    Ok(serde_json::to_value(engine.delete_block(&block_id).await?)?)
                }
                NotraCommand::DuplicateBlock { block_id } => Ok(serde_json::to_value(
                    engine.duplicate_block(&block_id).await?,
                )?),
                NotraCommand::ListDatabases { workspace_id } => Ok(serde_json::to_value(
                    engine.list_databases(&workspace_id).await?,
                )?),
                NotraCommand::GetDatabase { database_id } => Ok(serde_json::to_value(
                    engine.get_database(&database_id).await?,
                )?),
                NotraCommand::CreateDatabase(input) => {
                    Ok(serde_json::to_value(engine.create_database(input).await?)?)
                }
                NotraCommand::UpdateDatabase { database_id, patch } => Ok(serde_json::to_value(
                    engine.update_database(&database_id, patch).await?,
                )?),
                NotraCommand::CreateDatabaseRow {
                    database_id,
                    properties,
                    icon,
                } => Ok(serde_json::to_value(
                    engine
                        .create_database_row(&database_id, properties, icon)
                        .await?,
                )?),
                NotraCommand::UpdateDatabaseRow {
                    row_id,
                    properties,
                    position,
                } => Ok(serde_json::to_value(
                    engine
                        .update_database_row(&row_id, properties, position)
                        .await?,
                )?),
                NotraCommand::DeleteDatabaseRow { row_id } => {
                    engine.delete_database_row(&row_id).await?;
                    Ok(serde_json::json!({ "deleted": true }))
                }
                NotraCommand::QueryDatabase {
                    database_id,
                    view_id,
                    filter,
                    sorts,
                } => Ok(serde_json::to_value(
                    engine
                        .query_database(
                            &database_id,
                            view_id.as_deref(),
                            filter.as_ref(),
                            sorts.as_deref(),
                        )
                        .await?,
                )?),
                NotraCommand::ListComments { page_id } => {
                    Ok(serde_json::to_value(engine.list_comments(&page_id).await?)?)
                }
                NotraCommand::AddComment {
                    page_id,
                    block_id,
                    parent_comment_id,
                    author,
                    body,
                } => Ok(serde_json::to_value(
                    engine
                        .add_comment(&page_id, block_id, parent_comment_id, author, body)
                        .await?,
                )?),
                NotraCommand::ResolveComment {
                    comment_id,
                    resolved,
                } => Ok(serde_json::to_value(
                    engine.resolve_comment(&comment_id, resolved).await?,
                )?),
                NotraCommand::DeleteComment { comment_id } => {
                    engine.delete_comment(&comment_id).await?;
                    Ok(serde_json::json!({ "deleted": true }))
                }
                NotraCommand::CreateSnapshot {
                    page_id,
                    label,
                    author,
                } => Ok(serde_json::to_value(
                    engine.create_snapshot(&page_id, label, author).await?,
                )?),
                NotraCommand::ListSnapshots { page_id } => Ok(serde_json::to_value(
                    engine.list_snapshots(&page_id).await?,
                )?),
                NotraCommand::RestoreSnapshot { snapshot_id } => Ok(serde_json::to_value(
                    engine.restore_snapshot(&snapshot_id).await?,
                )?),
                NotraCommand::ListTemplates { workspace_id } => Ok(serde_json::to_value(
                    engine.list_templates(&workspace_id).await?,
                )?),
                NotraCommand::ApplyTemplate {
                    workspace_id,
                    parent_id,
                    template_id,
                } => Ok(serde_json::to_value(
                    engine
                        .apply_template(&workspace_id, parent_id, &template_id)
                        .await?,
                )?),
                NotraCommand::Search {
                    workspace_id,
                    query,
                    limit,
                } => Ok(serde_json::to_value(
                    engine.search(&workspace_id, &query, limit).await?,
                )?),
                NotraCommand::GetBacklinks { page_id } => {
                    Ok(serde_json::to_value(engine.get_backlinks(&page_id).await?)?)
                }
                NotraCommand::GetKnowledgeGraph { workspace_id } => Ok(serde_json::to_value(
                    engine.get_knowledge_graph(&workspace_id).await?,
                )?),
                NotraCommand::ExportPageMarkdown { page_id } => {
                    let md = engine.export_page_markdown(&page_id).await?;
                    Ok(serde_json::json!({ "markdown": md }))
                }
                NotraCommand::ExportPageHtml { page_id } => {
                    let html = engine.export_page_html(&page_id).await?;
                    Ok(serde_json::json!({ "html": html }))
                }
                NotraCommand::ExportWorkspaceJson { workspace_id } => {
                    engine.export_workspace_json(&workspace_id).await
                }
                NotraCommand::ImportMarkdown {
                    workspace_id,
                    parent_id,
                    fallback_title,
                    markdown,
                } => Ok(serde_json::to_value(
                    engine
                        .import_markdown(&workspace_id, parent_id, fallback_title, &markdown)
                        .await?,
                )?),
                NotraCommand::SyncStatus => Ok(serde_json::to_value(engine.sync_status().await?)?),
                NotraCommand::SyncNow => Err(crate::NotraError::InvalidInput(
                    "Cloud sync has been removed. Use file backups.".into(),
                )),
                NotraCommand::SetOfflineMode { offline } => {
                    engine.set_offline_mode(offline);
                    Ok(serde_json::to_value(engine.sync_status().await?)?)
                }
                NotraCommand::ListConflicts { limit } => {
                    Ok(serde_json::to_value(engine.list_conflicts(limit).await?)?)
                }
                NotraCommand::ClearConflicts => {
                    engine.clear_conflicts().await?;
                    Ok(serde_json::json!({ "cleared": true }))
                }
                NotraCommand::ListRecentOps { limit } => {
                    Ok(serde_json::to_value(engine.list_recent_ops(limit).await?)?)
                }
                NotraCommand::TestCloudConnection => Err(crate::NotraError::InvalidInput(
                    "Cloud sync has been removed. Use file backups.".into(),
                )),
            }
        }
        .await;

        let result = result.and_then(|data| {
            if let Some(transaction) = transaction.as_mut() {
                transaction.commit()?;
            }
            Ok(data)
        });
        match result {
            Ok(data) => {
                events.commit();
                NotraResponse {
                    ok: true,
                    data: Some(data),
                    error: None,
                }
            }
            Err(e) => NotraResponse::err(e.to_string()),
        }
    })
}
