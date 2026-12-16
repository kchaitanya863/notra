pub mod automation;
pub mod migrations;
mod recovery;
pub mod store;

pub use recovery::webhook_secret;
pub use store::SqliteStore;

pub fn desktop_db_path() -> notra_core::Result<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| std::path::PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/share"))
        });
    base.map(|path| path.join("Notra").join("notra.db"))
        .ok_or_else(|| {
            notra_core::NotraError::Storage(
                "Cannot find the local application data directory".into(),
            )
        })
}
