//! High-level platform-agnostic `NotraEngine` facade.
//!
//! Every client — Web Server, macOS/iOS Swift, Android Kotlin, Tauri Desktop,
//! WASM, or CLI — interacts through `NotraEngine` (directly or via `protocol::NotraCommand`).

use crate::error::{NotraError, Result};
use crate::fractional_index::generate_key_between;
use crate::hlc::{Hlc, HlcClock};
use crate::markdown::{export_page_to_html, export_page_to_markdown, parse_markdown_to_blocks};
use crate::model::*;
use crate::query::{execute_database_query, title_property_id};
use crate::seed::{builtin_templates, seed_demo_workspace};
use crate::sync_engine::{
    run_sync_cycle, META_DEVICE_ID, META_LAST_HLC, META_LAST_SERVER_SEQ, META_LAST_SYNCED_AT,
};
use crate::traits::{CloudSyncTransport, LocalStore};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageBundle {
    pub page: Page,
    pub blocks: Vec<Block>,
    /// Mirrored blocks referenced by any SyncedBlock on this page (`source_block_id -> children`).
    pub synced_sources: HashMap<String, Vec<Block>>,
    pub breadcrumbs: Vec<PageBreadcrumb>,
    pub backlinks: Vec<BacklinkInfo>,
    pub comments: Vec<Comment>,
    pub inline_databases: Vec<Database>,
    pub word_count: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageBreadcrumb {
    pub id: String,
    pub title: String,
    pub icon: Option<PageIcon>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CreatePageInput {
    pub workspace_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub icon: Option<PageIcon>,
    pub cover: Option<PageCover>,
    pub initial_blocks: Option<Vec<BlockContent>>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CreateBlockInput {
    pub page_id: String,
    pub parent_block_id: Option<String>,
    pub after_block_id: Option<String>,
    pub before_block_id: Option<String>,
    pub content: BlockContent,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CreateDatabaseInput {
    pub workspace_id: String,
    pub page_id: Option<String>,
    pub title: String,
    pub icon: Option<String>,
    pub properties: Option<Vec<PropertySchema>>,
    pub views: Option<Vec<DatabaseView>>,
}

pub struct NotraEngine {
    pub(crate) command_lock: tokio::sync::Mutex<()>,
    store: Arc<dyn LocalStore>,
    transport: RwLock<Option<Arc<dyn CloudSyncTransport>>>,
    clock: Arc<HlcClock>,
    device_id: String,
    offline_mode: AtomicBool,
    sync_state: RwLock<SyncConnectionState>,
    last_error: RwLock<Option<String>>,
    event_tx: broadcast::Sender<NotraEvent>,
    staged_events: Mutex<Option<Vec<NotraEvent>>>,
}

pub(crate) struct CommandEvents<'a> {
    engine: &'a NotraEngine,
    committed: bool,
}

impl CommandEvents<'_> {
    pub(crate) fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for CommandEvents<'_> {
    fn drop(&mut self) {
        match self.engine.staged_events.lock() {
            Ok(mut buffer) => {
                if let Some(events) = buffer.take() {
                    if self.committed {
                        for event in events {
                            let _ = self.engine.event_tx.send(event);
                        }
                    }
                }
            }
            Err(error) => tracing::error!("Cannot finalize workspace events: {error}"),
        }
    }
}

impl NotraEngine {
    /// Initialize a `NotraEngine` backed by any `LocalStore` and optional `CloudSyncTransport`.
    pub async fn new(
        store: Arc<dyn LocalStore>,
        transport: Option<Arc<dyn CloudSyncTransport>>,
        device_id_override: Option<String>,
    ) -> Result<Self> {
        let device_id = match device_id_override {
            Some(id) => {
                store.set_sync_meta(META_DEVICE_ID, &id).await?;
                id
            }
            None => match store.get_sync_meta(META_DEVICE_ID).await? {
                Some(existing) => existing,
                None => {
                    let generated = format!("device-{}", &Uuid::new_v4().to_string()[..8]);
                    store.set_sync_meta(META_DEVICE_ID, &generated).await?;
                    generated
                }
            },
        };

        let clock = Arc::new(HlcClock::new(device_id.clone()));
        if let Some(last_hlc_str) = store.get_sync_meta(META_LAST_HLC).await? {
            if let Some(hlc) = Hlc::parse_sortable(&last_hlc_str) {
                clock.seed(&hlc);
            }
        }

        let initial_state = if transport.is_some() {
            SyncConnectionState::Idle
        } else {
            SyncConnectionState::Disconnected
        };
        let (event_tx, _) = broadcast::channel(512);

        Ok(Self {
            command_lock: tokio::sync::Mutex::new(()),
            store,
            transport: RwLock::new(transport),
            clock,
            device_id,
            offline_mode: AtomicBool::new(false),
            sync_state: RwLock::new(initial_state),
            last_error: RwLock::new(None),
            event_tx,
            staged_events: Mutex::new(None),
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn store(&self) -> &Arc<dyn LocalStore> {
        &self.store
    }

    pub async fn export_backup(&self) -> Result<Vec<u8>> {
        let _lock = self.command_lock.lock().await;
        self.store.export_backup()
    }

    pub async fn restore_backup(&self, bytes: &[u8]) -> Result<String> {
        let _lock = self.command_lock.lock().await;
        let recovery = self.store.restore_backup(bytes)?;
        if let Some(value) = self.store.get_sync_meta(META_LAST_HLC).await? {
            if let Some(hlc) = Hlc::parse_sortable(&value) {
                self.clock.seed(&hlc);
            }
        }
        Ok(recovery)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NotraEvent> {
        self.event_tx.subscribe()
    }

    fn emit(&self, event: NotraEvent) {
        match self.staged_events.lock() {
            Ok(mut buffer) => {
                if let Some(events) = buffer.as_mut() {
                    events.push(event);
                    return;
                }
            }
            Err(error) => {
                tracing::error!("Cannot publish workspace event: {error}");
                return;
            }
        }
        let _ = self.event_tx.send(event);
    }

    pub(crate) fn stage_events(&self) -> Result<CommandEvents<'_>> {
        let mut buffer = self.staged_events.lock().map_err(|error| {
            NotraError::Internal(format!("Cannot stage workspace events: {error}"))
        })?;
        *buffer = Some(Vec::new());
        Ok(CommandEvents {
            engine: self,
            committed: false,
        })
    }

    async fn tick(&self) -> Hlc {
        let hlc = self.clock.tick();
        let _ = self
            .store
            .set_sync_meta(META_LAST_HLC, &hlc.to_sortable_string())
            .await;
        hlc
    }

    async fn record_op(
        &self,
        workspace_id: &str,
        entity_type: EntityType,
        entity_id: &str,
        op_kind: OpKind,
        hlc: Hlc,
        payload: serde_json::Value,
    ) -> Result<()> {
        if self.transport.read().unwrap().is_none() {
            return Ok(());
        }
        let op = SyncOp {
            op_id: Uuid::new_v4().to_string(),
            server_seq: None,
            workspace_id: workspace_id.to_string(),
            device_id: self.device_id.clone(),
            entity_type,
            entity_id: entity_id.to_string(),
            op_kind,
            hlc,
            payload,
            created_at: Utc::now(),
            synced: false,
        };
        self.store.append_sync_op(&op).await
    }

    /// Seeds a rich Notion demo workspace if no workspaces currently exist.
    pub async fn ensure_seeded(&self) -> Result<Workspace> {
        let existing = self.list_workspaces().await?;
        if let Some(ws) = existing.into_iter().next() {
            return Ok(ws);
        }
        seed_demo_workspace(self).await
    }

    // =========================================================================
    // WORKSPACES
    // =========================================================================

    pub async fn create_workspace(
        &self,
        name: String,
        icon: Option<String>,
        description: Option<String>,
    ) -> Result<Workspace> {
        let hlc = self.tick().await;
        let mut ws = Workspace::new(Uuid::new_v4().to_string(), name, icon, hlc.clone());
        ws.description = description;
        self.store.upsert_workspace(&ws).await?;
        self.record_op(
            &ws.id,
            EntityType::Workspace,
            &ws.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&ws)?,
        )
        .await?;
        self.emit(NotraEvent::WorkspaceChanged {
            workspace_id: ws.id.clone(),
        });
        Ok(ws)
    }

    pub async fn get_workspace(&self, id: &str) -> Result<Workspace> {
        self.store
            .get_workspace(id)
            .await?
            .ok_or_else(|| NotraError::NotFound {
                entity: "workspace",
                id: id.to_string(),
            })
    }

    pub async fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let all = self.store.list_workspaces().await?;
        Ok(all.into_iter().filter(|w| w.deleted_at.is_none()).collect())
    }

    pub async fn update_workspace(
        &self,
        id: &str,
        name: Option<String>,
        icon: Option<Option<String>>,
        description: Option<Option<String>>,
    ) -> Result<Workspace> {
        let mut ws = self.get_workspace(id).await?;
        let hlc = self.tick().await;
        if let Some(n) = name {
            ws.name = n;
            ws.field_hlcs.insert("name".into(), hlc.clone());
        }
        if let Some(ic) = icon {
            ws.icon = ic;
            ws.field_hlcs.insert("icon".into(), hlc.clone());
        }
        if let Some(desc) = description {
            ws.description = desc;
            ws.field_hlcs.insert("description".into(), hlc.clone());
        }
        ws.updated_at = Utc::now();
        ws.updated_hlc = hlc.clone();
        self.store.upsert_workspace(&ws).await?;
        self.record_op(
            &ws.id,
            EntityType::Workspace,
            &ws.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&ws)?,
        )
        .await?;
        self.emit(NotraEvent::WorkspaceChanged {
            workspace_id: ws.id.clone(),
        });
        Ok(ws)
    }

    // =========================================================================
    // PAGES
    // =========================================================================

    pub async fn create_page(&self, input: CreatePageInput) -> Result<Page> {
        let siblings = self.store.list_pages(&input.workspace_id, false).await?;
        let last_pos = siblings
            .iter()
            .filter(|p| p.parent_id == input.parent_id && p.database_id.is_none())
            .map(|p| p.position.as_str())
            .max();
        let position = generate_key_between(last_pos, None);

        let hlc = self.tick().await;
        let mut page = Page::new(
            Uuid::new_v4().to_string(),
            input.workspace_id.clone(),
            input.parent_id,
            input.title,
            position,
            hlc.clone(),
        );
        page.icon = input.icon;
        page.cover = input.cover;

        self.store.upsert_page(&page).await?;
        self.record_op(
            &page.workspace_id,
            EntityType::Page,
            &page.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&page)?,
        )
        .await?;

        if let Some(initial) = input.initial_blocks {
            let mut prev_id: Option<String> = None;
            for content in initial {
                let b = self
                    .create_block(CreateBlockInput {
                        page_id: page.id.clone(),
                        parent_block_id: None,
                        after_block_id: prev_id,
                        before_block_id: None,
                        content,
                    })
                    .await?;
                prev_id = Some(b.id);
            }
        }

        self.emit(NotraEvent::PageChanged {
            workspace_id: page.workspace_id.clone(),
            page_id: page.id.clone(),
        });
        Ok(page)
    }

    pub async fn get_page(&self, page_id: &str) -> Result<Page> {
        self.store
            .get_page(page_id)
            .await?
            .ok_or_else(|| NotraError::NotFound {
                entity: "page",
                id: page_id.to_string(),
            })
    }

    pub async fn list_pages(&self, workspace_id: &str, include_deleted: bool) -> Result<Vec<Page>> {
        let mut pages = self.store.list_pages(workspace_id, include_deleted).await?;
        pages.sort_by(|a, b| a.position.cmp(&b.position));
        Ok(pages)
    }

    pub async fn list_trash(&self, workspace_id: &str) -> Result<Vec<Page>> {
        let pages = self.store.list_pages(workspace_id, true).await?;
        Ok(pages
            .into_iter()
            .filter(|p| p.deleted_at.is_some())
            .collect())
    }

    pub async fn get_page_tree(&self, workspace_id: &str) -> Result<Vec<PageTreeNode>> {
        let pages: Vec<Page> = self
            .list_pages(workspace_id, false)
            .await?
            .into_iter()
            .filter(|p| p.database_id.is_none() && !p.is_template)
            .collect();

        let mut children_map: HashMap<Option<String>, Vec<Page>> = HashMap::new();
        for p in pages {
            children_map.entry(p.parent_id.clone()).or_default().push(p);
        }
        for list in children_map.values_mut() {
            list.sort_by(|a, b| a.position.cmp(&b.position));
        }

        fn build_nodes(
            parent: Option<String>,
            map: &HashMap<Option<String>, Vec<Page>>,
            depth: usize,
        ) -> Vec<PageTreeNode> {
            if depth > 32 {
                return Vec::new();
            }
            let Some(list) = map.get(&parent) else {
                return Vec::new();
            };
            list.iter()
                .map(|p| PageTreeNode {
                    page: p.clone(),
                    children: build_nodes(Some(p.id.clone()), map, depth + 1),
                })
                .collect()
        }

        Ok(build_nodes(None, &children_map, 0))
    }

    pub async fn get_breadcrumbs(&self, page_id: &str) -> Result<Vec<PageBreadcrumb>> {
        let mut chain = Vec::new();
        let mut cur_id = Some(page_id.to_string());
        let mut depth = 0;
        while let Some(id) = cur_id {
            if depth > 32 {
                break;
            }
            if let Some(p) = self.store.get_page(&id).await? {
                chain.push(PageBreadcrumb {
                    id: p.id.clone(),
                    title: p.title.clone(),
                    icon: p.icon.clone(),
                });
                cur_id = p.parent_id;
            } else {
                break;
            }
            depth += 1;
        }
        chain.reverse();
        Ok(chain)
    }

    pub async fn get_page_bundle(&self, page_id: &str) -> Result<PageBundle> {
        let page = self.get_page(page_id).await?;
        let mut blocks = self.store.list_blocks_for_page(page_id, false).await?;
        blocks.sort_by(|a, b| a.position.cmp(&b.position));

        // Resolve SyncedBlock mirrors
        let mut synced_sources = HashMap::new();
        for b in &blocks {
            if let BlockContent::SyncedBlock {
                source_block_id: Some(src_id),
            } = &b.content
            {
                let mut src_children = self.store.list_blocks_by_parent(src_id).await?;
                src_children.retain(|c| c.deleted_at.is_none());
                src_children.sort_by(|a, b| a.position.cmp(&b.position));
                synced_sources.insert(src_id.clone(), src_children);
            }
        }

        let breadcrumbs = self.get_breadcrumbs(page_id).await?;
        let backlinks = self.store.find_backlinks(page_id).await?;
        let comments = self.store.list_comments_for_page(page_id).await?;
        let all_dbs = self.store.list_databases(&page.workspace_id).await?;
        let inline_databases: Vec<Database> = all_dbs
            .into_iter()
            .filter(|d| d.deleted_at.is_none() && d.page_id.as_deref() == Some(page_id))
            .collect();

        let word_count: usize = blocks
            .iter()
            .map(|b| b.content.plain_text().split_whitespace().count())
            .sum();

        Ok(PageBundle {
            page,
            blocks,
            synced_sources,
            breadcrumbs,
            backlinks,
            comments,
            inline_databases,
            word_count,
        })
    }

    pub async fn update_page(&self, page_id: &str, patch: PagePatch) -> Result<Page> {
        let mut page = self.get_page(page_id).await?;
        let unlocking = patch.style.as_ref().map(|s| !s.locked).unwrap_or(false);
        if page.style.locked && !unlocking && patch.is_favorite.is_none() {
            return Err(NotraError::PageLocked(page.id));
        }

        let hlc = self.tick().await;
        if let Some(parent_id) = patch.parent_id {
            if parent_id.as_deref() == Some(page_id) {
                return Err(NotraError::InvalidInput(
                    "Page cannot be its own parent".into(),
                ));
            }
            page.parent_id = parent_id;
            page.field_hlcs.insert("parent_id".into(), hlc.clone());
        }
        if let Some(title) = patch.title {
            page.title = title;
            page.field_hlcs.insert("title".into(), hlc.clone());
        }
        if let Some(icon) = patch.icon {
            page.icon = icon;
            page.field_hlcs.insert("icon".into(), hlc.clone());
        }
        if let Some(cover) = patch.cover {
            page.cover = cover;
            page.field_hlcs.insert("cover".into(), hlc.clone());
        }
        if let Some(style) = patch.style {
            page.style = style;
            page.field_hlcs.insert("style".into(), hlc.clone());
        }
        if let Some(position) = patch.position {
            page.position = position;
            page.field_hlcs.insert("position".into(), hlc.clone());
        }
        if let Some(fav) = patch.is_favorite {
            page.is_favorite = fav;
            page.field_hlcs.insert("is_favorite".into(), hlc.clone());
        }
        if let Some(tmpl) = patch.is_template {
            page.is_template = tmpl;
            page.field_hlcs.insert("is_template".into(), hlc.clone());
        }
        if let Some(arch) = patch.is_archived {
            page.is_archived = arch;
            page.field_hlcs.insert("is_archived".into(), hlc.clone());
        }

        page.updated_at = Utc::now();
        page.updated_hlc = hlc.clone();
        self.store.upsert_page(&page).await?;
        self.record_op(
            &page.workspace_id,
            EntityType::Page,
            &page.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&page)?,
        )
        .await?;

        // If this page backs a database row, keep the row's title property in sync!
        if let Some(db_id) = &page.database_id {
            if let Ok(Some(db)) = self.store.get_database(db_id).await {
                if let Some(title_prop) = title_property_id(&db.properties) {
                    let rows = self.store.list_database_rows(db_id, false).await?;
                    if let Some(row) = rows.into_iter().find(|r| r.page_id == page.id) {
                        let current_title = row
                            .properties
                            .get(title_prop)
                            .map(|v| v.as_text())
                            .unwrap_or_default();
                        if current_title != page.title {
                            let mut updates = BTreeMap::new();
                            updates.insert(
                                title_prop.to_string(),
                                PropertyValue::Title(page.title.clone()),
                            );
                            let _ = self.update_database_row(&row.id, updates, None).await;
                        }
                    }
                }
            }
        }

        self.emit(NotraEvent::PageChanged {
            workspace_id: page.workspace_id.clone(),
            page_id: page.id.clone(),
        });
        Ok(page)
    }

    pub async fn duplicate_page(&self, page_id: &str) -> Result<Page> {
        let orig = self.get_page(page_id).await?;
        let blocks = self.store.list_blocks_for_page(page_id, false).await?;

        let new_page = self
            .create_page(CreatePageInput {
                workspace_id: orig.workspace_id.clone(),
                parent_id: orig.parent_id.clone(),
                title: format!("{} (Copy)", orig.title),
                icon: orig.icon.clone(),
                cover: orig.cover.clone(),
                initial_blocks: None,
            })
            .await?;

        // Clone blocks preserving parent-child relationships
        let mut id_map: HashMap<String, String> = HashMap::new();
        for b in &blocks {
            id_map.insert(b.id.clone(), Uuid::new_v4().to_string());
        }
        for b in &blocks {
            let hlc = self.tick().await;
            let new_id = id_map[&b.id].clone();
            let new_parent = b
                .parent_block_id
                .as_ref()
                .and_then(|pid| id_map.get(pid).cloned());
            let cloned = Block::new(
                new_id,
                orig.workspace_id.clone(),
                new_page.id.clone(),
                new_parent,
                b.position.clone(),
                b.content.clone(),
                hlc.clone(),
            );
            self.store.upsert_block(&cloned).await?;
            self.record_op(
                &cloned.workspace_id,
                EntityType::Block,
                &cloned.id,
                OpKind::Upsert,
                hlc,
                serde_json::to_value(&cloned)?,
            )
            .await?;
        }
        Ok(new_page)
    }

    pub async fn soft_delete_page(&self, page_id: &str) -> Result<Page> {
        let mut page = self.get_page(page_id).await?;
        let hlc = self.tick().await;
        page.deleted_at = Some(Utc::now());
        page.updated_at = Utc::now();
        page.updated_hlc = hlc.clone();
        page.field_hlcs.insert("deleted_at".into(), hlc.clone());
        self.store.upsert_page(&page).await?;
        self.record_op(
            &page.workspace_id,
            EntityType::Page,
            &page.id,
            OpKind::Delete,
            hlc,
            serde_json::to_value(&page)?,
        )
        .await?;
        self.emit(NotraEvent::PageDeleted {
            workspace_id: page.workspace_id.clone(),
            page_id: page.id.clone(),
        });
        Ok(page)
    }

    pub async fn restore_page(&self, page_id: &str) -> Result<Page> {
        let mut page = self.get_page(page_id).await?;
        let hlc = self.tick().await;
        page.deleted_at = None;
        page.updated_at = Utc::now();
        page.updated_hlc = hlc.clone();
        page.field_hlcs.insert("deleted_at".into(), hlc.clone());
        self.store.upsert_page(&page).await?;
        self.record_op(
            &page.workspace_id,
            EntityType::Page,
            &page.id,
            OpKind::Restore,
            hlc,
            serde_json::to_value(&page)?,
        )
        .await?;
        self.emit(NotraEvent::PageChanged {
            workspace_id: page.workspace_id.clone(),
            page_id: page.id.clone(),
        });
        Ok(page)
    }

    pub async fn purge_page(&self, page_id: &str) -> Result<()> {
        let page = self.get_page(page_id).await?;
        self.store.purge_page(page_id).await?;
        self.emit(NotraEvent::PageDeleted {
            workspace_id: page.workspace_id,
            page_id: page_id.to_string(),
        });
        Ok(())
    }

    // =========================================================================
    // BLOCKS
    // =========================================================================

    pub async fn create_block(&self, input: CreateBlockInput) -> Result<Block> {
        let page = self.get_page(&input.page_id).await?;
        if page.style.locked {
            return Err(NotraError::PageLocked(page.id));
        }

        let mut siblings: Vec<Block> = self
            .store
            .list_blocks_for_page(&input.page_id, false)
            .await?
            .into_iter()
            .filter(|b| b.parent_block_id == input.parent_block_id)
            .collect();
        siblings.sort_by(|a, b| a.position.cmp(&b.position));

        let position = compute_insert_position(
            &siblings,
            input.after_block_id.as_deref(),
            input.before_block_id.as_deref(),
        );

        let hlc = self.tick().await;
        let block = Block::new(
            Uuid::new_v4().to_string(),
            page.workspace_id.clone(),
            input.page_id.clone(),
            input.parent_block_id,
            position,
            input.content,
            hlc.clone(),
        );

        self.store.upsert_block(&block).await?;
        self.record_op(
            &block.workspace_id,
            EntityType::Block,
            &block.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&block)?,
        )
        .await?;

        self.emit(NotraEvent::BlocksChanged {
            workspace_id: block.workspace_id.clone(),
            page_id: block.page_id.clone(),
        });
        Ok(block)
    }

    pub async fn get_block(&self, block_id: &str) -> Result<Block> {
        self.store
            .get_block(block_id)
            .await?
            .ok_or_else(|| NotraError::NotFound {
                entity: "block",
                id: block_id.to_string(),
            })
    }

    pub async fn list_blocks(&self, page_id: &str) -> Result<Vec<Block>> {
        let mut blocks = self.store.list_blocks_for_page(page_id, false).await?;
        blocks.sort_by(|a, b| a.position.cmp(&b.position));
        Ok(blocks)
    }

    pub async fn update_block(&self, block_id: &str, patch: BlockPatch) -> Result<Block> {
        let mut block = self.get_block(block_id).await?;
        let page = self.get_page(&block.page_id).await?;
        if page.style.locked {
            return Err(NotraError::PageLocked(page.id));
        }

        let hlc = self.tick().await;
        if let Some(pid) = patch.page_id {
            block.page_id = pid;
            block.field_hlcs.insert("page_id".into(), hlc.clone());
        }
        if let Some(parent_bid) = patch.parent_block_id {
            if parent_bid.as_deref() == Some(block_id) {
                return Err(NotraError::InvalidInput(
                    "Block cannot be its own parent".into(),
                ));
            }
            block.parent_block_id = parent_bid;
            block
                .field_hlcs
                .insert("parent_block_id".into(), hlc.clone());
        }
        if let Some(pos) = patch.position {
            block.position = pos;
            block.field_hlcs.insert("position".into(), hlc.clone());
        }
        if let Some(content) = patch.content {
            block.content = content;
            block.field_hlcs.insert("content".into(), hlc.clone());
        }
        block.updated_at = Utc::now();
        block.updated_hlc = hlc.clone();

        self.store.upsert_block(&block).await?;
        self.record_op(
            &block.workspace_id,
            EntityType::Block,
            &block.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&block)?,
        )
        .await?;

        self.emit(NotraEvent::BlocksChanged {
            workspace_id: block.workspace_id.clone(),
            page_id: block.page_id.clone(),
        });
        Ok(block)
    }

    /// Drag-and-drop reorder or reparent a block using fractional indexing!
    pub async fn move_block(
        &self,
        block_id: &str,
        target_page_id: Option<String>,
        target_parent_block_id: Option<String>,
        after_block_id: Option<String>,
        before_block_id: Option<String>,
    ) -> Result<Block> {
        let existing = self.get_block(block_id).await?;
        let page_id = target_page_id.unwrap_or(existing.page_id.clone());
        let mut siblings: Vec<Block> = self
            .store
            .list_blocks_for_page(&page_id, false)
            .await?
            .into_iter()
            .filter(|b| b.id != block_id && b.parent_block_id == target_parent_block_id)
            .collect();
        siblings.sort_by(|a, b| a.position.cmp(&b.position));

        let position = compute_insert_position(
            &siblings,
            after_block_id.as_deref(),
            before_block_id.as_deref(),
        );

        self.update_block(
            block_id,
            BlockPatch {
                page_id: Some(page_id),
                parent_block_id: Some(target_parent_block_id),
                position: Some(position),
                content: None,
            },
        )
        .await
    }

    pub async fn delete_block(&self, block_id: &str) -> Result<Block> {
        let mut block = self.get_block(block_id).await?;
        let page = self.get_page(&block.page_id).await?;
        if page.style.locked {
            return Err(NotraError::PageLocked(page.id));
        }

        let hlc = self.tick().await;
        block.deleted_at = Some(Utc::now());
        block.updated_at = Utc::now();
        block.updated_hlc = hlc.clone();
        block.field_hlcs.insert("deleted_at".into(), hlc.clone());
        self.store.upsert_block(&block).await?;
        self.record_op(
            &block.workspace_id,
            EntityType::Block,
            &block.id,
            OpKind::Delete,
            hlc,
            serde_json::to_value(&block)?,
        )
        .await?;

        self.emit(NotraEvent::BlocksChanged {
            workspace_id: block.workspace_id.clone(),
            page_id: block.page_id.clone(),
        });
        Ok(block)
    }

    pub async fn duplicate_block(&self, block_id: &str) -> Result<Block> {
        let orig = self.get_block(block_id).await?;
        self.create_block(CreateBlockInput {
            page_id: orig.page_id,
            parent_block_id: orig.parent_block_id,
            after_block_id: Some(orig.id),
            before_block_id: None,
            content: orig.content,
        })
        .await
    }

    // =========================================================================
    // DATABASES & ROWS
    // =========================================================================

    pub async fn create_database(&self, input: CreateDatabaseInput) -> Result<Database> {
        let properties = input.properties.unwrap_or_else(default_database_properties);
        let views = input
            .views
            .unwrap_or_else(|| default_database_views(&properties));
        let hlc = self.tick().await;
        let db = Database::new(
            Uuid::new_v4().to_string(),
            input.workspace_id.clone(),
            input.page_id.clone(),
            input.title.clone(),
            input.icon,
            properties,
            views,
            hlc.clone(),
        );
        self.store.upsert_database(&db).await?;
        self.record_op(
            &db.workspace_id,
            EntityType::Database,
            &db.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&db)?,
        )
        .await?;

        self.emit(NotraEvent::DatabaseChanged {
            workspace_id: db.workspace_id.clone(),
            database_id: db.id.clone(),
        });
        Ok(db)
    }

    pub async fn get_database(&self, id: &str) -> Result<Database> {
        self.store
            .get_database(id)
            .await?
            .ok_or_else(|| NotraError::NotFound {
                entity: "database",
                id: id.to_string(),
            })
    }

    pub async fn list_databases(&self, workspace_id: &str) -> Result<Vec<Database>> {
        let all = self.store.list_databases(workspace_id).await?;
        Ok(all.into_iter().filter(|d| d.deleted_at.is_none()).collect())
    }

    pub async fn update_database(&self, id: &str, patch: DatabasePatch) -> Result<Database> {
        let mut db = self.get_database(id).await?;
        let hlc = self.tick().await;
        if let Some(title) = patch.title {
            db.title = title;
            db.field_hlcs.insert("title".into(), hlc.clone());
        }
        if let Some(icon) = patch.icon {
            db.icon = icon;
            db.field_hlcs.insert("icon".into(), hlc.clone());
        }
        if let Some(desc) = patch.description {
            db.description = desc;
            db.field_hlcs.insert("description".into(), hlc.clone());
        }
        if let Some(props) = patch.properties {
            db.properties = props;
            db.field_hlcs.insert("properties".into(), hlc.clone());
        }
        if let Some(views) = patch.views {
            db.views = views;
            db.field_hlcs.insert("views".into(), hlc.clone());
        }
        db.updated_at = Utc::now();
        db.updated_hlc = hlc.clone();
        self.store.upsert_database(&db).await?;
        self.record_op(
            &db.workspace_id,
            EntityType::Database,
            &db.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&db)?,
        )
        .await?;

        self.emit(NotraEvent::DatabaseChanged {
            workspace_id: db.workspace_id.clone(),
            database_id: db.id.clone(),
        });
        Ok(db)
    }

    pub async fn create_database_row(
        &self,
        database_id: &str,
        properties: BTreeMap<String, PropertyValue>,
        icon: Option<PageIcon>,
    ) -> Result<DatabaseRow> {
        let db = self.get_database(database_id).await?;
        let existing_rows = self.store.list_database_rows(database_id, false).await?;
        let last_pos = existing_rows.iter().map(|r| r.position.as_str()).max();
        let position = generate_key_between(last_pos, None);

        let title_prop_id = title_property_id(&db.properties).unwrap_or("title");
        let row_title = properties
            .get(title_prop_id)
            .map(|v| v.as_text())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Untitled".to_string());

        // Create backing Page for this Database row!
        let hlc_page = self.tick().await;
        let mut backing_page = Page::new(
            Uuid::new_v4().to_string(),
            db.workspace_id.clone(),
            db.page_id.clone(),
            row_title,
            position.clone(),
            hlc_page.clone(),
        );
        backing_page.database_id = Some(db.id.clone());
        backing_page.icon = icon;
        self.store.upsert_page(&backing_page).await?;
        self.record_op(
            &backing_page.workspace_id,
            EntityType::Page,
            &backing_page.id,
            OpKind::Upsert,
            hlc_page,
            serde_json::to_value(&backing_page)?,
        )
        .await?;

        let hlc_row = self.tick().await;
        let row = DatabaseRow::new(
            Uuid::new_v4().to_string(),
            db.workspace_id.clone(),
            db.id.clone(),
            backing_page.id.clone(),
            position,
            properties,
            hlc_row.clone(),
        );
        self.store.upsert_database_row(&row).await?;
        self.record_op(
            &row.workspace_id,
            EntityType::DatabaseRow,
            &row.id,
            OpKind::Upsert,
            hlc_row,
            serde_json::to_value(&row)?,
        )
        .await?;

        self.emit(NotraEvent::DatabaseChanged {
            workspace_id: db.workspace_id,
            database_id: db.id,
        });
        Ok(row)
    }

    pub async fn update_database_row(
        &self,
        row_id: &str,
        property_updates: BTreeMap<String, PropertyValue>,
        position: Option<String>,
    ) -> Result<DatabaseRow> {
        let mut row =
            self.store
                .get_database_row(row_id)
                .await?
                .ok_or_else(|| NotraError::NotFound {
                    entity: "database_row",
                    id: row_id.to_string(),
                })?;
        let db = self.get_database(&row.database_id).await?;
        let hlc = self.tick().await;

        let title_prop = title_property_id(&db.properties).map(|s| s.to_string());
        let mut new_title: Option<String> = None;

        for (k, v) in property_updates {
            if title_prop.as_deref() == Some(k.as_str()) {
                new_title = Some(v.as_text());
            }
            row.properties.insert(k.clone(), v);
            row.field_hlcs.insert(format!("prop:{k}"), hlc.clone());
        }
        if let Some(pos) = position {
            row.position = pos;
            row.field_hlcs.insert("position".into(), hlc.clone());
        }
        row.updated_at = Utc::now();
        row.updated_hlc = hlc.clone();

        self.store.upsert_database_row(&row).await?;
        self.record_op(
            &row.workspace_id,
            EntityType::DatabaseRow,
            &row.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&row)?,
        )
        .await?;

        // Sync backing page title
        if let Some(title) = new_title {
            if let Ok(mut page) = self.get_page(&row.page_id).await {
                if page.title != title {
                    let hlc_p = self.tick().await;
                    page.title = title;
                    page.updated_at = Utc::now();
                    page.updated_hlc = hlc_p.clone();
                    page.field_hlcs.insert("title".into(), hlc_p.clone());
                    self.store.upsert_page(&page).await?;
                    self.record_op(
                        &page.workspace_id,
                        EntityType::Page,
                        &page.id,
                        OpKind::Upsert,
                        hlc_p,
                        serde_json::to_value(&page)?,
                    )
                    .await?;
                }
            }
        }

        self.emit(NotraEvent::DatabaseChanged {
            workspace_id: row.workspace_id.clone(),
            database_id: row.database_id.clone(),
        });
        Ok(row)
    }

    pub async fn delete_database_row(&self, row_id: &str) -> Result<()> {
        let mut row =
            self.store
                .get_database_row(row_id)
                .await?
                .ok_or_else(|| NotraError::NotFound {
                    entity: "database_row",
                    id: row_id.to_string(),
                })?;
        let hlc = self.tick().await;
        row.deleted_at = Some(Utc::now());
        row.updated_at = Utc::now();
        row.updated_hlc = hlc.clone();
        row.field_hlcs.insert("deleted_at".into(), hlc.clone());
        self.store.upsert_database_row(&row).await?;
        self.record_op(
            &row.workspace_id,
            EntityType::DatabaseRow,
            &row.id,
            OpKind::Delete,
            hlc,
            serde_json::to_value(&row)?,
        )
        .await?;
        let _ = self.soft_delete_page(&row.page_id).await;
        self.emit(NotraEvent::DatabaseChanged {
            workspace_id: row.workspace_id,
            database_id: row.database_id,
        });
        Ok(())
    }

    pub async fn query_database(
        &self,
        database_id: &str,
        view_id: Option<&str>,
        filter_override: Option<&FilterGroup>,
        sorts_override: Option<&[SortRule]>,
    ) -> Result<QueryResult> {
        let db = self.get_database(database_id).await?;
        let rows = self.store.list_database_rows(database_id, false).await?;
        let view = match view_id {
            Some(vid) => db.views.iter().find(|v| v.id == vid),
            None => db.views.first(),
        };

        // Load related databases for Rollup properties
        let mut related_rows_by_db = HashMap::new();
        for prop in &db.properties {
            if let PropertyType::Relation { target_database_id } = &prop.property_type {
                if !related_rows_by_db.contains_key(target_database_id) {
                    let rel_rows = self
                        .store
                        .list_database_rows(target_database_id, false)
                        .await
                        .unwrap_or_default();
                    related_rows_by_db.insert(target_database_id.clone(), rel_rows);
                }
            }
        }

        Ok(execute_database_query(
            &db,
            rows,
            view,
            filter_override,
            sorts_override,
            &related_rows_by_db,
        ))
    }

    // =========================================================================
    // COMMENTS
    // =========================================================================

    pub async fn add_comment(
        &self,
        page_id: &str,
        block_id: Option<String>,
        parent_comment_id: Option<String>,
        author: String,
        body: String,
    ) -> Result<Comment> {
        let page = self.get_page(page_id).await?;
        let hlc = self.tick().await;
        let comment = Comment::new(
            Uuid::new_v4().to_string(),
            page.workspace_id.clone(),
            page.id.clone(),
            block_id,
            parent_comment_id,
            author,
            body,
            hlc.clone(),
        );
        self.store.upsert_comment(&comment).await?;
        self.record_op(
            &comment.workspace_id,
            EntityType::Comment,
            &comment.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&comment)?,
        )
        .await?;
        self.emit(NotraEvent::CommentsChanged {
            workspace_id: page.workspace_id,
            page_id: page.id,
        });
        Ok(comment)
    }

    pub async fn resolve_comment(&self, comment_id: &str, resolved: bool) -> Result<Comment> {
        let mut c =
            self.store
                .get_comment(comment_id)
                .await?
                .ok_or_else(|| NotraError::NotFound {
                    entity: "comment",
                    id: comment_id.to_string(),
                })?;
        let hlc = self.tick().await;
        c.resolved = resolved;
        c.updated_at = Utc::now();
        c.updated_hlc = hlc.clone();
        c.field_hlcs.insert("resolved".into(), hlc.clone());
        self.store.upsert_comment(&c).await?;
        self.record_op(
            &c.workspace_id,
            EntityType::Comment,
            &c.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&c)?,
        )
        .await?;
        self.emit(NotraEvent::CommentsChanged {
            workspace_id: c.workspace_id.clone(),
            page_id: c.page_id.clone(),
        });
        Ok(c)
    }

    pub async fn delete_comment(&self, comment_id: &str) -> Result<()> {
        let mut c =
            self.store
                .get_comment(comment_id)
                .await?
                .ok_or_else(|| NotraError::NotFound {
                    entity: "comment",
                    id: comment_id.to_string(),
                })?;
        let hlc = self.tick().await;
        c.deleted_at = Some(Utc::now());
        c.updated_at = Utc::now();
        c.updated_hlc = hlc.clone();
        c.field_hlcs.insert("deleted_at".into(), hlc.clone());
        self.store.upsert_comment(&c).await?;
        self.record_op(
            &c.workspace_id,
            EntityType::Comment,
            &c.id,
            OpKind::Delete,
            hlc,
            serde_json::to_value(&c)?,
        )
        .await?;
        self.emit(NotraEvent::CommentsChanged {
            workspace_id: c.workspace_id,
            page_id: c.page_id,
        });
        Ok(())
    }

    pub async fn list_comments(&self, page_id: &str) -> Result<Vec<Comment>> {
        let all = self.store.list_comments_for_page(page_id).await?;
        Ok(all.into_iter().filter(|c| c.deleted_at.is_none()).collect())
    }

    // =========================================================================
    // VERSION HISTORY SNAPSHOTS
    // =========================================================================

    pub async fn create_snapshot(
        &self,
        page_id: &str,
        label: Option<String>,
        author: Option<String>,
    ) -> Result<PageSnapshot> {
        let page = self.get_page(page_id).await?;
        let blocks = self.list_blocks(page_id).await?;
        let hlc = self.tick().await;
        let snapshot = PageSnapshot {
            id: Uuid::new_v4().to_string(),
            workspace_id: page.workspace_id.clone(),
            page_id: page.id.clone(),
            label: label
                .unwrap_or_else(|| format!("Snapshot {}", Utc::now().format("%b %d, %H:%M"))),
            author: author.unwrap_or_else(|| "You".into()),
            page_data: page.clone(),
            blocks,
            created_at: Utc::now(),
        };
        self.store.save_snapshot(&snapshot).await?;
        self.record_op(
            &snapshot.workspace_id,
            EntityType::Snapshot,
            &snapshot.id,
            OpKind::Upsert,
            hlc,
            serde_json::to_value(&snapshot)?,
        )
        .await?;
        Ok(snapshot)
    }

    pub async fn list_snapshots(&self, page_id: &str) -> Result<Vec<PageSnapshot>> {
        self.store.list_snapshots(page_id).await
    }

    pub async fn restore_snapshot(&self, snapshot_id: &str) -> Result<PageBundle> {
        let snap =
            self.store
                .get_snapshot(snapshot_id)
                .await?
                .ok_or_else(|| NotraError::NotFound {
                    entity: "snapshot",
                    id: snapshot_id.to_string(),
                })?;

        // Save safety snapshot of current state first
        self.create_snapshot(
            &snap.page_id,
            Some("Auto-backup before restore".into()),
            None,
        )
        .await?;

        // Soft-delete existing blocks on page
        let current_blocks = self.list_blocks(&snap.page_id).await?;
        for b in current_blocks {
            self.delete_block(&b.id).await?;
        }

        // Restore page metadata
        self.update_page(
            &snap.page_id,
            PagePatch {
                title: Some(snap.page_data.title.clone()),
                icon: Some(snap.page_data.icon.clone()),
                cover: Some(snap.page_data.cover.clone()),
                style: Some(snap.page_data.style.clone()),
                ..Default::default()
            },
        )
        .await?;

        // Recreate blocks from snapshot
        for orig_b in &snap.blocks {
            let hlc = self.tick().await;
            let mut restored = orig_b.clone();
            restored.deleted_at = None;
            restored.updated_at = Utc::now();
            restored.updated_hlc = hlc.clone();
            for f in [
                "page_id",
                "parent_block_id",
                "position",
                "content",
                "deleted_at",
            ] {
                restored.field_hlcs.insert(f.into(), hlc.clone());
            }
            self.store.upsert_block(&restored).await?;
            self.record_op(
                &restored.workspace_id,
                EntityType::Block,
                &restored.id,
                OpKind::Upsert,
                hlc,
                serde_json::to_value(&restored)?,
            )
            .await?;
        }

        self.get_page_bundle(&snap.page_id).await
    }

    // =========================================================================
    // TEMPLATES
    // =========================================================================

    pub async fn list_templates(&self, workspace_id: &str) -> Result<Vec<TemplateSpec>> {
        let mut templates = builtin_templates();
        // Include user-saved template pages
        let pages = self.list_pages(workspace_id, false).await?;
        for p in pages.into_iter().filter(|p| p.is_template) {
            let blocks = self.list_blocks(&p.id).await?;
            let specs = blocks_to_template_specs(&blocks, None);
            templates.push(TemplateSpec {
                id: p.id.clone(),
                name: p.title,
                category: "Custom".into(),
                description: "Saved workspace template".into(),
                icon: p.icon,
                cover: p.cover,
                style: p.style,
                blocks: specs,
                is_builtin: false,
            });
        }
        Ok(templates)
    }

    pub async fn apply_template(
        &self,
        workspace_id: &str,
        parent_id: Option<String>,
        template_id: &str,
    ) -> Result<Page> {
        let templates = self.list_templates(workspace_id).await?;
        let tmpl = templates
            .into_iter()
            .find(|t| t.id == template_id)
            .ok_or_else(|| NotraError::NotFound {
                entity: "template",
                id: template_id.to_string(),
            })?;

        let page = self
            .create_page(CreatePageInput {
                workspace_id: workspace_id.to_string(),
                parent_id,
                title: tmpl.name,
                icon: tmpl.icon,
                cover: tmpl.cover,
                initial_blocks: None,
            })
            .await?;

        self.insert_template_blocks(&page.id, None, &tmpl.blocks)
            .await?;
        Ok(page)
    }

    async fn insert_template_blocks(
        &self,
        page_id: &str,
        parent_block_id: Option<String>,
        specs: &[TemplateBlockSpec],
    ) -> Result<()> {
        let mut prev_id: Option<String> = None;
        for spec in specs {
            let b = self
                .create_block(CreateBlockInput {
                    page_id: page_id.to_string(),
                    parent_block_id: parent_block_id.clone(),
                    after_block_id: prev_id,
                    before_block_id: None,
                    content: spec.content.clone(),
                })
                .await?;
            if !spec.children.is_empty() {
                Box::pin(self.insert_template_blocks(page_id, Some(b.id.clone()), &spec.children))
                    .await?;
            }
            prev_id = Some(b.id);
        }
        Ok(())
    }

    // =========================================================================
    // SEARCH, BACKLINKS, KNOWLEDGE GRAPH, IMPORT/EXPORT
    // =========================================================================

    pub async fn search(
        &self,
        workspace_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        self.store.search(workspace_id, query, limit).await
    }

    pub async fn get_backlinks(&self, page_id: &str) -> Result<Vec<BacklinkInfo>> {
        self.store.find_backlinks(page_id).await
    }

    pub async fn get_knowledge_graph(&self, workspace_id: &str) -> Result<KnowledgeGraph> {
        let pages = self.list_pages(workspace_id, false).await?;
        let blocks = self
            .store
            .list_all_blocks_for_workspace(workspace_id)
            .await?;
        let mut edges = Vec::new();
        let mut link_counts: HashMap<String, usize> = HashMap::new();

        for p in &pages {
            if let Some(pid) = &p.parent_id {
                edges.push(GraphEdge {
                    source: pid.clone(),
                    target: p.id.clone(),
                    kind: "hierarchy".into(),
                });
                *link_counts.entry(pid.clone()).or_default() += 1;
                *link_counts.entry(p.id.clone()).or_default() += 1;
            }
        }
        for b in blocks.iter().filter(|b| b.deleted_at.is_none()) {
            for target_id in b.content.mentioned_page_ids() {
                if target_id != b.page_id {
                    edges.push(GraphEdge {
                        source: b.page_id.clone(),
                        target: target_id.clone(),
                        kind: "mention".into(),
                    });
                    *link_counts.entry(b.page_id.clone()).or_default() += 1;
                    *link_counts.entry(target_id).or_default() += 1;
                }
            }
        }

        let nodes = pages
            .into_iter()
            .map(|p| {
                let icon = match p.icon {
                    Some(PageIcon::Emoji { emoji }) => Some(emoji),
                    _ => None,
                };
                GraphNode {
                    link_count: *link_counts.get(&p.id).unwrap_or(&0),
                    id: p.id,
                    title: p.title,
                    icon,
                    parent_id: p.parent_id,
                    is_database_row: p.database_id.is_some(),
                }
            })
            .collect();

        Ok(KnowledgeGraph { nodes, edges })
    }

    pub async fn export_page_markdown(&self, page_id: &str) -> Result<String> {
        let page = self.get_page(page_id).await?;
        let blocks = self.list_blocks(page_id).await?;
        Ok(export_page_to_markdown(&page, &blocks))
    }

    pub async fn export_page_html(&self, page_id: &str) -> Result<String> {
        let page = self.get_page(page_id).await?;
        let blocks = self.list_blocks(page_id).await?;
        Ok(export_page_to_html(&page, &blocks))
    }

    pub async fn import_markdown(
        &self,
        workspace_id: &str,
        parent_id: Option<String>,
        fallback_title: String,
        markdown: &str,
    ) -> Result<Page> {
        let (parsed_title, block_contents) = parse_markdown_to_blocks(markdown);
        self.create_page(CreatePageInput {
            workspace_id: workspace_id.to_string(),
            parent_id,
            title: parsed_title.unwrap_or(fallback_title),
            icon: Some(PageIcon::Emoji {
                emoji: "📝".into()
            }),
            cover: None,
            initial_blocks: Some(block_contents),
        })
        .await
    }

    pub async fn export_workspace_json(&self, workspace_id: &str) -> Result<serde_json::Value> {
        let workspace = self.get_workspace(workspace_id).await?;
        let pages = self.list_pages(workspace_id, false).await?;
        let blocks = self
            .store
            .list_all_blocks_for_workspace(workspace_id)
            .await?;
        let databases = self.list_databases(workspace_id).await?;
        let mut all_rows = Vec::new();
        for db in &databases {
            let rows = self.store.list_database_rows(&db.id, false).await?;
            all_rows.extend(rows);
        }
        Ok(serde_json::json!({
            "schema_version": 1,
            "exported_at": Utc::now().to_rfc3339(),
            "workspace": workspace,
            "pages": pages,
            "blocks": blocks,
            "databases": databases,
            "database_rows": all_rows,
        }))
    }

    // =========================================================================
    // BLOBS / ATTACHMENTS
    // =========================================================================

    pub async fn put_blob(
        &self,
        workspace_id: &str,
        filename: String,
        mime_type: String,
        data: Vec<u8>,
    ) -> Result<BlobMeta> {
        let _lock = self.command_lock.lock().await;
        self.get_workspace(workspace_id).await?;
        let mut hasher = Sha256::new();
        hasher.update(&data);
        let sha256 = hex::encode(hasher.finalize());
        let meta = BlobMeta {
            id: Uuid::new_v4().to_string(),
            workspace_id: workspace_id.to_string(),
            filename,
            mime_type,
            size_bytes: data.len() as u64,
            sha256,
            created_at: Utc::now(),
        };
        self.store.put_blob(&meta, &data).await?;

        // Best-effort cloud upload if online and transport configured
        if !self.is_offline_mode() {
            let transport = self.transport.read().unwrap().clone();
            if let Some(t) = transport {
                let _ = t.upload_blob(&meta, &data).await;
            }
        }
        Ok(meta)
    }

    pub async fn get_blob(&self, blob_id: &str) -> Result<(BlobMeta, Vec<u8>)> {
        if let Some(found) = self.store.get_blob(blob_id).await? {
            return Ok(found);
        }
        if !self.is_offline_mode() {
            let transport = self.transport.read().unwrap().clone();
            if let Some(t) = transport {
                if let Some((meta, bytes)) = t.download_blob(blob_id).await? {
                    let _ = self.store.put_blob(&meta, &bytes).await;
                    return Ok((meta, bytes));
                }
            }
        }
        Err(NotraError::NotFound {
            entity: "blob",
            id: blob_id.to_string(),
        })
    }

    // =========================================================================
    // OFFLINE & NEON CLOUD SYNC MANAGEMENT
    // =========================================================================

    pub fn set_transport(&self, transport: Option<Arc<dyn CloudSyncTransport>>) {
        let has_t = transport.is_some();
        *self.transport.write().unwrap() = transport;
        let new_state = if self.is_offline_mode() {
            SyncConnectionState::Offline
        } else if has_t {
            SyncConnectionState::Idle
        } else {
            SyncConnectionState::Disconnected
        };
        *self.sync_state.write().unwrap() = new_state;
        *self.last_error.write().unwrap() = None;
    }

    pub fn set_offline_mode(&self, offline: bool) {
        self.offline_mode.store(offline, Ordering::SeqCst);
        let has_t = self.transport.read().unwrap().is_some();
        let new_state = if offline {
            SyncConnectionState::Offline
        } else if has_t {
            SyncConnectionState::Idle
        } else {
            SyncConnectionState::Disconnected
        };
        *self.sync_state.write().unwrap() = new_state;
    }

    pub fn is_offline_mode(&self) -> bool {
        self.offline_mode.load(Ordering::SeqCst)
    }

    pub async fn test_cloud_connection(&self) -> Result<String> {
        if self.is_offline_mode() {
            return Err(NotraError::Offline);
        }
        let transport = self
            .transport
            .read()
            .unwrap()
            .clone()
            .ok_or(NotraError::Offline)?;
        transport.health_check().await
    }

    pub async fn sync_now(&self) -> Result<SyncReport> {
        if self.is_offline_mode() {
            return Err(NotraError::Offline);
        }
        let transport = self
            .transport
            .read()
            .unwrap()
            .clone()
            .ok_or(NotraError::Offline)?;

        *self.sync_state.write().unwrap() = SyncConnectionState::Syncing;
        *self.last_error.write().unwrap() = None;
        if let Ok(status) = self.sync_status().await {
            self.emit(NotraEvent::SyncStatusChanged { status });
        }

        match run_sync_cycle(&self.store, &transport, &self.clock, &self.device_id).await {
            Ok(report) => {
                *self.sync_state.write().unwrap() = SyncConnectionState::Synced;
                self.emit(NotraEvent::SyncCompleted {
                    report: report.clone(),
                });
                if let Ok(status) = self.sync_status().await {
                    self.emit(NotraEvent::SyncStatusChanged { status });
                }
                Ok(report)
            }
            Err(err) => {
                *self.sync_state.write().unwrap() = SyncConnectionState::Error;
                *self.last_error.write().unwrap() = Some(err.to_string());
                if let Ok(status) = self.sync_status().await {
                    self.emit(NotraEvent::SyncStatusChanged { status });
                }
                Err(err)
            }
        }
    }

    pub async fn sync_status(&self) -> Result<SyncStatus> {
        let transport_provider = self
            .transport
            .read()
            .unwrap()
            .as_ref()
            .map(|t| t.provider_name().to_string());
        let state = *self.sync_state.read().unwrap();
        let last_error = self.last_error.read().unwrap().clone();

        let last_server_seq = self
            .store
            .get_sync_meta(META_LAST_SERVER_SEQ)
            .await?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let last_synced_at = self
            .store
            .get_sync_meta(META_LAST_SYNCED_AT)
            .await?
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let pending_ops_count = self.store.count_unsynced_ops().await?;
        let conflicts_count = self.store.count_conflicts().await?;

        Ok(SyncStatus {
            device_id: self.device_id.clone(),
            state,
            offline_mode: self.is_offline_mode(),
            cloud_configured: transport_provider.is_some(),
            cloud_provider: transport_provider,
            last_server_seq,
            pending_ops_count,
            conflicts_count,
            last_synced_at,
            last_error,
        })
    }

    pub async fn list_conflicts(&self, limit: usize) -> Result<Vec<SyncConflict>> {
        self.store.list_conflicts(limit).await
    }

    pub async fn clear_conflicts(&self) -> Result<()> {
        self.store.clear_conflicts().await
    }

    pub async fn list_recent_ops(&self, limit: usize) -> Result<Vec<SyncOp>> {
        self.store.list_recent_ops(limit).await
    }
}

