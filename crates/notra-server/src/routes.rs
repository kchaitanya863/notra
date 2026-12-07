use crate::state::{AppState, MaskedNeonConfig};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Multipart, Path, State,
    },
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use notra_core::{dispatch_command, NotraCommand, NotraResponse};
use notra_sync_neon::NeonTransportMode;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

#[derive(Deserialize)]
struct ConfigureNeonRequest {
    connection_string: Option<String>,
    #[serde(default)]
    mode: NeonTransportMode,
    #[serde(default)]
    test_connection: bool,
    #[serde(default)]
    sync_immediately: bool,
}

pub fn build_router(state: Arc<AppState>, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/health", get(health_handler))
        .route("/dispatch", post(dispatch_handler))
        .route("/sync/config", get(get_sync_config_handler))
        .route("/sync/configure", post(configure_neon_handler))
        .route("/blobs/{workspace_id}", post(upload_blob_handler))
        .route("/blob/{blob_id}", get(download_blob_handler))
        .route("/export/page/{page_id}/markdown", get(export_md_handler))
        .route("/export/page/{page_id}/html", get(export_html_handler))
        .route("/ws", get(ws_handler))
        .with_state(state);

    let mut router = Router::new()
        .nest("/api/v1", api)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        );

    if let Some(dir) = web_dir {
        let index_path = dir.join("index.html");
        let serve = ServeDir::new(&dir).not_found_service(ServeFile::new(index_path));
        router = router.fallback_service(serve);
    }

    router
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let status = state.engine.sync_status().await.ok();
    Json(serde_json::json!({
        "ok": true,
        "service": "notra-server",
        "version": env!("CARGO_PKG_VERSION"),
        "sync": status,
    }))
}

async fn dispatch_handler(
    State(state): State<Arc<AppState>>,
    Json(cmd): Json<NotraCommand>,
) -> Json<NotraResponse> {
    Json(dispatch_command(&state.engine, cmd).await)
}

async fn get_sync_config_handler(State(state): State<Arc<AppState>>) -> Json<MaskedNeonConfig> {
    let cfg = state.neon_meta.read().unwrap().clone();
    Json(cfg)
}

async fn configure_neon_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ConfigureNeonRequest>,
) -> Json<NotraResponse> {
    let masked = match state
        .configure_neon(req.connection_string, req.mode, true)
        .await
    {
        Ok(m) => m,
        Err(e) => return Json(NotraResponse::err(e.to_string())),
    };

    let mut connection_info: Option<String> = None;
    if req.test_connection && masked.configured {
        match state.engine.test_cloud_connection().await {
            Ok(info) => connection_info = Some(info),
            Err(e) => return Json(NotraResponse::err(format!("Connection test failed: {e}"))),
        }
    }

    let mut sync_report = None;
    if req.sync_immediately && masked.configured && !state.engine.is_offline_mode() {
        match state.engine.sync_now().await {
            Ok(r) => sync_report = Some(r),
            Err(e) => return Json(NotraResponse::err(format!("Initial sync failed: {e}"))),
        }
    }

    let status = state.engine.sync_status().await.ok();
    Json(NotraResponse::success(serde_json::json!({
        "config": masked,
        "connection_info": connection_info,
        "sync_report": sync_report,
        "status": status,
    })))
}

async fn upload_blob_handler(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<String>,
    mut multipart: Multipart,
) -> Json<NotraResponse> {
    if let Ok(Some(field)) = multipart.next_field().await {
        let filename = field
            .file_name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "upload.bin".to_string());
        let mime = field
            .content_type()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "application/octet-stream".to_string());
        match field.bytes().await {
            Ok(bytes) => {
                match state
                    .engine
                    .put_blob(&workspace_id, filename, mime, bytes.to_vec())
                    .await
                {
                    Ok(meta) => {
                        let url = format!("/api/v1/blob/{}", meta.id);
                        return Json(NotraResponse::success(serde_json::json!({
                            "meta": meta,
                            "url": url,
                        })));
                    }
                    Err(e) => return Json(NotraResponse::err(e.to_string())),
                }
            }
            Err(e) => return Json(NotraResponse::err(format!("Multipart read failed: {e}"))),
        }
    }
    Json(NotraResponse::err("No file field in multipart upload"))
}

async fn download_blob_handler(
    State(state): State<Arc<AppState>>,
    Path(blob_id): Path<String>,
) -> impl IntoResponse {
    match state.engine.get_blob(&blob_id).await {
        Ok((meta, bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, meta.mime_type),
                (
                    header::CACHE_CONTROL,
                    "public, max-age=31536000, immutable".to_string(),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "Blob not found").into_response(),
    }
}

async fn export_md_handler(
    State(state): State<Arc<AppState>>,
    Path(page_id): Path<String>,
) -> impl IntoResponse {
    match state.engine.export_page_markdown(&page_id).await {
        Ok(md) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"notra-page.md\"",
                ),
            ],
            md,
        )
            .into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

async fn export_html_handler(
    State(state): State<Arc<AppState>>,
    Path(page_id): Path<String>,
) -> impl IntoResponse {
    match state.engine.export_page_html(&page_id).await {
        Ok(html) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"notra-page.html\"",
                ),
            ],
            html,
        )
            .into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.engine.subscribe();

    let send_task = tokio::spawn(async move {
        while let Ok(evt) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&evt) {
                if sender.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }
    send_task.abort();
}
