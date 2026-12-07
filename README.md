# Notra — Offline-First Notion-Style Workspace in Rust + Neon DB

Notra is a generic, platform-agnostic, offline-first Notion-style note-taking & relational database engine written in **Rust**, backed locally by **SQLite WAL + FTS5** and cloud-synced to **Neon DB (Serverless PostgreSQL)**.

Because 100% of business logic, rich-text block operations, formula/rollup evaluation, full-text search, and multi-device HLC sync live inside `notra-core`, you can build **native macOS/iOS (SwiftUI), Android (Kotlin/Jetpack Compose), Linux/Windows (Tauri/C++/GTK), CLI, and Web apps** on top of the exact same Rust core.

---

## Architecture Overview

```text
┌───────────────────┐  ┌───────────────────┐  ┌───────────────┐  ┌──────────────┐
│  Web SPA (Vanilla)│  │ Swift (macOS/iOS) │  │ Kotlin/Android│  │  Notra CLI   │
│  + Axum Server    │  │  bindings/swift/  │  │ bindings/kt/  │  │  notra-cli   │
└─────────┬─────────┘  └─────────┬─────────┘  └───────┬───────┘  └──────┬───────┘
          │ HTTP/WS              │ C-ABI (notra.h)    │ JNA / C-ABI     │ Direct Rust
          │              ┌───────┴────────────────────┴───────┐         │
          │              │      notra-ffi (cdylib/staticlib)  │         │
          │              └─────────────────┬──────────────────┘         │
          └──────────────────────┬─────────┴────────────────────────────┘
                                 ▼
                  ┌──────────────────────────────┐
                  │          notra-core          │
                  │  • 24 Notion Block Types     │
                  │  • Relational DB + Formulas  │
                  │  • HLC + Field-Level LWW     │
                  │  • Fractional Indexing       │
                  │  • Synced Blocks & Backlinks │
                  │  • Markdown/HTML/JSON I/O    │
                  └──────┬───────────────┬───────┘
                         │               │
         ┌───────────────▼───────┐  ┌────▼──────────────────────────┐
         │ notra-storage-sqlite  │  │       notra-sync-neon         │
         │ • Offline SQLite WAL  │  │ • PostgreSQL Wire (rustls SNI)│
         │ • FTS5 Full-Text      │  │ • Neon Serverless HTTP /sql   │
         │ • Indexed Backlinks   │  │ • Auto-reconnect Scale-to-Zero│
         │ • Local Outbox Op-Log │  │ • Materialized SQL Tables     │
         └───────────────────────┘  └───────────────────────────────┘
```

---

## Key Features

