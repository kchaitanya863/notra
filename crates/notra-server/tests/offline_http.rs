use notra_core::{NotraCommand, NotraEngine};
use notra_server::{build_router, AppState};
use notra_storage_sqlite::SqliteStore;
use serde_json::json;
use std::sync::Arc;

struct Server(tokio::task::JoinHandle<()>);
impl Drop for Server {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[tokio::test]
async fn local_api_rejects_foreign_origins_and_round_trips_complete_backups() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(directory.path().join("workspace.db")).unwrap());
    let engine = Arc::new(NotraEngine::new(store, None, None).await.unwrap());
    assert!(
        notra_core::dispatch_command(&engine, NotraCommand::EnsureSeeded)
            .await
            .ok
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = build_router(Arc::new(AppState::new(engine.clone())), None);
    let _server = Server(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap()
    }));
    let client = reqwest::Client::new();
    let base = format!("http://{address}");
    for (header, value) in [
        ("Host", "attacker.invalid"),
        ("Origin", "https://attacker.invalid"),
        ("Sec-Fetch-Site", "cross-site"),
    ] {
        let response = client
            .get(format!("{base}/api/v1/backup"))
            .header(header, value)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403);
    }
    assert_eq!(
        client
            .get(format!("{base}/api/v1/health"))
            .header("Origin", &base)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let module = client
        .get(format!("{base}/js/save-queue.mjs"))
        .send()
        .await
        .unwrap();
    assert_eq!(module.status(), 200);
    assert!(module.headers()[reqwest::header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .contains("javascript"));
    let backup = client
        .get(format!("{base}/api/v1/backup"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let create = json!({"cmd":"create_workspace","args":{"name":"After backup","icon":null,"description":null}});
    let response: serde_json::Value = client
        .post(format!("{base}/api/v1/dispatch"))
        .json(&create)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["ok"], true);
    assert_eq!(engine.list_workspaces().await.unwrap().len(), 2);
    let invalid: serde_json::Value = client
        .post(format!("{base}/api/v1/backup"))
        .body("bad backup")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(invalid["ok"], false);
    assert_eq!(engine.list_workspaces().await.unwrap().len(), 2);
    let restored: serde_json::Value = client
        .post(format!("{base}/api/v1/backup"))
        .body(backup)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restored["ok"], true);
    assert!(std::path::Path::new(restored["data"]["recovery_file"].as_str().unwrap()).exists());
    assert_eq!(engine.list_workspaces().await.unwrap().len(), 1);
}
