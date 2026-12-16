use notra_core::*;
use notra_storage_sqlite::SqliteStore;
use rusqlite::Connection;
use serde_json::Value;
use std::sync::Arc;

async fn fixture() -> (tempfile::TempDir, Arc<SqliteStore>, NotraEngine, Workspace) {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(directory.path().join("workspace.db")).unwrap());
    let engine = NotraEngine::new(store.clone(), None, Some("offline-test".into()))
        .await
        .unwrap();
    let workspace = engine
        .create_workspace("Offline".into(), None, None)
        .await
        .unwrap();
    (directory, store, engine, workspace)
}

fn page(workspace: &Workspace, title: &str) -> CreatePageInput {
    CreatePageInput {
        workspace_id: workspace.id.clone(),
        parent_id: None,
        title: title.into(),
        icon: None,
        cover: None,
        initial_blocks: None,
    }
}

fn history(store: &SqliteStore, workspace: &Workspace) -> Vec<Value> {
    serde_json::from_value(
        store
            .local_command(LocalCommand::History {
                workspace_id: workspace.id.clone(),
                before: None,
                limit: Some(200),
            })
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn wal_backup_preserves_content_blobs_and_history_and_rejects_bad_input() {
    let (_directory, store, engine, workspace) = fixture().await;
    let page = engine
        .create_page(page(&workspace, "Before backup"))
        .await
        .unwrap();
    let bytes = vec![0, 255, 1, 128, 42];
    let blob = engine
        .put_blob(
            &workspace.id,
            "binary.bin".into(),
            "application/octet-stream".into(),
            bytes.clone(),
        )
        .await
        .unwrap();
    for index in 0..55 {
        engine
            .update_page(
                &page.id,
                PagePatch {
                    title: Some(format!("Version {index}")),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    let retained = history(&store, &workspace).len();
    assert!(retained > 50);
    let backup = engine.export_backup().await.unwrap();
    engine
        .update_page(
            &page.id,
            PagePatch {
                title: Some("After backup".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(engine
        .restore_backup(b"not a sqlite database")
        .await
        .is_err());
    assert_eq!(
        engine.get_page(&page.id).await.unwrap().title,
        "After backup"
    );
    let old_instance = store.local_command(LocalCommand::Status).unwrap()["instance_id"].clone();
    let recovery = engine.restore_backup(&backup).await.unwrap();
    assert!(std::path::Path::new(&recovery).exists());
    assert_eq!(engine.get_page(&page.id).await.unwrap().title, "Version 54");
    assert_eq!(engine.get_blob(&blob.id).await.unwrap().1, bytes);
    assert_eq!(history(&store, &workspace).len(), retained);
    assert_ne!(
        store.local_command(LocalCommand::Status).unwrap()["instance_id"],
        old_instance
    );
    assert!(!engine
        .search(&workspace.id, "Version", 20)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_failed_multi_entity_command_rolls_back_content_indexes_and_history() {
    let (directory, store, engine, workspace) = fixture().await;
    let connection = Connection::open(directory.path().join("workspace.db")).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_block BEFORE INSERT ON blocks WHEN NEW.plain_text='fail' BEGIN SELECT RAISE(FAIL,'injected disk failure'); END;").unwrap();
    let before = history(&store, &workspace).len();
    let mut events = engine.subscribe();
    let mut input = page(&workspace, "Must not survive");
    input.initial_blocks = Some(vec![
        BlockContent::Paragraph {
            rich_text: vec![RichTextSpan::plain("first block emits an event")],
            color: NotionColor::Default,
        },
        BlockContent::Paragraph {
            rich_text: vec![RichTextSpan::plain("fail")],
            color: NotionColor::Default,
        },
    ]);
    let response = dispatch_command(&engine, NotraCommand::CreatePage(input)).await;
    assert!(!response.ok);
    assert!(response.error.unwrap().contains("injected disk failure"));
    assert!(engine
        .list_pages(&workspace.id, false)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(history(&store, &workspace).len(), before);
    assert!(engine
        .search(&workspace.id, "survive", 20)
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    connection
        .execute_batch("DROP TRIGGER reject_block")
        .unwrap();
    assert!(
        dispatch_command(
            &engine,
            NotraCommand::CreatePage(page(&workspace, "Committed"))
        )
        .await
        .ok
    );
    assert!(events.try_recv().is_ok());
}

#[tokio::test]
async fn entity_versions_can_restore_database_rows_without_expiring_old_versions() {
    let (_directory, store, engine, workspace) = fixture().await;
    let db = engine
        .create_database(CreateDatabaseInput {
            workspace_id: workspace.id.clone(),
            page_id: None,
            title: "Tasks".into(),
            icon: None,
            properties: None,
            views: None,
        })
        .await
        .unwrap();
    let row = engine
        .create_database_row(&db.id, std::collections::BTreeMap::new(), None)
        .await
        .unwrap();
    let original = history(&store, &workspace)
        .into_iter()
        .find(|r| r["entity_id"] == row.id && r["entity_type"] == "database_rows")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    engine.delete_database_row(&row.id).await.unwrap();
    store
        .local_command(LocalCommand::RestoreRevision { id: original })
        .unwrap();
    assert!(store
        .get_database_row(&row.id)
        .await
        .unwrap()
        .unwrap()
        .deleted_at
        .is_none());
    let versions = history(&store, &workspace);
    assert!(versions.iter().any(|r| r["id"] == original));
    store
        .local_command(LocalCommand::DeleteRevision { id: original })
        .unwrap();
    assert!(!history(&store, &workspace)
        .iter()
        .any(|r| r["id"] == original));
}

#[tokio::test]
async fn backup_rejects_unexpected_schema_without_changing_live_data() {
    let (directory, _store, engine, workspace) = fixture().await;
    let page = engine
        .create_page(page(&workspace, "Keep me"))
        .await
        .unwrap();
    let file = directory.path().join("modified.notra");
    std::fs::write(&file, engine.export_backup().await.unwrap()).unwrap();
    let connection = Connection::open(&file).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER unexpected AFTER INSERT ON pages BEGIN DELETE FROM workspaces; END;",
        )
        .unwrap();
    drop(connection);
    assert!(engine
        .restore_backup(&std::fs::read(&file).unwrap())
        .await
        .is_err());
    assert_eq!(engine.get_page(&page.id).await.unwrap().title, "Keep me");
    let connection = Connection::open(&file).unwrap();
    connection
        .execute_batch("DROP TRIGGER unexpected; PRAGMA user_version=999;")
        .unwrap();
    drop(connection);
    assert!(engine
        .restore_backup(&std::fs::read(&file).unwrap())
        .await
        .is_err());
    assert_eq!(engine.get_page(&page.id).await.unwrap().title, "Keep me");
}

#[tokio::test]
async fn a_child_revision_requires_its_purged_parent_and_preserves_the_pre_restore_state() {
    let (_directory, store, engine, workspace) = fixture().await;
    let page = engine
        .create_page(page(&workspace, "Parent"))
        .await
        .unwrap();
    let block = engine
        .create_block(CreateBlockInput {
            page_id: page.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Paragraph {
                rich_text: vec![RichTextSpan::plain("Recover me")],
                color: NotionColor::Default,
            },
        })
        .await
        .unwrap();
    let versions = history(&store, &workspace);
    let block_revision = versions
        .iter()
        .find(|r| r["entity_id"] == block.id)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let page_revision = versions.iter().find(|r| r["entity_id"] == page.id).unwrap()["id"]
        .as_i64()
        .unwrap();
    store.purge_page(&page.id).await.unwrap();
    assert!(store
        .local_command(LocalCommand::RestoreRevision { id: block_revision })
        .is_err());
    assert!(store.get_block(&block.id).await.unwrap().is_none());
    store
        .local_command(LocalCommand::RestoreRevision { id: page_revision })
        .unwrap();
    store
        .local_command(LocalCommand::RestoreRevision { id: block_revision })
        .unwrap();
    assert_eq!(
        store
            .get_block(&block.id)
            .await
            .unwrap()
            .unwrap()
            .content
            .plain_text(),
        "Recover me"
    );
    engine
        .update_page(
            &page.id,
            PagePatch {
                title: Some("Preserve current title".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .local_command(LocalCommand::RestoreRevision { id: page_revision })
        .unwrap();
    let saved = history(&store, &workspace)
        .into_iter()
        .find(|r| r["entity_id"] == page.id && r["operation"] == "before_restore")
        .unwrap();
    let value = store
        .local_command(LocalCommand::Revision {
            id: saved["id"].as_i64().unwrap(),
        })
        .unwrap();
    assert!(value["data_json"]
        .as_str()
        .unwrap()
        .contains("Preserve current title"));
}

#[tokio::test]
async fn outgoing_events_survive_failures_and_use_stable_unique_ids() {
    let (directory, store, engine, workspace) = fixture().await;
    let connection = Connection::open(directory.path().join("workspace.db")).unwrap();
    connection
        .execute(
            "INSERT INTO webhooks VALUES ('hook',?1,'https://example.invalid/events',1)",
            [&workspace.id],
        )
        .unwrap();
    engine
        .create_page(page(&workspace, "Queued event"))
        .await
        .unwrap();
    let first = store.claim_webhook(100).unwrap().unwrap();
    assert!(first.event_id.contains(':'));
    assert!(store.claim_webhook(100).unwrap().is_none());
    store
        .finish_webhook(&first, 100, Some("endpoint unavailable"))
        .unwrap();
    assert!(store.claim_webhook(104).unwrap().is_none());
    let retry = store.claim_webhook(105).unwrap().unwrap();
    assert_eq!(retry.event_id, first.event_id);
    store.finish_webhook(&retry, 105, None).unwrap();
    assert!(store.claim_webhook(1000).unwrap().is_none());
    let backup = engine.export_backup().await.unwrap();
    let recovery = engine.restore_backup(&backup).await.unwrap();
    assert!(std::path::Path::new(&recovery).exists());
    let hooks = store
        .local_command(LocalCommand::ListWebhooks {
            workspace_id: workspace.id.clone(),
        })
        .unwrap();
    assert_eq!(hooks[0]["enabled"], false);
    assert_eq!(hooks[0]["pending"], 0);
}

#[tokio::test]
async fn missed_recurring_reminders_are_leased_and_advanced_without_a_notification_storm() {
    let (directory, store, _engine, workspace) = fixture().await;
    store
        .local_command(LocalCommand::SaveReminder {
            id: Some("reminder".into()),
            workspace_id: workspace.id.clone(),
            page_id: None,
            title: "Stretch".into(),
            due_at: "1970-01-01T00:01:00Z".into(),
            repeat_minutes: Some(1),
        })
        .unwrap();
    let first = store.claim_reminder(3600).unwrap().unwrap();
    let other = SqliteStore::open(directory.path().join("workspace.db")).unwrap();
    assert!(other.claim_reminder(3600).unwrap().is_none());
    store.finish_reminder(&first, 3600, None).unwrap();
    assert!(store.claim_reminder(3600).unwrap().is_none());
    let reminders = store
        .local_command(LocalCommand::ListReminders {
            workspace_id: workspace.id,
        })
        .unwrap();
    assert_eq!(reminders[0]["due_at"], 3660);
    assert_eq!(reminders[0]["last_missed_at"], 3600);
    let next = store.claim_reminder(3660).unwrap().unwrap();
    store
        .finish_reminder(&next, 3660, Some("permission denied"))
        .unwrap();
    assert!(store.claim_reminder(3670).unwrap().is_none());
    assert!(store.claim_reminder(3720).unwrap().is_some());
}

#[tokio::test]
async fn an_old_worker_cannot_complete_an_edited_or_restored_reminder() {
    let (_directory, store, engine, workspace) = fixture().await;
    let save = |title: &str| LocalCommand::SaveReminder {
        id: Some("r".into()),
        workspace_id: workspace.id.clone(),
        page_id: None,
        title: title.into(),
        due_at: "1970-01-01T00:01:00Z".into(),
        repeat_minutes: None,
    };
    store.local_command(save("Original")).unwrap();
    let old = store.claim_reminder(100).unwrap().unwrap();
    store.local_command(save("Edited")).unwrap();
    store.finish_reminder(&old, 100, None).unwrap();
    let edited = store.claim_reminder(100).unwrap().unwrap();
    assert_eq!(edited.title, "Edited");
    let backup = engine.export_backup().await.unwrap();
    engine.restore_backup(&backup).await.unwrap();
    store.finish_reminder(&edited, 100, None).unwrap();
    assert!(store.claim_reminder(100).unwrap().is_some());
}

#[tokio::test]
async fn an_old_webhook_acknowledgment_cannot_complete_a_reused_queue_id_after_restore() {
    let (directory, store, engine, workspace) = fixture().await;
    let connection = Connection::open(directory.path().join("workspace.db")).unwrap();
    connection
        .execute(
            "INSERT INTO webhooks VALUES ('hook',?1,'https://example.invalid/events',1)",
            [&workspace.id],
        )
        .unwrap();
    let backup = engine.export_backup().await.unwrap();
    engine
        .create_page(page(&workspace, "Old instance"))
        .await
        .unwrap();
    let old = store.claim_webhook(100).unwrap().unwrap();
    engine.restore_backup(&backup).await.unwrap();
    connection
        .execute("UPDATE webhooks SET enabled=1 WHERE id='hook'", [])
        .unwrap();
    engine
        .create_page(page(&workspace, "Restored instance"))
        .await
        .unwrap();
    store.finish_webhook(&old, 100, None).unwrap();
    let current = store
        .claim_webhook(100)
        .unwrap()
        .expect("The new event must remain pending");
    assert_eq!(current.id, old.id);
    assert_ne!(current.event_id, old.event_id);
}
