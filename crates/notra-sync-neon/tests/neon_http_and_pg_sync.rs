use notra_core::{
    BlockContent, CreateBlockInput, CreatePageInput, NotraEngine, NotionColor, PageIcon, PagePatch,
    RichTextSpan,
};
use notra_storage_sqlite::SqliteStore;
use notra_sync_neon::{build_neon_transport, NeonConfig, NeonHttpTransport, NeonTransportMode};
use std::sync::Arc;

/// Tests Neon Serverless HTTP SQL transport (`POST /sql` with `Neon-Connection-String` header)
/// against a lightweight local mock Neon HTTP SQL server.
#[tokio::test]
async fn neon_http_sql_protocol_roundtrip() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // Minimal HTTP/1.1 mock of Neon's POST /sql endpoint
    let server_task = tokio::spawn(async move {
        let mut ops_rows: Vec<serde_json::Value> = Vec::new();
        let mut next_seq: i64 = 0;

        for _ in 0..40 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let body_start = req.find("\r\n\r\n").map(|i| i + 4).unwrap_or(req.len());
            let body = &req[body_start..];
            assert!(
                req.to_lowercase().contains("neon-connection-string:"),
                "Neon HTTP SQL request must include Neon-Connection-String header"
            );

            let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let sql = parsed["query"].as_str().unwrap_or("");
            let params = parsed["params"].as_array().cloned().unwrap_or_default();

            let resp_json = if sql.contains("SELECT version()") {
                serde_json::json!({
                    "rows": [{ "ver": "PostgreSQL 16.4 (Neon Serverless)", "db": "neondb" }]
                })
            } else if sql.contains("INSERT INTO notra_ops") {
                next_seq += 1;
                let seq = next_seq;
                ops_rows.push(serde_json::json!({
                    "server_seq": seq,
                    "op_id": params[0],
                    "workspace_id": params[1],
                    "device_id": params[2],
                    "entity_type": params[3],
                    "entity_id": params[4],
                    "op_kind": params[5],
                    "hlc_sortable": params[6],
                    "payload": params[7],
                    "created_at": params[8],
                }));
                serde_json::json!({ "rows": [{ "server_seq": seq }] })
            } else if sql.contains("FROM notra_ops") && sql.contains("server_seq >") {
                let since = params[0].as_i64().unwrap_or(0);
                let matching: Vec<_> = ops_rows
                    .iter()
                    .filter(|r| r["server_seq"].as_i64().unwrap_or(0) > since)
                    .cloned()
                    .collect();
                serde_json::json!({ "rows": matching })
            } else {
                serde_json::json!({ "rows": [] })
            };

            let resp_body = serde_json::to_string(&resp_json).unwrap();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = sock.write_all(http_resp.as_bytes()).await;
        }
    });

    let cfg = NeonConfig::parse(
        "postgresql://neondb_owner:pass@ep-test.us-east-2.aws.neon.tech/neondb?sslmode=require",
        NeonTransportMode::NeonHttpSql,
    )
    .unwrap();
    let transport = Arc::new(
        NeonHttpTransport::with_endpoint(cfg, format!("http://{addr}/sql")).unwrap(),
    );

    let store_a = Arc::new(SqliteStore::open_in_memory().unwrap());
    let dev_a = NotraEngine::new(store_a, Some(transport.clone()), Some("http-dev-a".into()))
        .await
        .unwrap();

    let health = dev_a.test_cloud_connection().await.unwrap();
    assert!(health.contains("neondb"));

    let ws = dev_a
        .create_workspace("Neon HTTP WS".into(), Some("⚡".into()), None)
        .await
        .unwrap();
    let page = dev_a
        .create_page(CreatePageInput {
            workspace_id: ws.id.clone(),
            parent_id: None,
            title: "Synced over Neon HTTP SQL".into(),
            icon: None,
            cover: None,
            initial_blocks: None,
        })
        .await
        .unwrap();

    let push_rep = dev_a.sync_now().await.unwrap();
    assert_eq!(push_rep.pushed_ops, 2);

    // Second device pulls over Neon HTTP SQL!
    let store_b = Arc::new(SqliteStore::open_in_memory().unwrap());
    let dev_b = NotraEngine::new(store_b, Some(transport.clone()), Some("http-dev-b".into()))
        .await
        .unwrap();
    let pull_rep = dev_b.sync_now().await.unwrap();
    assert_eq!(pull_rep.applied_ops, 2);
    assert_eq!(
        dev_b.get_page(&page.id).await.unwrap().title,
        "Synced over Neon HTTP SQL"
    );

    server_task.abort();
}

