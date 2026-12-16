# Offline workspace architecture

## Boundaries

The Tauri Windows/macOS shell opens an embedded frontend served by an Axum loopback listener at `127.0.0.1:47291`. It owns native file dialogs and desktop lifecycle. A second app launch focuses the first; a port collision is an explicit startup error, never permission to reuse an unknown server. The standalone server uses port 3030 by default.

`notra-core` contains content operations, models, formulas, fractional ordering and tagged `NotraCommand` RPC. `LocalStore` abstracts persistence and command transactions. `notra-storage-sqlite` implements it with bundled SQLite WAL, FTS5, backlinks and full binary attachment storage. CLI/MCP, HTTP and FFI share the command dispatcher. Direct engine calls are lower-level APIs: callers needing multi-entity atomicity must use the dispatcher.

Neon transports and configuration are removed. Legacy HLC fields, sync structs and status RPC remain for serialized/FFI compatibility, not active cloud replication. No application constructs a cloud transport or reads a Neon connection environment variable.

## Writes and editor drafts

The dispatcher serializes commands, starts a savepoint, performs all dependent content/index/history changes and commits before returning success. Broadcast events are staged until commit and discarded on error/cancellation. Each multi-statement store upsert also has a nested savepoint. SQLite uses `synchronous=FULL`; actual power-loss safety still depends on the filesystem/hardware honoring flushes.

The frontend queues title, rich-text, code and simple-table edits with one in-flight write per target, retaining the newest pending edit on failure. Other dispatches and navigation flush those queues. A local webview-storage journal records pending text immediately; acknowledgment removes a draft only if it still matches the completed write. Session-specific keys prevent windows from deleting each other's drafts. A database instance ID isolates drafts from a restored database. Recovery is explicit, never a silent overwrite.

## Indefinite content history

Schema v2 installs transactional triggers on `workspaces`, `pages`, `blocks`, `databases_tbl`, `database_rows`, `comments`, `snapshots` and `blobs`. Existing rows receive baseline revisions during migration. Rows include all persisted columns; binary bytes are hex encoded. Update triggers ignore unchanged rows.

`LocalCommand` exposes status, paginated history, revision preview, restore and explicit deletion. Restoring captures the current row as a `before_restore` revision, validates required parent references, inserts the selected version and rebuilds FTS/backlinks in one transaction. Restoration is entity-level, not a full-workspace time machine; restore purged parents before children. Manual page snapshots remain available and survive page purge.

History never expires automatically. Large attachments or repeated revisions can require substantial disk space. Explicitly deleting revisions frees SQLite pages for reuse but does not automatically compact the file.

## Consistent backup and migration

Export uses SQLite's backup API against the live WAL database, not filesystem copying. A `.notra` file is a complete, unencrypted SQLite database with application ID `0x4E545241` and schema version 2. All workspaces, history, blobs and reminder settings are included. Exported webhooks are disabled and deliveries removed; secrets are never exported.

Restore stages the file separately, checks application/version/integrity, compares schema (including triggers) against a newly created canonical database, validates serialized models and rebuilds derived indexes. Before replacement, it persists and flushes a uniquely named recovery file beside the live database. The backup API performs replacement. Restore assigns a new instance ID, resets reminder leases/generations, disables webhooks and clears deliveries. Native and HTTP restore currently cap input at 512 MiB.

Opening a pre-v2 local workspace first writes a consistent pre-migration safety copy. Migration baselines all content, preserves legacy fields and removes persisted Neon connection settings without contacting a remote service. The macOS database path matches the old shell.

## Local API and desktop surface

The server refuses non-loopback bind addresses. API middleware checks the Host authority, requires matching HTTP Origin when supplied, and rejects cross-site fetches, including WebSocket upgrades. There is no permissive CORS. This is not authentication against other local processes or applications running as the same user.

Frontend assets are embedded. Tauri navigation is restricted to its own loopback origin and native capability is granted only to the main local window. Native file operations use explicit dialogs. The desktop close handler asks the frontend to flush and exits only after acknowledgment; a failed save leaves the window open.

## Outgoing webhook contract

Subscriptions are opt-in per workspace and cover committed content inserts, updates and deletes from the eight versioned tables. Each matching trigger inserts a queue record in the same transaction as the change. The queue is independent of saving and does not require connectivity. The worker uses its own SQLite connection and short leases, with HTTPS only, no redirects and a 15-second request timeout.

Example payload:

```json
{
  "version": 1,
  "event_id": "database-instance-uuid:123",
  "workspace_id": "workspace-uuid",
  "entity_type": "pages",
  "entity_id": "page-uuid",
  "operation": "update"
}
```

Payloads contain metadata, not note bodies or credentials. `X-Notra-Event-Id` repeats the stable event ID. `X-Notra-Timestamp` is Unix seconds at this attempt. `X-Notra-Signature` is `sha256=<hex HMAC-SHA256(secret, timestamp + "." + exact UTF-8 request body)>`. Verify the signature and timestamp at the receiver and deduplicate event IDs. Retries reuse event IDs but have fresh timestamps/signatures.

Signing keys are generated locally and stored in Windows Credential Manager or macOS Keychain. Creation returns a new secret once. Keyring/network failures stay visible in subscription status. Failed attempts back off from five seconds to at most one hour, without dropping queued events. Delivery is at least once; acknowledgment after restore cannot match an event from a different database instance. Disabling pauses the subscription; retry resets pending attempts' next due time. Restores cannot silently replay exported queues.

## Scheduled local reminders

Reminders persist absolute UTC due times, optional positive minute intervals, generation tokens, leases, last errors and delivery logs. Independent connections take short transactional leases so the app and closed-app helper do not normally duplicate work. Completion checks generation/due time so an old worker cannot complete an edited or restored reminder.

The open app checks every five seconds. The explicitly enabled helper invokes `--reminder-worker` once per minute: a current-user interactive Windows scheduled task, or a macOS per-user LaunchAgent. Native script arguments/environment variables carry reminder text without interpolating it into executable source. The helper is installed/uninstalled from desktop settings, not automatically.

Past-due reminders are delivered as missed. Repeating reminders advance directly to the next future interval. Failures are retained and retried; delivery records mean OS submission rather than proof of display. OS sleep, shutdown, login state and permissions can delay/prevent display. A crash between OS submission and database acknowledgment can duplicate a notification. Intervals do not promise calendar-based recurrence or automatic local-time shifting after a time-zone change.

## Future extensions

The [plugin contract proposal](PLUGINS.md) and [manifest schema](plugin-manifest.schema.json) define versioned capabilities and permission boundaries only. No plugin loader, execution, installation, compatibility layer or marketplace exists.