fn compute_insert_position(
    siblings: &[Block],
    after_block_id: Option<&str>,
    before_block_id: Option<&str>,
) -> String {
    if let Some(after_id) = after_block_id {
        if let Some(idx) = siblings.iter().position(|b| b.id == after_id) {
            let prev = Some(siblings[idx].position.as_str());
            let next = siblings.get(idx + 1).map(|b| b.position.as_str());
            return generate_key_between(prev, next);
        }
    }
    if let Some(before_id) = before_block_id {
        if let Some(idx) = siblings.iter().position(|b| b.id == before_id) {
            let prev = if idx > 0 {
                Some(siblings[idx - 1].position.as_str())
            } else {
                None
            };
            let next = Some(siblings[idx].position.as_str());
            return generate_key_between(prev, next);
        }
    }
    let last = siblings.last().map(|b| b.position.as_str());
    generate_key_between(last, None)
}

fn blocks_to_template_specs(blocks: &[Block], parent_id: Option<&str>) -> Vec<TemplateBlockSpec> {
    let mut matching: Vec<&Block> = blocks
        .iter()
        .filter(|b| b.parent_block_id.as_deref() == parent_id)
        .collect();
    matching.sort_by(|a, b| a.position.cmp(&b.position));
    matching
        .into_iter()
        .map(|b| TemplateBlockSpec {
            content: b.content.clone(),
            children: blocks_to_template_specs(blocks, Some(&b.id)),
        })
        .collect()
}