/// Real PostgreSQL / Neon DB wire-protocol multi-device sync integration test.
/// Runs automatically when `TEST_POSTGRES_URL` env var is set (e.g. Docker Postgres or real Neon DB).
#[tokio::test]
async fn real_postgres_neon_wire_multi_device_sync() {
    let Ok(pg_url) = std::env::var("TEST_POSTGRES_URL") else {
        eprintln!("Skipping real_postgres_neon_wire_multi_device_sync (set TEST_POSTGRES_URL to run)");
        return;
    };

    let transport_a = build_neon_transport(&pg_url, NeonTransportMode::PostgresWire).unwrap();
    let transport_b = build_neon_transport(&pg_url, NeonTransportMode::PostgresWire).unwrap();

    let store_a = Arc::new(SqliteStore::open_in_memory().unwrap());
    let store_b = Arc::new(SqliteStore::open_in_memory().unwrap());

    let dev_a = NotraEngine::new(store_a, Some(transport_a), Some("pg-laptop".into()))
        .await
        .unwrap();
    let dev_b = NotraEngine::new(store_b, Some(transport_b), Some("pg-iphone".into()))
        .await
        .unwrap();

    let info = dev_a.test_cloud_connection().await.unwrap();
    assert!(info.contains("PostgreSQL"), "unexpected health info: {info}");

    // Device A creates workspace + page + block + blob & syncs to real Postgres
    let ws = dev_a
        .create_workspace("Real PG Workspace".into(), Some("🐘".into()), None)
        .await
        .unwrap();
    let page = dev_a
        .create_page(CreatePageInput {
            workspace_id: ws.id.clone(),
            parent_id: None,
            title: "Neon Sync Live Test".into(),
            icon: None,
            cover: None,
            initial_blocks: None,
        })
        .await
        .unwrap();
    dev_a
        .create_block(CreateBlockInput {
            page_id: page.id.clone(),
            parent_block_id: None,
            after_block_id: None,
            before_block_id: None,
            content: BlockContent::Todo {
                rich_text: vec![RichTextSpan::plain("Verify real Postgres replication")],
                checked: true,
                color: NotionColor::Default,
            },
        })
        .await
        .unwrap();
    let blob = dev_a
        .put_blob(&ws.id, "cover.txt".into(), "text/plain".into(), b"hello-neon".to_vec())
        .await
        .unwrap();

    let rep_a = dev_a.sync_now().await.unwrap();
    assert!(rep_a.pushed_ops >= 3);

    // Device B pulls from real Postgres & verifies page, block, AND blob download!
    let rep_b = dev_b.sync_now().await.unwrap();
    assert!(rep_b.applied_ops >= 3);
    assert_eq!(dev_b.get_page(&page.id).await.unwrap().title, "Neon Sync Live Test");
    assert_eq!(dev_b.list_blocks(&page.id).await.unwrap().len(), 1);
    let (_, downloaded) = dev_b.get_blob(&blob.id).await.unwrap();
    assert_eq!(downloaded, b"hello-neon");

    // Offline concurrent disjoint edits -> merge cleanly on real Postgres
    dev_a.set_offline_mode(true);
    dev_b.set_offline_mode(true);

    dev_a
        .update_page(
            &page.id,
            PagePatch {
                title: Some("Updated on Laptop Offline".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    dev_b
        .update_page(
            &page.id,
            PagePatch {
                icon: Some(Some(PageIcon::Emoji { emoji: "🚀".into() })),
                is_favorite: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    dev_a.set_offline_mode(false);
    dev_b.set_offline_mode(false);

    dev_a.sync_now().await.unwrap();
    dev_b.sync_now().await.unwrap();
    dev_a.sync_now().await.unwrap();

    let pa = dev_a.get_page(&page.id).await.unwrap();
    let pb = dev_b.get_page(&page.id).await.unwrap();
    assert_eq!(pa.title, "Updated on Laptop Offline");
    assert_eq!(pb.title, "Updated on Laptop Offline");
    assert_eq!(pa.icon, Some(PageIcon::Emoji { emoji: "🚀".into() }));
    assert_eq!(pb.icon, Some(PageIcon::Emoji { emoji: "🚀".into() }));
    assert!(pa.is_favorite && pb.is_favorite);
}
