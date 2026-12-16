use chrono::Utc;
use hmac::{Hmac, Mac};
use notra_core::NotraEngine;
use notra_storage_sqlite::{webhook_secret, SqliteStore};
use sha2::Sha256;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

fn system_command(executable: &str) -> Command {
    let mut command = Command::new(executable);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

pub fn test_notification() -> Result<(), String> {
    notify("Notra notification test")
}

pub fn sign_webhook(secret: &str, timestamp: i64, payload: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(format!("{timestamp}.{payload}").as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

pub async fn deliver_webhooks(
    store: &SqliteStore,
    client: &reqwest::Client,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for _ in 0..20 {
        let Some(delivery) = store.claim_webhook(Utc::now().timestamp())? else {
            break;
        };
        let timestamp = Utc::now().timestamp();
        let result = async {
            let secret = webhook_secret(&delivery.webhook_id).map_err(|e| e.to_string())?;
            let response = client
                .post(&delivery.url)
                .header("Content-Type", "application/json")
                .header("X-Notra-Event-Id", &delivery.event_id)
                .header("X-Notra-Timestamp", timestamp.to_string())
                .header(
                    "X-Notra-Signature",
                    sign_webhook(&secret, timestamp, &delivery.payload),
                )
                .body(delivery.payload.clone())
                .send()
                .await
                .map_err(|_| "Webhook request failed or timed out".to_string())?;
            if !response.status().is_success() {
                return Err(format!(
                    "Endpoint returned HTTP {}",
                    response.status().as_u16()
                ));
            }
            Ok(())
        }
        .await;
        store.finish_webhook(
            &delivery,
            Utc::now().timestamp(),
            result.as_ref().err().map(String::as_str),
        )?;
    }
    Ok(())
}

pub fn deliver_reminders(
    store: &SqliteStore,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for _ in 0..20 {
        let now = Utc::now().timestamp();
        let Some(reminder) = store.claim_reminder(now)? else {
            break;
        };
        let message = if now - reminder.due_at > 60 {
            format!("Missed reminder: {}", reminder.title)
        } else {
            reminder.title.clone()
        };
        let result = notify(&message);
        store.finish_reminder(
            &reminder,
            Utc::now().timestamp(),
            result.as_ref().err().map(String::as_str),
        )?;
    }
    Ok(())
}

pub fn start_background(
    store: Arc<SqliteStore>,
    engine: Arc<NotraEngine>,
) -> Result<tokio::task::JoinHandle<()>, reqwest::Error> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()?;
    Ok(tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            if let Err(error) = deliver_reminders(&store) {
                tracing::error!("Reminder delivery failed: {error}");
            }
            if !engine.is_offline_mode() {
                if let Err(error) = deliver_webhooks(&store, &client).await {
                    tracing::error!("Webhook worker failed: {error}");
                }
            }
        }
    }))
}

#[cfg(target_os = "windows")]
fn notify(message: &str) -> Result<(), String> {
    let script = r#"
        $ErrorActionPreference='Stop'
        try {
        [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] | Out-Null
        [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType=WindowsRuntime] | Out-Null
        $xml=New-Object Windows.Data.Xml.Dom.XmlDocument
        $text=[System.Security.SecurityElement]::Escape($env:NOTRA_REMINDER_TEXT)
        $xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text>Notra</text><text>'+$text+'</text></binding></visual></toast>')
        $notifier=[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('com.notra.desktop')
        if ($null -eq $notifier.Setting) { throw 'Install Notra before enabling Windows notifications, then allow it in Windows notification settings.' }
        if ($notifier.Setting.ToString() -ne 'Enabled') { throw 'Windows notifications are disabled for Notra. Enable notifications for the installed desktop app.' }
        $toast=[Windows.UI.Notifications.ToastNotification]::new($xml)
        $notifier.Show($toast)
        } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }
    "#;
    let output = system_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("NOTRA_REMINDER_TEXT", message)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(target_os = "macos")]
fn notify(message: &str) -> Result<(), String> {
    let output = system_command("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv\n display notification (item 1 of argv) with title \"Notra\"\nend run",
            "--",
            message,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn notify(_message: &str) -> Result<(), String> {
    Err("Native reminders are currently supported on Windows and macOS".into())
}

pub fn install_reminder_worker(executable: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let task = format!("\"{}\" --reminder-worker", executable.display());
        let output = system_command("schtasks.exe")
            .args([
                "/Create",
                "/F",
                "/SC",
                "MINUTE",
                "/MO",
                "1",
                "/IT",
                "/TN",
                "Notra Local Reminders",
                "/TR",
                &task,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or("HOME is unavailable")?;
        let directory = std::path::PathBuf::from(home).join("Library/LaunchAgents");
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let file = directory.join("com.notra.reminders.plist");
        let path = executable
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
            <plist version="1.0"><dict><key>Label</key><string>com.notra.reminders</string>
            <key>ProgramArguments</key><array><string>{path}</string><string>--reminder-worker</string></array>
            <key>StartInterval</key><integer>60</integer><key>RunAtLoad</key><true/></dict></plist>"#
        );
        std::fs::write(&file, xml).map_err(|e| e.to_string())?;
        let uid = system_command("/usr/bin/id")
            .arg("-u")
            .output()
            .map_err(|e| e.to_string())?;
        if !uid.status.success() {
            return Err("Cannot determine login user".into());
        }
        let domain = format!("gui/{}", String::from_utf8_lossy(&uid.stdout).trim());
        // bootout may report that a previous job does not exist; bootstrap below is authoritative.
        let _previous = system_command("/bin/launchctl")
            .args(["bootout", &format!("{domain}/com.notra.reminders")])
            .output()
            .map_err(|e| e.to_string())?;
        let output = system_command("/bin/launchctl")
            .arg("bootstrap")
            .arg(domain)
            .arg(file)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = executable;
        Err("Background reminders are currently supported on Windows and macOS".into())
    }
}

pub fn uninstall_reminder_worker() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let output = system_command("schtasks.exe")
            .args(["/Delete", "/F", "/TN", "Notra Local Reminders"])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or("HOME is unavailable")?;
        let file =
            std::path::PathBuf::from(home).join("Library/LaunchAgents/com.notra.reminders.plist");
        if !file.exists() {
            return Ok(());
        }
        let uid = system_command("/usr/bin/id")
            .arg("-u")
            .output()
            .map_err(|e| e.to_string())?;
        if !uid.status.success() {
            return Err("Cannot determine login user".into());
        }
        let job = format!(
            "gui/{}/com.notra.reminders",
            String::from_utf8_lossy(&uid.stdout).trim()
        );
        let output = system_command("/bin/launchctl")
            .args(["bootout", &job])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() && !matches!(output.status.code(), Some(3) | Some(113)) {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        std::fs::remove_file(file).map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Err("Background reminders are currently supported on Windows and macOS".into())
    }
}