pub fn default_database_properties() -> Vec<PropertySchema> {
    vec![
        PropertySchema {
            id: "title".into(),
            name: "Name".into(),
            property_type: PropertyType::Title,
            width: Some(260),
            visible: true,
        },
        PropertySchema {
            id: "status".into(),
            name: "Status".into(),
            property_type: PropertyType::Status {
                options: vec![
                    StatusOption {
                        id: "todo".into(),
                        name: "Not started".into(),
                        color: "gray".into(),
                        category: StatusCategory::Todo,
                    },
                    StatusOption {
                        id: "in_progress".into(),
                        name: "In progress".into(),
                        color: "blue".into(),
                        category: StatusCategory::InProgress,
                    },
                    StatusOption {
                        id: "done".into(),
                        name: "Done".into(),
                        color: "green".into(),
                        category: StatusCategory::Complete,
                    },
                ],
            },
            width: Some(150),
            visible: true,
        },
        PropertySchema {
            id: "priority".into(),
            name: "Priority".into(),
            property_type: PropertyType::Select {
                options: vec![
                    SelectOption {
                        id: "high".into(),
                        name: "High".into(),
                        color: "red".into(),
                    },
                    SelectOption {
                        id: "medium".into(),
                        name: "Medium".into(),
                        color: "yellow".into(),
                    },
                    SelectOption {
                        id: "low".into(),
                        name: "Low".into(),
                        color: "green".into(),
                    },
                ],
            },
            width: Some(120),
            visible: true,
        },
        PropertySchema {
            id: "tags".into(),
            name: "Tags".into(),
            property_type: PropertyType::MultiSelect {
                options: vec![
                    SelectOption {
                        id: "rust".into(),
                        name: "Rust".into(),
                        color: "orange".into(),
                    },
                    SelectOption {
                        id: "sync".into(),
                        name: "Sync".into(),
                        color: "blue".into(),
                    },
                    SelectOption {
                        id: "design".into(),
                        name: "Design".into(),
                        color: "pink".into(),
                    },
                    SelectOption {
                        id: "native".into(),
                        name: "Native".into(),
                        color: "purple".into(),
                    },
                ],
            },
            width: Some(170),
            visible: true,
        },
        PropertySchema {
            id: "due_date".into(),
            name: "Due Date".into(),
            property_type: PropertyType::Date,
            width: Some(140),
            visible: true,
        },
    ]
}

