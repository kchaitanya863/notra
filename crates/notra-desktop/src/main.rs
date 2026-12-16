#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod encrypted_backup;

use notra_core::{dispatch_command, NotraCommand, NotraEngine};
use notra_server::{build_router, AppState};
use notra_storage_sqlite::{desktop_db_path, SqliteStore};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;

struct DesktopState {
    engine: Arc<NotraEngine>,
    database: PathBuf,
}

fn check_backup_path(path: &std::path::Path, database: &std::path::Path) -> Result<(), String> {
    let active = database.canonicalize().map_err(|e| e.to_string())?;
    let destination = if path.exists() {
        path.canonicalize().map_err(|e| e.to_string())?
    } else {
        path.parent()
            .ok_or("Choose a backup directory")?
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(path.file_name().ok_or("Choose a backup file")?)
    };
    for suffix in ["", "-wal", "-shm"] {
        let mut protected = active.as_os_str().to_os_string();
        protected.push(suffix);
        let protected = PathBuf::from(protected);
        let same = if cfg!(target_os = "windows") {
            destination
                .to_string_lossy()
                .eq_ignore_ascii_case(&protected.to_string_lossy())
        } else {
            destination == protected
        };
        if same {
            return Err(
                "Choose a separate backup file, not the live database or its WAL files".into(),
            );
        }
    }
    Ok(())
}

#[tauri::command]
async fn save_backup(
    app: tauri::AppHandle,
    state: State<'_, DesktopState>,
    password: Option<String>,
) -> Result<Option<String>, String> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Notra backup", &["notra"])
        .set_file_name("workspace.notra")
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    check_backup_path(&path, &state.database)?;
    let bytes = state
        .engine
        .export_backup()
        .await
        .map_err(|e| e.to_string())?;
    let bytes = match password {
        Some(password) => encrypted_backup::encrypt(&bytes, password)?,
        None => bytes,
    };
    let parent = path.parent().ok_or("Choose a directory for the backup")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temporary.write_all(&bytes).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary.persist(&path).map_err(|e| e.to_string())?;
    Ok(Some(path.to_string_lossy().to_string()))
}

#[derive(serde::Serialize)]
struct SelectedBackup {
    path: String,
    encrypted: bool,
}

#[tauri::command]
fn choose_restore_backup(app: tauri::AppHandle) -> Result<Option<SelectedBackup>, String> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Notra backup", &["notra"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    let mut prefix = Vec::new();
    std::fs::File::open(&path)
        .map_err(|e| e.to_string())?
        .take(32)
        .read_to_end(&mut prefix)
        .map_err(|e| e.to_string())?;
    Ok(Some(SelectedBackup {
        path: path.to_string_lossy().to_string(),
        encrypted: encrypted_backup::is_encrypted(&prefix)?,
    }))
}

