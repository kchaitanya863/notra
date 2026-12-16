# Notra

An offline-first notes and relational workspace for Windows and macOS, built with Rust, SQLite and Tauri. Your local database is authoritative. Editing, search, attachments, history and backups need neither an account nor an internet connection.

Notra does not currently configure analytics or automatic crash/diagnostic uploads. For production release requirements, see the [desktop release gates](docs/RELEASE.md).

Notra includes nested pages, rich-text and code blocks, tables, database views, typed properties, formulas, relations, backlinks, comments, templates, and Markdown/HTML import and export. The CLI, MCP server and native bindings share the Rust engine.

## Run and build

Install stable Rust, Node.js 22 or newer and the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/). Windows builds normally use MSVC and the Windows SDK; macOS builds require Xcode command-line tools.

```text
npm ci
npm run desktop:dev
npm run desktop:build
```

Windows MSI/NSIS installers include the offline WebView2 installer. The Store MSIX uses the installed Evergreen WebView2 runtime and does not bundle that installer. Building/installing prerequisites can require downloads; the installed workspace does not require network access. macOS requires version 13 or newer. Install the application before enabling OS notifications or closed-app reminders.

On Windows, the build produces `target\release\notra-desktop.exe` and installers in `target\release\bundle`. A standalone EXE is for personal testing, not distribution: it needs WebView2 installed, and GNU builds also require `WebView2Loader.dll` beside it. Use the bundled installer for normal installation and missing WebView2 setup. Notes stay in the local application-data directory, not beside the EXE.

To package the Windows build for the Microsoft Store, run `npm run desktop:package-msix` after `npm run desktop:build`. The script requires the Windows SDK's `MakeAppx.exe` and produces an unsigned x64 MSIX in `target\release\bundle\msix`; the Store product identity is reserved for Notra Desktop, and Microsoft signs Store submissions. This package is not a locally signed installer.

The icon master is the fully vector `crates/notra-desktop/icons/icon.svg`. Native multi-resolution ICO, ICNS and PNG assets are generated from it; Windows requires an ICO inside the EXE rather than an SVG.

For browser-based local use:

```text
cargo run -p notra-server
```

Open `http://127.0.0.1:3030`. The server binds only to loopback, rejects cross-origin API requests and embeds the frontend. Its default database is `data/notra.db`; use `--db-path` to select another local file. This is a local application, not a public multi-user web service. Other processes running as your login user are trusted.

## Your files and recovery

Desktop database locations:

| Platform | Live database |
|---|---|
| Windows | `%LOCALAPPDATA%\Notra\notra.db` |
| macOS | `~/Library/Application Support/Notra/notra.db` |

Keep the **live database on local disk**, not in a OneDrive/iCloud synced folder. SQLite's WAL and shared-memory files are part of the live workspace; copying only `notra.db` while running is not a consistent backup.

Use **Storage & Backups > Save backup** to choose a complete `.notra` file anywhere on disk, including a OneDrive or iCloud folder. Notra takes a SQLite-consistent snapshot including every workspace, attachment and retained version. Your provider handles uploads and file conflicts; there is no live cross-device merging. Backups are manual.

The desktop app defaults to **Encrypt saved backups**. Choose a strong passphrase and keep it safe: losing it makes the backup unrecoverable. Encrypted backups use the age passphrase format (scrypt work factor 18) and can be restored in the desktop app. Turning off the checkbox saves an unencrypted SQLite backup after confirmation. The option applies to desktop backups only; CLI and browser/server backup exports remain unencrypted. Existing backups are not changed. The desktop app blocks remote images so opening a page cannot silently contact an image host.

**Device encryption is required for private workspaces.** Notra does not encrypt the live database, webview recovery drafts, temporary backup/restore files, exported drafts, pre-migration copies or pre-restore safety copies. Before storing private information, enable BitLocker or Windows Device Encryption and use a protected Windows account; on macOS, enable FileVault and use a protected macOS account. Notra does not currently detect or enforce these operating-system settings. Do not treat backup encryption as whole-workspace or at-rest encryption.