pub fn default_database_views(properties: &[PropertySchema]) -> Vec<DatabaseView> {
    let visible: Vec<String> = properties.iter().map(|p| p.id.clone()).collect();
    let group_prop = properties
        .iter()
        .find(|p| {
            matches!(
                p.property_type,
                PropertyType::Status { .. } | PropertyType::Select { .. }
            )
        })
        .map(|p| p.id.clone());
    let date_prop = properties
        .iter()
        .find(|p| matches!(p.property_type, PropertyType::Date))
        .map(|p| p.id.clone());

    let mut aggs = BTreeMap::new();
    aggs.insert("title".into(), AggregationType::CountAll);

    vec![
        DatabaseView {
            id: "view_table".into(),
            name: "Table".into(),
            view_type: ViewType::Table,
            filter: FilterGroup::default(),
            sorts: Vec::new(),
            group_by: None,
            date_property: date_prop.clone(),
            visible_properties: visible.clone(),
            aggregations: aggs,
        },
        DatabaseView {
            id: "view_board".into(),
            name: "Board".into(),
            view_type: ViewType::Board,
            filter: FilterGroup::default(),
            sorts: Vec::new(),
            group_by: group_prop,
            date_property: date_prop.clone(),
            visible_properties: visible.clone(),
            aggregations: BTreeMap::new(),
        },
        DatabaseView {
            id: "view_calendar".into(),
            name: "Calendar".into(),
            view_type: ViewType::Calendar,
            filter: FilterGroup::default(),
            sorts: Vec::new(),
            group_by: None,
            date_property: date_prop,
            visible_properties: visible.clone(),
            aggregations: BTreeMap::new(),
        },
        DatabaseView {
            id: "view_gallery".into(),
            name: "Gallery".into(),
            view_type: ViewType::Gallery,
            filter: FilterGroup::default(),
            sorts: Vec::new(),
            group_by: None,
            date_property: None,
            visible_properties: visible.clone(),
            aggregations: BTreeMap::new(),
        },
        DatabaseView {
            id: "view_list".into(),
            name: "List".into(),
            view_type: ViewType::List,
            filter: FilterGroup::default(),
            sorts: Vec::new(),
            group_by: None,
            date_property: None,
            visible_properties: visible,
            aggregations: BTreeMap::new(),
        },
    ]
}