### Notion Block & Workspace Engine
- **Workspaces & Infinite Nested Page Tree**: Favorites, drag-and-drop reparenting, breadcrumbs, Trash (soft-delete, restore, purge).
- **Page Customization**: Emoji icons, curated gradients / external / locally-uploaded covers, Sans/Serif/Mono typography, Small Text, Full Width, Page Lock.
- **24 Block Types**: Paragraph, Heading 1–3, Bulleted List, Numbered List, To-do Checklist, Collapsible Toggle (with nested children), Quote, Callout (icon + tint), Code Block (language selector + copy), Divider, Image (URL or local/Neon blob), Bookmark, LaTeX Equation, Simple Table, 2-Column Layout, Auto Table of Contents, Child Page, Inline Child Database, **Synced Blocks** (live mirrored across pages), File, Embed.
- **Rich Editor UX**: `/` Slash Command Menu, `[[` Page Mentions (auto-creates Backlinks!), Markdown shortcuts (`# `, `## `, `- `, `1. `, `[] `, `> `, `---`, ```` ``` ````), floating Selection Formatting Toolbar, drag-and-drop block reordering with fractional indexing, `Tab`/`Shift+Tab` nesting.
- **Multi-View Relational Databases**:
  - **5 Views**: Table (inline edits + footer aggregations), Kanban Board (drag-and-drop across columns), Calendar (monthly grid + click day to add), Gallery, and List.
  - **Rich Properties**: Title, Text, Number, Select, Multi-Select, Status, Date, Checkbox, URL, Email, Phone, Person, **Relation**, **Rollup** (`Count`, `Sum`, `Avg`, `Min`, `Max`, `PercentChecked`), **Formula** (real Rust recursive-descent evaluator: `prop()`, `if()`, `concat()`, `round()`, arithmetic & comparisons), Created/Updated Time.
  - **Side Peek Drawer**: Every database row backs a full Notion page so clicking **OPEN** opens its properties + block notes in a slide-over drawer.
- **Knowledge & Collaboration**: `Cmd+K` instant offline SQLite FTS5 search, Backlinks panel, Interactive SVG Knowledge Graph, Threaded Comments (Resolve/Delete), Version History Snapshots (1-click Restore), Built-in & Custom Templates, Markdown/HTML/JSON Import & Export.

### Offline-First + Neon DB Cloud Sync
- **100% Offline-First**: Every edit writes immediately to local SQLite WAL and queues an HLC-stamped `SyncOp` in `sync_oplog`.
- **Two Neon DB Transports**:
  1. `PostgresWire`: Pure-Rust `tokio-postgres` + `rustls` TLS 1.2/1.3 with SNI (auto-handles Neon `-pooler` endpoints, `channel_binding=require`, and scale-to-zero reconnects).
  2. `NeonHttpSql`: Speaks Neon's official Serverless HTTP SQL endpoint (`POST https://<host>/sql` with `Neon-Connection-String`) — works over HTTPS port 443 for mobile apps and firewalled networks.
- **Field-Level HLC LWW Merge**: Disjoint offline edits on two devices (e.g., laptop edits page title while iPhone stars the page or edits a different database cell) merge cleanly with **zero data loss**. True concurrent edits to the exact same field resolve deterministically and are recorded in the Conflict Audit Log.
- **SQL-Queryable Neon Cloud Schema**: Syncing populates both `notra_ops` (delta log) AND materialized relational tables (`notra_pages`, `notra_blocks`, `notra_databases`, `notra_database_rows`, `notra_blobs`) directly queryable in the Neon SQL Editor.

---

## Quick Start

### 1. Run the Web App & Local Server
```bash
# Offline-only mode (uses local SQLite at ./data/notra.db):
cargo run -p notra-server

# Connected to Neon DB (PostgreSQL Wire or Neon HTTP SQL):
NEON_DATABASE_URL="postgresql://user:pass@ep-xxx-pooler.us-east-2.aws.neon.tech/neondb?sslmode=require" \
NEON_TRANSPORT_MODE="postgres_wire" \
cargo run -p notra-server
```
Open `http://localhost:3030`. You can also paste your Neon DB connection string directly inside **Sync & Neon DB** in the UI!

### 2. Agent-First CLI & MCP Server (`notra`)
`notra` works both offline against local SQLite WAL (`--db`, auto-detecting `./data/notra.db` or macOS `~/Library/Application Support/Notra/notra.db`) and live against `notra-server` / `Notra.app` (`--live` or `--server <url>`). Pass `--json` (`-j`) for deterministic JSON output:

```bash
# Workspace & page discovery
notra --json workspace ls
notra --json page ls --tree
notra --json search "Neon"

# Read, create & patch pages as Markdown
notra page get "Product Roadmap"
notra --json page create "Agent Spec" --icon "🤖" --markdown $'## Plan\n- Ship MCP server'
notra --json page edit-md "Agent Spec" --replace-old "Ship MCP server" --replace-new "Ship MCP & CLI"

# Schema-aware relational database mutations
notra --json db schema "Q4 Launch Milestones"
notra --json db row-add "Q4 Launch Milestones" -p Name="MCP Integration" -p Status="In progress" -p Points=5

# Self-documenting raw RPC escape hatch (all 49 NotraCommands)
notra api ls
notra --json api call sync_status

# Start built-in Model Context Protocol (MCP) stdio server or generate client config
notra mcp
notra mcp config --client claude    # or --client cursor

# Print bundled Agent Skill instructions
notra skill
```
See [`skills/notra-cli/SKILL.md`](skills/notra-cli/SKILL.md) for the full agent playbook.

### 3. Build Native Apps (macOS / iOS / Android / C / Tauri)
Build the shared & static native C-ABI library:
```bash
cargo build --release -p notra-ffi
```
Outputs:
- Header: [`crates/notra-ffi/include/notra.h`](crates/notra-ffi/include/notra.h)
- Dynamic/Static Libraries: `target/release/libnotra_ffi.{so,dylib,a}`
- Swift (macOS / iOS) wrapper: [`bindings/swift/NotraSDK.swift`](bindings/swift/NotraSDK.swift)
- Kotlin (Android / JVM) wrapper: [`bindings/kotlin/NotraSDK.kt`](bindings/kotlin/NotraSDK.kt)
- C Native Demo: [`examples/c_native_app/main.c`](examples/c_native_app/main.c)

### 4. Native macOS Desktop App (`Notra.app`)
Build, package (`dist/Notra.app` and `dist/Notra-macOS-<arch>.dmg`), install into `/Applications`, and launch locally on macOS 13+ (Apple Silicon or Intel):
```bash
git clone https://github.com/kchaitanya863/notra.git && cd notra && ./macos/build_macos.sh --install --open
```
Pass `--universal` for a fat `arm64` + `x86_64` build. Local SQLite data is stored at `~/Library/Application Support/Notra/notra.db` and embedded server logs at `~/Library/Logs/Notra/server.log`.

### 5. Run All Tests (Including Real PostgreSQL / Neon Sync)
```bash
# Unit + SQLite FTS5 + Neon HTTP SQL + C-FFI + Multi-device sync tests:
cargo test --workspace

# Also run live PostgreSQL / Neon wire-protocol multi-device sync tests:
TEST_POSTGRES_URL="postgres://notra:notra_secret@127.0.0.1:5439/neondb?sslmode=disable" \
cargo test --workspace
```
