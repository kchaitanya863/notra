# Notra Architecture Deep Dive

## 1. Platform-Agnostic Core (`notra-core`)

`notra-core` has zero dependency on SQLite, PostgreSQL, HTTP servers, or OS UI frameworks. All persistence and network I/O are abstracted behind two object-safe async traits in `crates/notra-core/src/traits.rs`:

- `LocalStore`: Local offline state, FTS5 search, backlink index, binary blob cache, sync outbox (`sync_oplog`), watermarks (`sync_meta`), and conflict log (`sync_conflicts`).
- `CloudSyncTransport`: Cloud op-log push/pull, idempotent schema initialization, health checks, and blob replication.

### Unified RPC Command Layer (`notra_core::protocol`)
Every operation on `NotraEngine` maps 1:1 to a tagged JSON `NotraCommand` enum (`dispatch_command(&engine, cmd) -> NotraResponse`). This single serialization boundary powers:
- `notra-server` (`POST /api/v1/dispatch`)
- `notra-ffi` (`notra_dispatch_json`) for Swift, Kotlin, C/C++, Flutter, and Python
- Future Tauri IPC commands (`#[tauri::command]`) or WASM bindings (`wasm-bindgen`)

## 2. Offline-First Sync Algorithm (`sync_engine.rs`)

### Hybrid Logical Clocks (HLC)
Each device persists a stable `device_id` and maintains a monotonic `Hlc { ts_ms, counter, node_id }`. HLCs are serialized as fixed-width lexicographically sortable strings (`<16-hex-ts>-<8-hex-counter>-<node_id>`) so SQLite and PostgreSQL indexes can compare causal ordering directly in SQL.

### Lexicographical Fractional Indexing (`fractional_index.rs`)
Siblings (blocks within a page/parent, pages within a parent, rows within a database) are ordered by base-62 fractional keys (`0-9A-Za-z`). Moving or inserting a block between two siblings computes a midpoint key strictly between `prev` and `next` — avoiding integer renumbering storms and concurrent insertion collisions across offline devices.

### Bidirectional Sync Cycle (`run_sync_cycle`)
1. **Pull Phase 1**: Fetches all remote ops from Neon DB with `server_seq > last_server_seq`.
2. **Field-Level LWW Merge**: Each entity maintains `field_hlcs: BTreeMap<String, Hlc>` (and `prop:<id>` per cell on `DatabaseRow`). Each field is compared independently by HLC. Disjoint edits merge seamlessly with zero conflicts. When both devices modified the exact same field after `last_synced_hlc`, the higher HLC wins deterministically and a `SyncConflict` audit entry is saved.
3. **Push Phase**: Uploads unsynced local ops in batches of 200 to Neon DB (`INSERT INTO notra_ops ... ON CONFLICT (op_id) DO NOTHING RETURNING server_seq`), materializes the latest entity snapshots into SQL-queryable Neon tables (guarded by `WHERE EXCLUDED.updated_hlc >= tbl.updated_hlc`), and fires `pg_notify('notra_sync_events', workspace_id)`.
4. **Pull Phase 2 & Watermark**: Pulls any interleaved ops and persists `last_server_seq`, `last_synced_at`, and `last_synced_hlc`.

## 3. Neon DB Engineering Details (`notra-sync-neon`)

- **Connection String Sanitization**: Automatically strips `channel_binding=require` (which Neon's dashboard includes by default) for `tokio-postgres` wire connections while keeping it in the raw URL for Neon HTTP SQL.
- **Auto-TLS + SNI**: Automatically uses `rustls` + `webpki-roots` for `*.neon.tech` hosts without requiring system OpenSSL libraries.
- **Scale-to-Zero Resilience**: `NeonPostgresTransport` inspects `client.is_closed()` before queries and transparently reconnects when Neon suspends idle compute.
- **Neon Serverless HTTP SQL (`NeonHttpTransport`)**: Sends JSON SQL requests over HTTPS (`POST https://<host>/sql` with `Neon-Connection-String`), ideal for iOS/Android apps and networks blocking TCP port 5432.
