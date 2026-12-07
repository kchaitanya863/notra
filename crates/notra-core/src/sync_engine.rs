//! Offline-First Multi-Device Sync Engine using Hybrid Logical Clocks (HLC),
//! Field-Level LWW Merge, Tombstones, and Monotonic Server Sequence Cursors.

use crate::error::{NotraError, Result};
use crate::hlc::{Hlc, HlcClock};
use crate::model::{
    Block, Comment, Database, DatabaseRow, EntityType, Page, PageSnapshot, SyncConflict, SyncOp,
    SyncReport, Workspace,
};
use crate::traits::{CloudSyncTransport, LocalStore};
use chrono::Utc;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

pub const META_DEVICE_ID: &str = "device_id";
pub const META_LAST_SERVER_SEQ: &str = "last_server_seq";
pub const META_LAST_SYNCED_AT: &str = "last_synced_at";
pub const META_LAST_HLC: &str = "last_hlc";
pub const META_LAST_SYNCED_HLC: &str = "last_synced_hlc";

/// Perform one full bidirectional sync cycle:
/// 1. Pull remote operations since `last_server_seq` and merge field-by-field via HLC LWW.
/// 2. Push pending local outbox operations to Neon DB idempotently.
/// 3. Pull any interleaved remote operations assigned between our push and cursor.
/// 4. Persist updated `last_server_seq`, `last_hlc`, and `last_synced_at`.
pub async fn run_sync_cycle(
    store: &Arc<dyn LocalStore>,
    transport: &Arc<dyn CloudSyncTransport>,
    clock: &Arc<HlcClock>,
    device_id: &str,
) -> Result<SyncReport> {
    let started = Instant::now();
    let mut report = SyncReport::default();

    // Ensure remote Neon schema exists
    transport.ensure_schema().await?;

    let mut cursor: i64 = store
        .get_sync_meta(META_LAST_SERVER_SEQ)
        .await?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let sync_floor = store
        .get_sync_meta(META_LAST_SYNCED_HLC)
        .await?
        .and_then(|s| Hlc::parse_sortable(&s));

    // Phase 1: Pull remote deltas first so we merge before pushing
    let (pulled1, applied1, conflicts1, next_cursor) = pull_and_merge_loop(
        store,
        transport,
        clock,
        device_id,
        cursor,
        sync_floor.as_ref(),
    )
    .await?;
    report.pulled_ops += pulled1;
    report.applied_ops += applied1;
    report.conflicts_detected += conflicts1;
    cursor = next_cursor;

    // Phase 2: Push pending local ops in batches
    loop {
        let pending = store.get_unsynced_ops(200).await?;
        if pending.is_empty() {
            break;
        }
        let acked = transport.push_ops(&pending).await?;
        if acked.is_empty() {
            break;
        }
        report.pushed_ops += acked.len();
        store.mark_ops_synced(&acked).await?;
        if pending.len() < 200 {
            break;
        }
    }

    // Phase 3: Final pull to catch any concurrent writes & advance cursor past our own pushed ops
    let (pulled2, applied2, conflicts2, final_cursor) = pull_and_merge_loop(
        store,
        transport,
        clock,
        device_id,
        cursor,
        sync_floor.as_ref(),
    )
    .await?;
    report.pulled_ops += pulled2;
    report.applied_ops += applied2;
    report.conflicts_detected += conflicts2;
    cursor = final_cursor;

    // Persist cursor, timestamps, and synced HLC watermark
    let watermark = clock.tick();
    store
        .set_sync_meta(META_LAST_SERVER_SEQ, &cursor.to_string())
        .await?;
    store
        .set_sync_meta(META_LAST_SYNCED_AT, &Utc::now().to_rfc3339())
        .await?;
    store
        .set_sync_meta(META_LAST_SYNCED_HLC, &watermark.to_sortable_string())
        .await?;

    report.new_server_seq = cursor;
    report.duration_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

async fn pull_and_merge_loop(
    store: &Arc<dyn LocalStore>,
    transport: &Arc<dyn CloudSyncTransport>,
    clock: &Arc<HlcClock>,
    local_device_id: &str,
    mut cursor: i64,
    sync_floor: Option<&Hlc>,
) -> Result<(usize, usize, usize, i64)> {
    let mut total_pulled = 0usize;
    let mut total_applied = 0usize;
    let mut total_conflicts = 0usize;

    loop {
        let ops = transport.pull_ops(None, cursor, 500).await?;
        if ops.is_empty() {
            break;
        }
        let batch_len = ops.len();
        for op in ops {
            if let Some(seq) = op.server_seq {
                if seq > cursor {
                    cursor = seq;
                }
            }
            // Advance local HLC clock to preserve causality
            let merged_hlc = clock.receive(&op.hlc);
            let _ = store
                .set_sync_meta(META_LAST_HLC, &merged_hlc.to_sortable_string())
                .await;

            // Skip re-applying our own echoed ops
            if op.device_id == local_device_id {
                continue;
            }
            total_pulled += 1;

            let (applied, conflicts) =
                apply_remote_op(store, &op, local_device_id, sync_floor).await?;
            if applied {
                total_applied += 1;
            }
            total_conflicts += conflicts;
        }

        if batch_len < 500 {
            break;
        }
    }

    Ok((total_pulled, total_applied, total_conflicts, cursor))
}

/// Applies a single remote `SyncOp` using deterministic Field-Level HLC Last-Write-Wins merge.
pub async fn apply_remote_op(
    store: &Arc<dyn LocalStore>,
    op: &SyncOp,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
) -> Result<(bool, usize)> {
    let mut conflicts = Vec::new();
    let applied = match op.entity_type {
        EntityType::Workspace => {
            let remote: Workspace = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Workspace payload: {e}")))?;
            match store.get_workspace(&remote.id).await? {
                None => {
                    store.upsert_workspace(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) = merge_workspace(
                        &local,
                        &remote,
                        local_device_id,
                        sync_floor,
                        &mut conflicts,
                    );
                    if changed {
                        store.upsert_workspace(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::Page => {
            let remote: Page = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Page payload: {e}")))?;
            match store.get_page(&remote.id).await? {
                None => {
                    store.upsert_page(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) =
                        merge_page(&local, &remote, local_device_id, sync_floor, &mut conflicts);
                    if changed {
                        store.upsert_page(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::Block => {
            let remote: Block = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Block payload: {e}")))?;
            match store.get_block(&remote.id).await? {
                None => {
                    store.upsert_block(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) =
                        merge_block(&local, &remote, local_device_id, sync_floor, &mut conflicts);
                    if changed {
                        store.upsert_block(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::Database => {
            let remote: Database = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Database payload: {e}")))?;
            match store.get_database(&remote.id).await? {
                None => {
                    store.upsert_database(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) = merge_database(
                        &local,
                        &remote,
                        local_device_id,
                        sync_floor,
                        &mut conflicts,
                    );
                    if changed {
                        store.upsert_database(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::DatabaseRow => {
            let remote: DatabaseRow = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid DatabaseRow payload: {e}")))?;
            match store.get_database_row(&remote.id).await? {
                None => {
                    store.upsert_database_row(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) = merge_database_row(
                        &local,
                        &remote,
                        local_device_id,
                        sync_floor,
                        &mut conflicts,
                    );
                    if changed {
                        store.upsert_database_row(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::Comment => {
            let remote: Comment = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Comment payload: {e}")))?;
            match store.get_comment(&remote.id).await? {
                None => {
                    store.upsert_comment(&remote).await?;
                    true
                }
                Some(local) => {
                    let (merged, changed) = merge_comment(
                        &local,
                        &remote,
                        local_device_id,
                        sync_floor,
                        &mut conflicts,
                    );
                    if changed {
                        store.upsert_comment(&merged).await?;
                    }
                    changed
                }
            }
        }
        EntityType::Snapshot => {
            let remote: PageSnapshot = serde_json::from_value(op.payload.clone())
                .map_err(|e| NotraError::Sync(format!("Invalid Snapshot payload: {e}")))?;
            if store.get_snapshot(&remote.id).await?.is_none() {
                store.save_snapshot(&remote).await?;
                true
            } else {
                false
            }
        }
    };

    let conflict_count = conflicts.len();
    for c in conflicts {
        store.record_conflict(&c).await?;
    }
    Ok((applied, conflict_count))
}

fn field_hlc<'a>(map: &'a BTreeMap<String, Hlc>, fallback: &'a Hlc, key: &str) -> &'a Hlc {
    map.get(key).unwrap_or(fallback)
}

#[allow(clippy::too_many_arguments)]
fn merge_field<T: Clone + PartialEq + serde::Serialize>(
    entity_type: EntityType,
    workspace_id: &str,
    entity_id: &str,
    field_name: &str,
    local_val: &mut T,
    remote_val: &T,
    local_hlcs: &mut BTreeMap<String, Hlc>,
    local_fallback: &Hlc,
    remote_hlcs: &BTreeMap<String, Hlc>,
    remote_fallback: &Hlc,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> bool {
    let l_hlc = field_hlc(local_hlcs, local_fallback, field_name).clone();
    let r_hlc = field_hlc(remote_hlcs, remote_fallback, field_name).clone();

    // True concurrent conflict: BOTH devices independently edited this exact field
    // after the last sync watermark!
    let is_concurrent_conflict = |l: &Hlc, r: &Hlc| -> bool {
        let local_dirty = sync_floor.map(|f| l > f).unwrap_or(false);
        let remote_dirty = sync_floor.map(|f| r > f).unwrap_or(false);
        local_dirty && remote_dirty && l.node_id == local_device_id && r.node_id != local_device_id
    };

    if r_hlc > l_hlc {
        let values_differ = *local_val != *remote_val;
        if values_differ && is_concurrent_conflict(&l_hlc, &r_hlc) {
            conflicts.push(SyncConflict {
                id: Uuid::new_v4().to_string(),
                workspace_id: workspace_id.to_string(),
                entity_type,
                entity_id: entity_id.to_string(),
                field_name: field_name.to_string(),
                local_hlc: l_hlc,
                remote_hlc: r_hlc.clone(),
                local_value: serde_json::to_value(&*local_val).unwrap_or_default(),
                remote_value: serde_json::to_value(remote_val).unwrap_or_default(),
                winner: "remote".to_string(),
                resolved_at: Utc::now(),
            });
        }
        *local_val = remote_val.clone();
        local_hlcs.insert(field_name.to_string(), r_hlc);
        true
    } else if l_hlc > r_hlc {
        let values_differ = *local_val != *remote_val;
        if values_differ && is_concurrent_conflict(&l_hlc, &r_hlc) {
            conflicts.push(SyncConflict {
                id: Uuid::new_v4().to_string(),
                workspace_id: workspace_id.to_string(),
                entity_type,
                entity_id: entity_id.to_string(),
                field_name: field_name.to_string(),
                local_hlc: l_hlc,
                remote_hlc: r_hlc,
                local_value: serde_json::to_value(&*local_val).unwrap_or_default(),
                remote_value: serde_json::to_value(remote_val).unwrap_or_default(),
                winner: "local".to_string(),
                resolved_at: Utc::now(),
            });
        }
        false
    } else {
        false
    }
}

pub fn merge_workspace(
    local: &Workspace,
    remote: &Workspace,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (Workspace, bool) {
    let mut m = local.clone();
    let mut changed = false;
    macro_rules! mf {
        ($field:ident) => {
            changed |= merge_field(
                EntityType::Workspace,
                &local.id,
                &local.id,
                stringify!($field),
                &mut m.$field,
                &remote.$field,
                &mut m.field_hlcs,
                &local.updated_hlc,
                &remote.field_hlcs,
                &remote.updated_hlc,
                local_device_id,
                sync_floor,
                conflicts,
            );
        };
    }
    mf!(name);
    mf!(icon);
    mf!(description);
    mf!(deleted_at);
    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

pub fn merge_page(
    local: &Page,
    remote: &Page,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (Page, bool) {
    let mut m = local.clone();
    let mut changed = false;
    macro_rules! mf {
        ($field:ident) => {
            changed |= merge_field(
                EntityType::Page,
                &local.workspace_id,
                &local.id,
                stringify!($field),
                &mut m.$field,
                &remote.$field,
                &mut m.field_hlcs,
                &local.updated_hlc,
                &remote.field_hlcs,
                &remote.updated_hlc,
                local_device_id,
                sync_floor,
                conflicts,
            );
        };
    }
    mf!(parent_id);
    mf!(title);
    mf!(icon);
    mf!(cover);
    mf!(style);
    mf!(position);
    mf!(is_favorite);
    mf!(is_template);
    mf!(is_archived);
    mf!(deleted_at);

    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

pub fn merge_block(
    local: &Block,
    remote: &Block,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (Block, bool) {
    let mut m = local.clone();
    let mut changed = false;
    macro_rules! mf {
        ($field:ident) => {
            changed |= merge_field(
                EntityType::Block,
                &local.workspace_id,
                &local.id,
                stringify!($field),
                &mut m.$field,
                &remote.$field,
                &mut m.field_hlcs,
                &local.updated_hlc,
                &remote.field_hlcs,
                &remote.updated_hlc,
                local_device_id,
                sync_floor,
                conflicts,
            );
        };
    }
    mf!(page_id);
    mf!(parent_block_id);
    mf!(position);
    mf!(content);
    mf!(deleted_at);

    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

pub fn merge_database(
    local: &Database,
    remote: &Database,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (Database, bool) {
    let mut m = local.clone();
    let mut changed = false;
    macro_rules! mf {
        ($field:ident) => {
            changed |= merge_field(
                EntityType::Database,
                &local.workspace_id,
                &local.id,
                stringify!($field),
                &mut m.$field,
                &remote.$field,
                &mut m.field_hlcs,
                &local.updated_hlc,
                &remote.field_hlcs,
                &remote.updated_hlc,
                local_device_id,
                sync_floor,
                conflicts,
            );
        };
    }
    mf!(title);
    mf!(icon);
    mf!(description);
    mf!(properties);
    mf!(views);
    mf!(deleted_at);

    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

pub fn merge_database_row(
    local: &DatabaseRow,
    remote: &DatabaseRow,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (DatabaseRow, bool) {
    let mut m = local.clone();
    let mut changed = false;
    changed |= merge_field(
        EntityType::DatabaseRow,
        &local.workspace_id,
        &local.id,
        "position",
        &mut m.position,
        &remote.position,
        &mut m.field_hlcs,
        &local.updated_hlc,
        &remote.field_hlcs,
        &remote.updated_hlc,
        local_device_id,
        sync_floor,
        conflicts,
    );
    changed |= merge_field(
        EntityType::DatabaseRow,
        &local.workspace_id,
        &local.id,
        "deleted_at",
        &mut m.deleted_at,
        &remote.deleted_at,
        &mut m.field_hlcs,
        &local.updated_hlc,
        &remote.field_hlcs,
        &remote.updated_hlc,
        local_device_id,
        sync_floor,
        conflicts,
    );

    let mut all_keys: Vec<String> = m.properties.keys().cloned().collect();
    for k in remote.properties.keys() {
        if !all_keys.contains(k) {
            all_keys.push(k.clone());
        }
    }

    for key in all_keys {
        let field_key = format!("prop:{key}");
        let mut l_val = m
            .properties
            .get(&key)
            .cloned()
            .unwrap_or(crate::model::PropertyValue::Empty);
        let r_val = remote
            .properties
            .get(&key)
            .cloned()
            .unwrap_or(crate::model::PropertyValue::Empty);

        let l_hlc = m.field_hlcs.get(&field_key).cloned();
        let r_hlc = remote.field_hlcs.get(&field_key).cloned();

        match (l_hlc, r_hlc) {
            (None, Some(rh)) => {
                m.properties.insert(key, r_val);
                m.field_hlcs.insert(field_key, rh);
                changed = true;
            }
            (Some(_), None) => {}
            (Some(_), Some(_)) | (None, None) => {
                let c = merge_field(
                    EntityType::DatabaseRow,
                    &local.workspace_id,
                    &local.id,
                    &field_key,
                    &mut l_val,
                    &r_val,
                    &mut m.field_hlcs,
                    &local.updated_hlc,
                    &remote.field_hlcs,
                    &remote.updated_hlc,
                    local_device_id,
                    sync_floor,
                    conflicts,
                );
                if c {
                    m.properties.insert(key, l_val);
                    changed = true;
                }
            }
        }
    }

    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

pub fn merge_comment(
    local: &Comment,
    remote: &Comment,
    local_device_id: &str,
    sync_floor: Option<&Hlc>,
    conflicts: &mut Vec<SyncConflict>,
) -> (Comment, bool) {
    let mut m = local.clone();
    let mut changed = false;
    macro_rules! mf {
        ($field:ident) => {
            changed |= merge_field(
                EntityType::Comment,
                &local.workspace_id,
                &local.id,
                stringify!($field),
                &mut m.$field,
                &remote.$field,
                &mut m.field_hlcs,
                &local.updated_hlc,
                &remote.field_hlcs,
                &remote.updated_hlc,
                local_device_id,
                sync_floor,
                conflicts,
            );
        };
    }
    mf!(body);
    mf!(resolved);
    mf!(deleted_at);

    if remote.updated_hlc > m.updated_hlc {
        m.updated_hlc = remote.updated_hlc.clone();
        m.updated_at = remote.updated_at;
    }
    (m, changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PageIcon, PropertyValue};

    #[test]
    fn field_level_page_merge_preserves_independent_offline_edits() {
        let base_hlc = Hlc::new(1000, 0, "dev-a");
        let sync_floor = Hlc::new(1500, 0, "dev-a");
        let base_page = Page::new(
            "p1".into(),
            "ws1".into(),
            None,
            "Initial".into(),
            "V".into(),
            base_hlc,
        );

        let mut dev_a = base_page.clone();
        let hlc_a = Hlc::new(2000, 0, "dev-a");
        dev_a.title = "Renamed on Laptop".into();
        dev_a.field_hlcs.insert("title".into(), hlc_a.clone());
        dev_a.updated_hlc = hlc_a;

        let mut dev_b = base_page.clone();
        let hlc_b = Hlc::new(2500, 0, "dev-b");
        dev_b.is_favorite = true;
        dev_b.icon = Some(PageIcon::Emoji { emoji: "🚀".into() });
        dev_b.field_hlcs.insert("is_favorite".into(), hlc_b.clone());
        dev_b.field_hlcs.insert("icon".into(), hlc_b.clone());
        dev_b.updated_hlc = hlc_b;

        let mut conflicts = Vec::new();
        let (merged, changed) =
            merge_page(&dev_a, &dev_b, "dev-a", Some(&sync_floor), &mut conflicts);
        assert!(changed);
        assert_eq!(merged.title, "Renamed on Laptop");
        assert!(merged.is_favorite);
        assert_eq!(merged.icon, Some(PageIcon::Emoji { emoji: "🚀".into() }));
        assert!(
            conflicts.is_empty(),
            "disjoint edits should produce zero conflicts"
        );
    }

    #[test]
    fn same_field_concurrent_offline_edit_records_conflict_and_resolves_deterministically() {
        let base_hlc = Hlc::new(1000, 0, "dev-a");
        let sync_floor = Hlc::new(1500, 0, "dev-a");
        let base_page = Page::new(
            "p1".into(),
            "ws1".into(),
            None,
            "Initial".into(),
            "V".into(),
            base_hlc,
        );

        let mut dev_a = base_page.clone();
        let hlc_a = Hlc::new(2000, 0, "dev-a");
        dev_a.title = "Title A".into();
        dev_a.field_hlcs.insert("title".into(), hlc_a.clone());
        dev_a.updated_hlc = hlc_a;

        let mut dev_b = base_page.clone();
        let hlc_b = Hlc::new(2500, 0, "dev-b");
        dev_b.title = "Title B".into();
        dev_b.field_hlcs.insert("title".into(), hlc_b.clone());
        dev_b.updated_hlc = hlc_b;

        let mut conflicts = Vec::new();
        let (merged, changed) =
            merge_page(&dev_a, &dev_b, "dev-a", Some(&sync_floor), &mut conflicts);
        assert!(changed);
        assert_eq!(merged.title, "Title B");
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].field_name, "title");
        assert_eq!(conflicts[0].winner, "remote");
    }

    #[test]
    fn database_row_merges_per_cell_without_data_loss() {
        let base_hlc = Hlc::new(1000, 0, "dev-a");
        let sync_floor = Hlc::new(1500, 0, "dev-a");
        let mut props = BTreeMap::new();
        props.insert("title".into(), PropertyValue::Title("Task 1".into()));
        props.insert("status".into(), PropertyValue::Status(Some("Todo".into())));
        props.insert("priority".into(), PropertyValue::Select(Some("Low".into())));
        let base = DatabaseRow::new(
            "r1".into(),
            "ws1".into(),
            "db1".into(),
            "p1".into(),
            "V".into(),
            props,
            base_hlc,
        );

        let mut dev_a = base.clone();
        let hlc_a = Hlc::new(2000, 0, "dev-a");
        dev_a
            .properties
            .insert("status".into(), PropertyValue::Status(Some("Done".into())));
        dev_a.field_hlcs.insert("prop:status".into(), hlc_a.clone());
        dev_a.updated_hlc = hlc_a;

        let mut dev_b = base.clone();
        let hlc_b = Hlc::new(2100, 0, "dev-b");
        dev_b.properties.insert(
            "priority".into(),
            PropertyValue::Select(Some("Urgent".into())),
        );
        dev_b
            .field_hlcs
            .insert("prop:priority".into(), hlc_b.clone());
        dev_b.updated_hlc = hlc_b;

        let mut conflicts = Vec::new();
        let (merged, changed) =
            merge_database_row(&dev_a, &dev_b, "dev-a", Some(&sync_floor), &mut conflicts);
        assert!(changed);
        assert_eq!(
            merged.properties.get("status"),
            Some(&PropertyValue::Status(Some("Done".into())))
        );
        assert_eq!(
            merged.properties.get("priority"),
            Some(&PropertyValue::Select(Some("Urgent".into())))
        );
        assert!(conflicts.is_empty());
    }
}
