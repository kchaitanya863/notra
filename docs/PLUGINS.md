# Plugin API v1 proposal: design only

Notra does not load or execute third-party plugins. This document and the adjacent JSON schema describe a future platform-neutral contract, not an installation format or a security implementation. Obsidian plugins cannot run unchanged.

## Descriptor and grants

```json
{
  "api_version": 1,
  "id": "example.word-count",
  "name": "Word count",
  "version": "1.0.0",
  "permissions": {
    "commands": ["pages.read"],
    "events": ["workspace.content.changed"],
    "network_origins": [],
    "filesystem": "none"
  }
}
```

The host must validate the descriptor against `plugin-manifest.schema.json`, show requested capabilities to the user and obtain explicit per-workspace grants before execution. No access is implied by installing a descriptor. Denial/revocation is immediate. Upgrades requesting new permissions require fresh approval. Plugin identifiers do not establish trust or a publisher's identity.

## Commands

Future calls use `{ "api_version": 1, "request_id": "...", "command": "...", "workspace_id": "...", "args": {} }`. Responses echo `request_id` and have either `{ "ok": true, "data": ... }` or `{ "ok": false, "error": { "code": "...", "message": "..." } }`.

Capabilities group an explicit command allowlist: `pages.read`, `pages.write`, `databases.read`, `databases.write`, `attachments.read`, `attachments.write`, `reminders.read`, `reminders.write`. A workspace grant applies only to its ID and resources. Host-provided typed commands must enforce validation, limits, page locks and transactional history through the normal dispatcher. Reads are paginated; writes cannot bypass autosave barriers.

Raw SQL, arbitrary core RPC, native IPC, shell execution, OS credential access, history deletion, whole-database restore and webhook administration are not plugin commands. Errors include unsupported version, permission denied, invalid input, not found, conflict, unavailable and resource limit. No success-shaped fallbacks.

## Events

`workspace.content.changed` is a post-commit metadata event with stable `event_id`, workspace ID, entity type/ID and operation, matching the webhook event vocabulary. Aborted transactions publish nothing. Event access alone does not grant content reads. Consumers tolerate duplicates, pagination gaps after explicit history deletion and versioned event schemas. Future replay must require a cursor and bounded batches; live UI broadcasts are not a durable plugin event API.

## Isolation and platform adapters

Before any runtime ships, select and validate an isolation model (for example sandboxed WebAssembly or an isolated worker with a broker). Plugins must not share the privileged webview JavaScript context, access the live SQLite handle or invoke native commands directly. Enforce memory/CPU/time/storage quotas and cancellation. Treat plugin-rendered content as untrusted and isolate it from app origin.

Network is denied unless the exact HTTPS origin is explicitly granted; enforce redirects, DNS/private-network policies and revocation at the host broker. Filesystem access is either none or user-selected files mediated by host dialogs and revocable handles, never arbitrary paths or the live database. Secrets remain host-owned and out of events/backups.

The same contract must work through desktop/mobile adapters; unsupported platform capabilities return explicit errors. Runtime, packaging, signatures, update distribution, entrypoints, sandbox verification and marketplaces are deferred. Schema validity alone does not make executing a plugin safe.
