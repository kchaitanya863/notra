---
name: notra-cli
description: Operate Notra's local notes, relational databases, retained history and file backups from the terminal or MCP using the `notra` CLI.
---

# Notra Agent CLI & MCP (`notra`)

`notra` gives AI coding agents deterministic, token-lean access to Notra workspaces—either directly against the local SQLite WAL store (default, auto-discovering `./data/notra.db` or `~/Library/Application Support/Notra/notra.db` on macOS) or against a running `notra-server` / `Notra.app` HTTP instance via `--live` or `--server <url>`.

Always pass `--json` (`-j`) when scripting or consuming structured output in an agent loop.

## Quick Discovery

```bash
notra --json workspace ls
notra --json page ls --tree
notra --json db ls
notra --json db schema "<Database Title or ID>"
notra api ls                    # Discover supported RPCs and argument examples
```

## Reading & Editing Pages as Markdown

```bash
# Search offline SQLite FTS5 index
notra --json search "Roadmap" --limit 10

# Read a page as clean Markdown (default) or full JSON bundle
notra page get "Product Roadmap"
notra --json page get "Product Roadmap" --format json --backlinks

# Create a page from inline Markdown or stdin
notra --json page create "Design Spec" --icon "📐" --markdown $'## Goals\n- Fast\n- Offline-first'
cat spec.md | notra --json page create "Design Spec" --markdown-stdin

# Targeted exact text replacement inside a page (avoids rewriting unrelated blocks)
notra --json page edit-md "Design Spec" --replace-old "- Fast" --replace-new "- Sub-millisecond FTS5"

# Append structured blocks cleanly
notra --json block add "Design Spec" --type todo --text "Ship MCP stdio server"
notra --json block add "Design Spec" --type code --language rust --text 'println!("hello");'
```

## Schema-Aware Relational Databases

Inspect column names, types, and valid `select`/`status` options first, then write rows using `-p Key=Value`:

```bash
notra --json db schema "Q4 Launch Milestones"
notra --json db query "Q4 Launch Milestones"
notra --json db row-add "Q4 Launch Milestones" -p Name="CLI & MCP" -p Status="In progress" -p Priority="High" -p Points=5
notra --json db row-update "Q4 Launch Milestones" <ROW_ID> -p Status="Done"
```

## Live App / Server Mode vs Local SQLite

- **Local SQLite (default):** Reads/writes WAL SQLite directly with `busy_timeout = 5000ms` (`--db /path/to/notra.db`).
- **Live HTTP (`--live` or `--server http://127.0.0.1:3030`):** Dispatches commands through a running `Notra.app` (`127.0.0.1:47291`) or `notra-server` so UI tabs update in real time via WebSocket.

## Raw Escape Hatch (`notra api`)

Every engine command is directly callable:

```bash
notra api ls page
notra --json api call sync_status
notra --json api call query_database --args '{"database_id":"<UUID>"}'
```

## Local backups and recovery

```text
notra backup save workspace.notra
notra backup restore workspace.notra --yes
notra status
```

Backups include all workspaces, attachments and retained history. Save refuses to overwrite an existing file. Restore replaces every workspace after validation and preserves a pre-restore recovery file; always get explicit user authorization before running it. Backups are unencrypted. Users may save them in OneDrive/iCloud folders; never move the live WAL database into a synced folder.

Use raw `local` with an `operation` object for automatic history, reminder and webhook settings; for example `{"operation":{"action":"status"}}`. Pass JSON with `--args-file` when shell quoting is inconvenient. Restoring an entity requires its parents to exist. Do not delete history, discard drafts or enable outgoing webhooks without the user's direction.

Neon sync/configuration are removed. The local database is authoritative; remote-only content is not imported. Legacy `sync_status` remains a compatibility read, not cloud synchronization.

## MCP Server (`notra mcp`)

Run `notra mcp` as a standard JSON-RPC 2.0 MCP stdio server (or generate client configs with `notra mcp config --client claude` / `--client cursor`).
