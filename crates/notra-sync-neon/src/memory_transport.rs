//! In-memory simulated Neon cloud transport for deterministic multi-device sync testing.

use async_trait::async_trait;
use notra_core::{BlobMeta, CloudSyncTransport, Result, SyncOp};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
struct State {
    next_seq: i64,
    ops: Vec<SyncOp>,
    op_index: HashMap<String, i64>,
    blobs: HashMap<String, (BlobMeta, Vec<u8>)>,
}

#[derive(Default)]
pub struct InMemoryCloudTransport {
    state: Mutex<State>,
}

impl InMemoryCloudTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_ops(&self) -> usize {
        self.state.lock().unwrap().ops.len()
    }
}

#[async_trait]
impl CloudSyncTransport for InMemoryCloudTransport {
    fn provider_name(&self) -> &'static str {
        "memory-cloud"
    }

    async fn ensure_schema(&self) -> Result<()> {
        Ok(())
    }

    async fn health_check(&self) -> Result<String> {
        Ok("In-memory simulated cloud transport healthy".into())
    }

    async fn push_ops(&self, ops: &[SyncOp]) -> Result<Vec<(String, i64)>> {
        let mut st = self.state.lock().unwrap();
        let mut acked = Vec::with_capacity(ops.len());
        for op in ops {
            if let Some(&seq) = st.op_index.get(&op.op_id) {
                acked.push((op.op_id.clone(), seq));
                continue;
            }
            st.next_seq += 1;
            let seq = st.next_seq;
            let mut stored = op.clone();
            stored.server_seq = Some(seq);
            stored.synced = true;
            st.op_index.insert(op.op_id.clone(), seq);
            st.ops.push(stored);
            acked.push((op.op_id.clone(), seq));
        }
        Ok(acked)
    }

    async fn pull_ops(
        &self,
        workspace_ids: Option<&[String]>,
        since_server_seq: i64,
        limit: usize,
    ) -> Result<Vec<SyncOp>> {
        let st = self.state.lock().unwrap();
        let mut out: Vec<SyncOp> = st
            .ops
            .iter()
            .filter(|o| o.server_seq.unwrap_or(0) > since_server_seq)
            .filter(|o| match workspace_ids {
                Some(ids) if !ids.is_empty() => ids.contains(&o.workspace_id),
                _ => true,
            })
            .take(limit)
            .cloned()
            .collect();
        out.sort_by_key(|o| o.server_seq.unwrap_or(0));
        Ok(out)
    }

    async fn upload_blob(&self, meta: &BlobMeta, data: &[u8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.blobs.insert(meta.id.clone(), (meta.clone(), data.to_vec()));
        Ok(())
    }

    async fn download_blob(&self, blob_id: &str) -> Result<Option<(BlobMeta, Vec<u8>)>> {
        let st = self.state.lock().unwrap();
        Ok(st.blobs.get(blob_id).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notra_core::{
        BlockContent, CreateBlockInput, CreateDatabaseInput, CreatePageInput, NotraEngine,
        NotionColor, PageIcon, PagePatch, PropertyValue, RichTextSpan,
    };
    use notra_storage_sqlite::SqliteStore;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    #[tokio::test]
    async fn two_offline_devices_converge_with_field_level_merge() {
        let cloud = Arc::new(InMemoryCloudTransport::new());

        // Device A (e.g. macOS Native App)
        let store_a = Arc::new(SqliteStore::open_in_memory().unwrap());
        let dev_a = NotraEngine::new(store_a, Some(cloud.clone()), Some("macos-dev".into()))
            .await
            .unwrap();

        // Device B (e.g. iOS Native App)
        let store_b = Arc::new(SqliteStore::open_in_memory().unwrap());
        let dev_b = NotraEngine::new(store_b, Some(cloud.clone()), Some("ios-dev".into()))
            .await
            .unwrap();

        // 1. Device A creates workspace, page, block, and database, then syncs
        let ws = dev_a
            .create_workspace("Shared".into(), Some("🌐".into()), None)
            .await
            .unwrap();
        let page = dev_a
            .create_page(CreatePageInput {
                workspace_id: ws.id.clone(),
                parent_id: None,
                title: "Initial Title".into(),
                icon: None,
                cover: None,
                initial_blocks: None,
            })
            .await
            .unwrap();
        let db = dev_a
            .create_database(CreateDatabaseInput {
                workspace_id: ws.id.clone(),
                page_id: Some(page.id.clone()),
                title: "Tasks".into(),
                icon: None,
                properties: None,
                views: None,
            })
            .await
            .unwrap();
        let mut init_props = BTreeMap::new();
        init_props.insert("title".into(), PropertyValue::Title("Ship Sync".into()));
        init_props.insert("status".into(), PropertyValue::Status(Some("Not started".into())));
        init_props.insert("priority".into(), PropertyValue::Select(Some("Low".into())));
        let row = dev_a
            .create_database_row(&db.id, init_props, None)
            .await
            .unwrap();

        let r1 = dev_a.sync_now().await.unwrap();
        assert!(r1.pushed_ops >= 4);

        // 2. Device B syncs and receives the exact workspace, page, database, and row
        let r2 = dev_b.sync_now().await.unwrap();
        assert!(r2.applied_ops >= 4);
        assert_eq!(dev_b.get_page(&page.id).await.unwrap().title, "Initial Title");

        // 3. BOTH devices go OFFLINE and make concurrent edits!
        dev_a.set_offline_mode(true);
        dev_b.set_offline_mode(true);

        // Device A edits page title + adds block + sets row Status = "Done"
        dev_a
            .update_page(
                &page.id,
                PagePatch {
                    title: Some("Title Edited on macOS".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        dev_a
            .create_block(CreateBlockInput {
                page_id: page.id.clone(),
                parent_block_id: None,
                after_block_id: None,
                before_block_id: None,
                content: BlockContent::Paragraph {
                    rich_text: vec![RichTextSpan::plain("Written offline on macOS")],
                    color: NotionColor::Default,
                },
            })
            .await
            .unwrap();
        let mut a_row = BTreeMap::new();
        a_row.insert("status".into(), PropertyValue::Status(Some("Done".into())));
        dev_a.update_database_row(&row.id, a_row, None).await.unwrap();

        // Device B edits page icon + favorite + adds another block + sets row Priority = "High"
        dev_b
            .update_page(
                &page.id,
                PagePatch {
                    is_favorite: Some(true),
                    icon: Some(Some(PageIcon::Emoji { emoji: "🔥".into() })),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        dev_b
            .create_block(CreateBlockInput {
                page_id: page.id.clone(),
                parent_block_id: None,
                after_block_id: None,
                before_block_id: None,
                content: BlockContent::Paragraph {
                    rich_text: vec![RichTextSpan::plain("Written offline on iOS")],
                    color: NotionColor::Default,
                },
            })
            .await
            .unwrap();
        let mut b_row = BTreeMap::new();
        b_row.insert("priority".into(), PropertyValue::Select(Some("High".into())));
        dev_b.update_database_row(&row.id, b_row, None).await.unwrap();

        // Verify offline guard prevents sync while offline
        assert!(dev_a.sync_now().await.is_err());

        // 4. Both come back ONLINE and sync!
        dev_a.set_offline_mode(false);
        dev_b.set_offline_mode(false);

        dev_a.sync_now().await.unwrap();
        dev_b.sync_now().await.unwrap();
        dev_a.sync_now().await.unwrap();

        // 5. Verify FULL CONVERGENCE on BOTH devices with ZERO data loss!
        let pa = dev_a.get_page(&page.id).await.unwrap();
        let pb = dev_b.get_page(&page.id).await.unwrap();
        assert_eq!(pa.title, "Title Edited on macOS");
        assert_eq!(pb.title, "Title Edited on macOS");
        assert!(pa.is_favorite && pb.is_favorite);
        assert_eq!(pa.icon, Some(PageIcon::Emoji { emoji: "🔥".into() }));
        assert_eq!(pb.icon, Some(PageIcon::Emoji { emoji: "🔥".into() }));

        let blocks_a = dev_a.list_blocks(&page.id).await.unwrap();
        let blocks_b = dev_b.list_blocks(&page.id).await.unwrap();
        assert_eq!(blocks_a.len(), 2);
        assert_eq!(blocks_b.len(), 2);

        let qa = dev_a.query_database(&db.id, None, None, None).await.unwrap();
        let qb = dev_b.query_database(&db.id, None, None, None).await.unwrap();
        assert_eq!(
            qa.rows[0].row.properties.get("status"),
            Some(&PropertyValue::Status(Some("Done".into())))
        );
        assert_eq!(
            qa.rows[0].row.properties.get("priority"),
            Some(&PropertyValue::Select(Some("High".into())))
        );
        assert_eq!(
            qb.rows[0].row.properties.get("status"),
            Some(&PropertyValue::Status(Some("Done".into())))
        );
        assert_eq!(
            qb.rows[0].row.properties.get("priority"),
            Some(&PropertyValue::Select(Some("High".into())))
        );
    }
}