**Restore backup** replaces all workspaces, not just the selected one. Notra checks format, schema and integrity first and preserves an **unencrypted** `notra-before-restore-*.notra` recovery file beside the live database, even when restoring an encrypted backup. Invalid input or an incorrect passphrase leaves the live data unchanged. The desktop and HTTP restore paths currently accept up to **512 MiB** of workspace data; the local CLI supports larger unencrypted files subject to available memory. Webhooks are disabled and their delivery queues cleared in exported/restored files. Signing keys remain in the OS credential store.

Text autosaves are serialized and coalesced. Failed saves remain pending for retry; navigation and orderly desktop close flush outstanding edits. Pending text is also journaled locally for explicit recovery after restart. **Storage & Backups** lets you review, recover, export or discard drafts. Journaling can fail if webview storage is unavailable or full; Notra reports that error. A forced kill, disk failure or power loss before a draft/write reaches durable storage can still lose the newest keystrokes.

**History** retains entity versions indefinitely: pages, blocks, database schemas and rows, comments, manual snapshots, attachments and deletions. Restore a missing parent before a child. Restoring preserves the current entity as another revision. History is paginated, never automatically expired, and can grow substantially, especially with binary attachments. Deleting a version is explicit and permanent unless another backup contains it; it does not shrink the database file immediately.

Existing local databases migrate in place with a `.pre-offline-*.db` safety copy first. The legacy macOS shell's database location is unchanged. **Neon sync has been removed. Remote-only Neon changes are not imported.** Old sync metadata is retained only where needed for compatibility; stored connection settings are removed and unused sync operations no longer accumulate. Pre-migration copies preserve the old database, including any old settings; keep them private.

## Local reminders and optional webhooks

In **Storage & Backups > Reminders**, create one-time or repeating reminders. Times are entered in local time and stored as absolute UTC instants; recurrence is a fixed interval, not a calendar/time-zone recurrence. The open app checks periodically. **Enable closed-app reminders** explicitly installs a per-user Windows scheduled task or macOS LaunchAgent, checking once a minute while logged in. Use **Disable closed-app reminders** to remove it. Moving/uninstalling the app requires disabling the helper or enabling it again at its new installed location.

Use **Test notification** to check OS integration. On Windows, install the packaged desktop app first, then allow Notra in Windows notification settings. Sleep, shutdown, logout, disabled OS notifications and background restrictions can delay delivery. Missed reminders are reconciled on the next run; repeating reminders advance to the next future occurrence rather than flooding notifications. Errors and missed-delivery state are shown in settings. Delivery means the notification was submitted to the OS, not necessarily seen. A process crash between submission and acknowledgment can cause a duplicate. macOS script notifications may require permission for the system script notification sender.

**Webhooks** are off until explicitly configured. HTTPS-only outgoing metadata events are durably queued in the same transaction as content, signed with an OS-keyring secret and retried with exponential backoff up to one hour. No redirect is followed. Delivery is at least once; receivers must deduplicate stable event IDs. Disabling a subscription pauses delivery; re-enabling resumes its queue. Restored backups never silently re-enable delivery. There is no inbound/public webhook server. See [architecture](docs/ARCHITECTURE.md) for the payload and signing contract.

Plugins are **design only**, with no third-party execution or marketplace. See the [versioned capability proposal](docs/PLUGINS.md).

## CLI, MCP and native bindings

```text
cargo build -p notra-cli
notra --json workspace ls
notra --json page ls --tree
notra --json search "Roadmap"
notra api ls
notra --json api call local --args "{\"operation\":{\"action\":\"status\"}}"
notra backup save workspace.notra
notra backup restore workspace.notra --yes
notra mcp
```

Use `--db` for an explicit local database. Use `--live` or `--server http://127.0.0.1:47291` to operate through the running desktop so UI subscribers see changes. Backup save refuses to overwrite an existing destination. Restore requires `--yes`. Shell quoting for JSON varies; `api call --args-file` avoids quoting differences.

The [CLI skill](skills/notra-cli/SKILL.md) documents agent workflows. `notra-ffi` still provides Swift/Kotlin/C bindings; the old cloud-configuration ABI returns an explicit removal error. The legacy `macos/build_macos.sh` shell remains available, but Tauri is the cross-platform desktop.

## Development checks

```text
cargo test --workspace --locked
npm run test:frontend
npm run desktop:build -- --no-bundle
```

The native CI matrix covers Windows and macOS builds. Native notification permission, installed-app behavior and closed-app delivery still need an interactive smoke check on each platform; compilation alone does not establish those OS behaviors.
