fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "save_backup",
            "choose_restore_backup",
            "restore_backup",
            "install_reminder_worker",
            "uninstall_reminder_worker",
            "test_notification",
            "finish_close",
        ]),
    ))
    .expect("Cannot generate desktop command permissions")
}
