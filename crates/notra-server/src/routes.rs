use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Multipart, Path, Request, State,
    },
    http::{header, StatusCode},
    middleware::{self, Next},
    response::IntoResponse,
    response::Response,
    routing::{get, post},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use notra_core::{dispatch_command, NotraCommand, NotraResponse};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

pub fn build_router(state: Arc<AppState>, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/health", get(health_handler))
        .route("/dispatch", post(dispatch_handler))
        .route(
            "/backup",
            get(export_backup_handler).post(restore_backup_handler),
        )
        .route("/blobs/{workspace_id}", post(upload_blob_handler))
        .route("/blob/{blob_id}", get(download_blob_handler))
        .route("/export/page/{page_id}/markdown", get(export_md_handler))
        .route("/export/page/{page_id}/html", get(export_html_handler))
        .route("/ws", get(ws_handler))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024))
        .with_state(state);

    let mut router = Router::new()
        .nest("/api/v1", api)
        .layer(middleware::from_fn(local_requests_only));

    if let Some(dir) = web_dir {
        let index_path = dir.join("index.html");
        let serve = ServeDir::new(&dir).not_found_service(ServeFile::new(index_path));
        router = router.fallback_service(serve);
    } else {
        router = router.fallback(embedded_frontend);
    }

    static WEB: include_dir::Dir<'_> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../web");

    async fn embedded_frontend(uri: axum::http::Uri) -> Response {
        let path = uri.path().trim_start_matches('/');
        let path = if path.is_empty() { "index.html" } else { path };
        if path != "index.html" && !path.starts_with("js/") && !path.starts_with("styles/") {
            return StatusCode::NOT_FOUND.into_response();
        }
        match WEB.get_file(path) {
            Some(file) => (
                [(
                    header::CONTENT_TYPE,
                    mime_guess::from_path(path)
                        .first_or_octet_stream()
                        .to_string(),
                )],
                file.contents(),
            )
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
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

async fn local_requests_only(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok());
    let fetch_site = request
        .headers()
        .get("sec-fetch-site")
        .and_then(|h| h.to_str().ok());
    if !local_request_is_allowed(host, origin, fetch_site) {
        return (
            StatusCode::FORBIDDEN,
            "Only local, same-origin requests are allowed",
        )
            .into_response();
    }
    next.run(request).await
}

fn local_request_is_allowed(host: &str, origin: Option<&str>, fetch_site: Option<&str>) -> bool {
    let valid_host = host
        .parse::<axum::http::uri::Authority>()
        .ok()
        .map(|authority| matches!(authority.host(), "127.0.0.1" | "localhost" | "[::1]"))
        .unwrap_or(false);
    let valid_origin = origin
        .map(|value| {
            url::Url::parse(value)
                .map(|origin| {
                    origin.scheme() == "http"
                        && origin[url::Position::BeforeHost..url::Position::AfterPort] == *host
                })
                .unwrap_or(false)
        })
        .unwrap_or(true);
    valid_host && valid_origin && fetch_site != Some("cross-site")
}

async fn export_backup_handler(State(state): State<Arc<AppState>>) -> Response {
    match state.engine.export_backup().await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "application/vnd.notra.backup"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"workspace.notra\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

async fn restore_backup_handler(
    State(state): State<Arc<AppState>>,
    bytes: Bytes,
) -> Json<NotraResponse> {
    match state.engine.restore_backup(&bytes).await {
        Ok(path) => Json(NotraResponse::success(
            serde_json::json!({"restored":true,"recovery_file":path}),
        )),
        Err(error) => Json(NotraResponse::err(error.to_string())),
    }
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
                    "private, max-age=31536000, immutable".to_string(),
                ),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "sandbox; default-src 'none'".to_string(),
                ),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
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

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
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

#[cfg(test)]
mod tests {
    use super::local_request_is_allowed;

    #[test]
    fn loopback_api_requires_local_host_and_same_origin() {
        assert!(local_request_is_allowed(
            "127.0.0.1:47291",
            Some("http://127.0.0.1:47291"),
            Some("same-origin")
        ));
        assert!(local_request_is_allowed(
            "localhost:3030",
            Some("http://localhost:3030"),
            Some("same-site")
        ));
        assert!(local_request_is_allowed("127.0.0.1:3030", None, None));
        assert!(!local_request_is_allowed(
            "attacker.example",
            Some("http://attacker.example"),
            None
        ));
        assert!(!local_request_is_allowed(
            "127.0.0.1:47291",
            Some("https://127.0.0.1:47291"),
            None
        ));
        assert!(!local_request_is_allowed(
            "127.0.0.1:47291",
            Some("http://attacker.example"),
            None
        ));
        assert!(!local_request_is_allowed(
            "127.0.0.1:47291",
            None,
            Some("cross-site")
        ));
    }
}