#[tauri::command]
async fn restore_backup(
    state: State<'_, DesktopState>,
    path: String,
    password: Option<String>,
) -> Result<String, String> {
    let path = PathBuf::from(path);
    check_backup_path(&path, &state.database)?;
    if std::fs::metadata(&path).map_err(|e| e.to_string())?.len()
        > encrypted_backup::MAX_BACKUP_SIZE as u64 + 1024 * 1024
    {
        return Err("This backup exceeds the current 512 MiB restore limit".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(encrypted_backup::MAX_BACKUP_SIZE as u64 + 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let bytes = decode_backup(bytes, password)?;
    state
        .engine
        .restore_backup(&bytes)
        .await
        .map_err(|e| e.to_string())
}

fn decode_backup(bytes: Vec<u8>, password: Option<String>) -> Result<Vec<u8>, String> {
    if encrypted_backup::is_encrypted(&bytes)? {
        encrypted_backup::decrypt(&bytes, password.ok_or("Enter the backup passphrase")?)
    } else {
        if password.is_some() {
            return Err("The selected backup changed. Choose it again before restoring.".into());
        }
        if bytes.len() > encrypted_backup::MAX_BACKUP_SIZE {
            return Err("This backup exceeds the current 512 MiB restore limit".into());
        }
        Ok(bytes)
    }
}

#[tauri::command]
fn install_reminder_worker() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    notra_server::automation::install_reminder_worker(&executable)
}

#[tauri::command]
fn uninstall_reminder_worker() -> Result<(), String> {
    notra_server::automation::uninstall_reminder_worker()
}

#[tauri::command]
fn test_notification() -> Result<(), String> {
    notra_server::automation::test_notification()
}

#[tauri::command]
fn finish_close(app: tauri::AppHandle) {
    app.exit(0);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .try_init()
        .map_err(|e| e.to_string())?;
    if std::env::args().any(|arg| arg == "--reminder-worker") {
        let store = SqliteStore::open(desktop_db_path()?)?;
        notra_server::automation::deliver_reminders(&store).map_err(|e| e.to_string())?;
        return Ok(());
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app,_,_| {
            if let Some(window)=app.get_webview_window("main") {
                if let Err(error)=window.set_focus(){tracing::error!("Cannot focus Notra: {error}");}
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![save_backup,choose_restore_backup,restore_backup,install_reminder_worker,uninstall_reminder_worker,test_notification,finish_close])
        .setup(|app| {
            let result:Result<(),Box<dyn std::error::Error>>=tauri::async_runtime::block_on(async {
                let listener=tokio::net::TcpListener::bind("127.0.0.1:47291").await?;
                let database=desktop_db_path()?;
                let store=Arc::new(SqliteStore::open(&database)?);
                let engine=Arc::new(NotraEngine::new(store,None,None).await?);
                let seeded=dispatch_command(&engine,NotraCommand::EnsureSeeded).await;
                if !seeded.ok {return Err(seeded.error.unwrap_or_else(||"Workspace initialization failed".into()).into());}
                let router=build_router(Arc::new(AppState::new(engine.clone())),None);
                let worker_store=Arc::new(SqliteStore::open(&database)?);
                notra_server::automation::start_background(worker_store,engine.clone())?;
                app.manage(DesktopState{engine,database});
                tauri::async_runtime::spawn(async move {
                    if let Err(error)=axum::serve(listener,router).await {tracing::error!("Local Notra server stopped: {error}");}
                });
                let url="http://127.0.0.1:47291".parse()?;
                tauri::WebviewWindowBuilder::new(app,"main",tauri::WebviewUrl::External(url))
                    .title("Notra").inner_size(1360.0,860.0).min_inner_size(900.0,600.0)
                    .on_navigation(|url|url.scheme()=="http" && url.host_str()==Some("127.0.0.1") && url.port_or_known_default()==Some(47291))
                    .build()?;
                Ok(())
            });
            if let Err(error)=result {
                app.dialog().message(format!("Notra could not start: {error}\nClose any older Notra app using port 47291, then try again. Your local data has not been discarded."))
                    .title("Notra").blocking_show();
                return Err(error);
            }
            Ok(())
        })
        .on_window_event(|window,event| {
            if let tauri::WindowEvent::CloseRequested{api,..}=event {
                api.prevent_close();
                if let Some(webview)=window.app_handle().get_webview_window("main") {
                    if let Err(error)=webview.eval("if(window.__notraFlushAndClose){window.__notraFlushAndClose()}else{window.__TAURI__.core.invoke('finish_close')}") {
                        tracing::error!("Cannot flush pending edits before closing: {error}");
                        window.app_handle().dialog().message(format!("Cannot close safely because pending edits could not be flushed: {error}"))
                            .title("Notra").show(|_|{});
                    }
                }
            }
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_paths_cannot_replace_the_live_database_or_its_wal_files() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("live.db");
        std::fs::write(&database, b"test").unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let path = directory.path().join(format!("live.db{suffix}"));
            if !path.exists() {
                std::fs::write(&path, b"sidecar").unwrap();
            }
            assert!(check_backup_path(&path, &database).is_err());
        }
        assert!(check_backup_path(&directory.path().join("separate.notra"), &database).is_ok());
    }

    #[tokio::test]
    async fn encrypted_backup_restores_workspace_and_wrong_password_keeps_current_data() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteStore::open(directory.path().join("workspace.db")).unwrap());
        let engine = NotraEngine::new(store, None, None).await.unwrap();
        let workspace = engine
            .create_workspace("Original".into(), None, None)
            .await
            .unwrap();
        let plaintext = engine.export_backup().await.unwrap();
        let encrypted = encrypted_backup::encrypt(&plaintext, "backup passphrase".into()).unwrap();
        assert!(!encrypted.windows(8).any(|window| window == b"Original"));
        engine
            .create_workspace("Current".into(), None, None)
            .await
            .unwrap();
        assert!(decode_backup(encrypted.clone(), Some("incorrect".into())).is_err());
        assert_eq!(engine.list_workspaces().await.unwrap().len(), 2);
        let decoded = decode_backup(encrypted, Some("backup passphrase".into())).unwrap();
        let recovery = engine.restore_backup(&decoded).await.unwrap();
        assert!(std::path::Path::new(&recovery).exists());
        let restored = engine.list_workspaces().await.unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id, workspace.id);
        assert_eq!(decode_backup(plaintext.clone(), None).unwrap(), plaintext);
        assert!(decode_backup(plaintext, Some("unexpected".into())).is_err());
    }
}
