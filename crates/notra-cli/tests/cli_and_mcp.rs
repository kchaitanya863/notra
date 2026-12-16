use notra_core::NotraEngine;
use notra_server::{build_router, AppState};
use notra_storage_sqlite::SqliteStore;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn notra_bin() -> &'static str {
    env!("CARGO_BIN_EXE_notra")
}

fn run_cli(db: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(notra_bin())
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .expect("failed to execute notra CLI binary")
}

fn run_cli_json(db: &std::path::Path, args: &[&str]) -> Value {
    let mut full_args = vec!["--json"];
    full_args.extend_from_slice(args);
    let out = run_cli(db, &full_args);
    assert!(
        out.status.success(),
        "command {:?} failed:\nstdout: {}\nstderr: {}",
        full_args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON from {:?}: {e}\nstdout: {}",
            full_args,
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

#[test]
fn cli_agent_workflows_end_to_end() {
    let tmp = TempDir::new("notra_cli_e2e");
    let db = tmp.path.join("agent.db");

    // 1. Seed & list pages
    let ws = run_cli_json(&db, &["init"]);
    assert!(ws["id"].as_str().is_some());

    let pages = run_cli_json(&db, &["page", "ls"]);
    assert!(!pages.as_array().unwrap().is_empty());

    let tree = run_cli_json(&db, &["page", "ls", "--tree"]);
    assert!(!tree.as_array().unwrap().is_empty());

    // 2. Create page from Markdown & read back
    let created = run_cli_json(
        &db,
        &[
            "page",
            "create",
            "Agent Spec",
            "--icon",
            "🤖",
            "--markdown",
            "## Goals\n- Fast\n- Local\n",
        ],
    );
    assert_eq!(created["title"], "Agent Spec");

    let md_out = run_cli(&db, &["page", "get", "Agent Spec"]);
    assert!(md_out.status.success());
    let md_str = String::from_utf8_lossy(&md_out.stdout);
    assert!(md_str.contains("# Agent Spec"));
    assert!(md_str.contains("- Fast"));

    // 3. Targeted Markdown edit
    let edited = run_cli_json(
        &db,
        &[
            "page",
            "edit-md",
            "Agent Spec",
            "--replace-old",
            "- Fast",
            "--replace-new",
            "- Sub-millisecond FTS5",
        ],
    );
    assert!(edited["blocks_count"].as_u64().unwrap() >= 3);

    let md_after = run_cli(&db, &["page", "get", "Agent Spec"]);
    let md_after_str = String::from_utf8_lossy(&md_after.stdout);
    assert!(md_after_str.contains("- Sub-millisecond FTS5"));
    assert!(!md_after_str.contains("- Fast"));

    // 4. Typed block appends (todo + code)
    let todo_blk = run_cli_json(
        &db,
        &[
            "block",
            "add",
            "Agent Spec",
            "--type",
            "todo",
            "--text",
            "Ship MCP",
        ],
    );
    assert_eq!(todo_blk["content"]["type"], "todo");

    let code_blk = run_cli_json(
        &db,
        &[
            "block",
            "add",
            "Agent Spec",
            "--type",
            "code",
            "--language",
            "rust",
            "--text",
            "fn main() {}",
        ],
    );
    assert_eq!(code_blk["content"]["type"], "code");
    assert_eq!(code_blk["content"]["language"], "rust");

    // 5. Schema-aware database inspection & typed row insertion
    let dbs = run_cli_json(&db, &["db", "ls"]);
    assert!(!dbs.as_array().unwrap().is_empty());

    let schema = run_cli_json(&db, &["db", "schema", "Product Roadmap"]);
    assert_eq!(schema["title"], "Q4 Launch Milestones");

    let new_row = run_cli_json(
        &db,
        &[
            "db",
            "row-add",
            "Q4 Launch Milestones",
            "-p",
            "Name=MCP Integration",
            "-p",
            "Status=In progress",
            "-p",
            "Priority=High",
            "-p",
            "Points=5",
        ],
    );
    let row_id = new_row["id"].as_str().unwrap().to_string();

    let queried = run_cli_json(&db, &["db", "query", "Q4 Launch Milestones"]);
    let rows = queried["rows"].as_array().unwrap();
    let matched = rows.iter().find(|r| r["row"]["id"] == row_id).unwrap();
    assert_eq!(
        matched["row"]["properties"]["title"]["value"],
        "MCP Integration"
    );
    assert_eq!(
        matched["row"]["properties"]["status"]["value"],
        "In progress"
    );

    // 6. Comments, snapshots, search
    let comment = run_cli_json(
        &db,
        &["comment", "add", "Agent Spec", "Reviewed by CLI test"],
    );
    assert_eq!(comment["body"], "Reviewed by CLI test");
    let comments = run_cli_json(&db, &["comment", "ls", "Agent Spec"]);
    assert_eq!(comments.as_array().unwrap().len(), 1);

    let snap = run_cli_json(&db, &["snapshot", "create", "Agent Spec", "--label", "v1"]);
    assert_eq!(snap["label"], "v1");
    let snaps = run_cli_json(&db, &["snapshot", "ls", "Agent Spec"]);
    assert_eq!(snaps.as_array().unwrap().len(), 1);

    let hits = run_cli_json(&db, &["search", "Sub-millisecond"]);
    assert!(!hits.as_array().unwrap().is_empty());

    // 7. Self-documenting API catalog & raw RPC call
    let api_cmds = run_cli_json(&db, &["api", "ls"]);
    assert!(api_cmds.as_array().unwrap().len() >= 45);

    let status = run_cli_json(&db, &["api", "call", "sync_status"]);
    assert!(status["device_id"].as_str().is_some());

    // 8. Skill & MCP config commands
    let skill_out = Command::new(notra_bin()).arg("skill").output().unwrap();
    assert!(skill_out.status.success());
    let skill_txt = String::from_utf8_lossy(&skill_out.stdout);
    assert!(skill_txt.contains("notra mcp"));

    let mcp_cfg = Command::new(notra_bin())
        .args(["mcp", "config", "--client", "cursor"])
        .output()
        .unwrap();
    assert!(mcp_cfg.status.success());
    assert!(String::from_utf8_lossy(&mcp_cfg.stdout).contains("mcpServers"));
}

#[test]
fn cli_backups_require_explicit_replacement_and_never_overwrite_existing_files() {
    let tmp = TempDir::new("notra_cli_backup");
    let db = tmp.path.join("local.db");
    let backup = tmp.path.join("workspace.notra");
    run_cli_json(&db, &["init"]);
    let before = run_cli_json(&db, &["page", "ls"]);
    let file = backup.to_str().unwrap();
    run_cli_json(&db, &["backup", "save", file]);
    let original = std::fs::read(&backup).unwrap();
    assert!(!run_cli(&db, &["backup", "save", file]).status.success());
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    assert!(!run_cli(&db, &["backup", "save", db.to_str().unwrap()])
        .status
        .success());
    run_cli_json(&db, &["page", "create", "After backup"]);
    assert!(!run_cli(&db, &["backup", "restore", file]).status.success());
    assert_eq!(
        run_cli_json(&db, &["page", "ls"]).as_array().unwrap().len(),
        before.as_array().unwrap().len() + 1
    );
    let restored = run_cli_json(&db, &["backup", "restore", file, "--yes"]);
    assert!(std::path::Path::new(restored["recovery_file"].as_str().unwrap()).exists());
    assert_eq!(
        run_cli_json(&db, &["page", "ls"]).as_array().unwrap().len(),
        before.as_array().unwrap().len()
    );
}

#[test]
fn mcp_stdio_protocol_end_to_end() {
    let tmp = TempDir::new("notra_mcp_e2e");
    let db = tmp.path.join("mcp.db");

    let mut child = Command::new(notra_bin())
        .arg("--db")
        .arg(&db)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn notra mcp");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    fn send_raw(stdin: &mut std::process::ChildStdin, line: &str) {
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    fn read_json(reader: &mut BufReader<std::process::ChildStdout>) -> Value {
        let mut resp_line = String::new();
        reader.read_line(&mut resp_line).unwrap();
        serde_json::from_str(&resp_line).unwrap_or_else(|e| {
            panic!("invalid JSON-RPC response: {e}\nline: {resp_line}");
        })
    }

    fn rpc(
        stdin: &mut std::process::ChildStdin,
        reader: &mut BufReader<std::process::ChildStdout>,
        req: &Value,
    ) -> Value {
        send_raw(stdin, &serde_json::to_string(req).unwrap());
        read_json(reader)
    }

    // 1. initialize
    let init_resp = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "notra-test", "version": "1.0" }
            }
        }),
    );
    assert_eq!(init_resp["id"], 1);
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "notra");

    // 2. Notification (must NOT emit response) followed immediately by ping
    send_raw(
        &mut stdin,
        &json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
    );

    let ping_resp = rpc(
        &mut stdin,
        &mut reader,
        &json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
    );
    assert_eq!(ping_resp["id"], 2);
    assert!(ping_resp["result"].is_object());

    // 3. tools/list
    let tools_resp = rpc(
        &mut stdin,
        &mut reader,
        &json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
    );
    let tools = tools_resp["result"]["tools"].as_array().unwrap();
    assert!(!tools.iter().any(|t| t["name"] == "notra_sync_now"));
    assert!(tools.iter().any(|t| t["name"] == "notra_create_page"));
    assert!(tools.iter().any(|t| t["name"] == "notra_dispatch"));

    // 4. tools/call workflow
    let lp = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "notra_list_pages", "arguments": {} }
        }),
    );
    assert_eq!(lp["result"]["isError"], false);

    let cp = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "notra_create_page",
                "arguments": {
                    "title": "MCP Page",
                    "markdown": "## Plan\n- Step one\n"
                }
            }
        }),
    );
    assert_eq!(cp["result"]["isError"], false);

    let gp = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "notra_get_page",
                "arguments": { "page_id": "MCP Page", "format": "markdown" }
            }
        }),
    );
    assert!(gp["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Step one"));

    let up = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "notra_update_page",
                "arguments": {
                    "page_id": "MCP Page",
                    "replace_old": "Step one",
                    "replace_new": "Step completed"
                }
            }
        }),
    );
    assert_eq!(up["result"]["isError"], false);

    let srch = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "notra_search", "arguments": { "query": "Step completed" } }
        }),
    );
    assert!(srch["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("MCP Page"));

    let ld = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": { "name": "notra_list_databases", "arguments": {} }
        }),
    );
    assert!(ld["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Q4 Launch Milestones"));

    let cr = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "notra_create_database_row",
                "arguments": {
                    "database_id": "Q4 Launch Milestones",
                    "properties": { "Name": "MCP Row", "Status": "Done", "Points": 3 }
                }
            }
        }),
    );
    assert_eq!(cr["result"]["isError"], false);

    let qd = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "notra_query_database",
                "arguments": { "database_id": "Q4 Launch Milestones" }
            }
        }),
    );
    assert!(qd["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("MCP Row"));

    let cm = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "notra_comments",
                "arguments": { "action": "add", "page_id": "MCP Page", "body": "MCP comment" }
            }
        }),
    );
    assert_eq!(cm["result"]["isError"], false);

    let sn = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "notra_snapshots",
                "arguments": { "action": "create", "page_id": "MCP Page", "label": "snap1" }
            }
        }),
    );
    assert_eq!(sn["result"]["isError"], false);

    let kg = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": { "name": "notra_knowledge_graph", "arguments": {} }
        }),
    );
    assert_eq!(kg["result"]["isError"], false);

    let dp = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "notra_dispatch",
                "arguments": { "cmd": "sync_status" }
            }
        }),
    );
    assert_eq!(dp["result"]["isError"], false);

    let bad_tool = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": { "name": "nonexistent_tool", "arguments": {} }
        }),
    );
    assert_eq!(bad_tool["result"]["isError"], true);

    // 5. resources/list & resources/read
    let rl = rpc(
        &mut stdin,
        &mut reader,
        &json!({"jsonrpc":"2.0","id":17,"method":"resources/list"}),
    );
    let resources = rl["result"]["resources"].as_array().unwrap();
    assert!(resources
        .iter()
        .any(|r| r["uri"] == "notra://workspace/tree"));

    let rr = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "resources/read",
            "params": { "uri": "notra://workspace/tree" }
        }),
    );
    assert_eq!(rr["result"]["contents"][0]["mimeType"], "application/json");

    // 6. prompts/list & prompts/get
    let pl = rpc(
        &mut stdin,
        &mut reader,
        &json!({"jsonrpc":"2.0","id":19,"method":"prompts/list"}),
    );
    assert!(!pl["result"]["prompts"].as_array().unwrap().is_empty());

    let pg = rpc(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "prompts/get",
            "params": { "name": "workspace_briefing", "arguments": {} }
        }),
    );
    assert!(!pg["result"]["messages"].as_array().unwrap().is_empty());

    // 7. Unknown method & malformed JSON
    let unk = rpc(
        &mut stdin,
        &mut reader,
        &json!({"jsonrpc":"2.0","id":21,"method":"foo/bar"}),
    );
    assert_eq!(unk["error"]["code"], -32601);

    send_raw(&mut stdin, "{not valid json");
    let parse_err = read_json(&mut reader);
    assert_eq!(parse_err["error"]["code"], -32700);

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn cli_live_http_server_mode() {
    let tmp = TempDir::new("notra_cli_live_http");
    let db = tmp.path.join("server.db");
    let store = Arc::new(SqliteStore::open(&db).unwrap());
    let engine = Arc::new(NotraEngine::new(store, None, None).await.unwrap());
    engine.ensure_seeded().await.unwrap();

    let state = Arc::new(AppState::new(engine));
    let app = build_router(state, None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let url_clone = base_url.clone();
    tokio::task::spawn_blocking(move || {
        let ls_out = Command::new(notra_bin())
            .args(["--server", &url_clone, "--json", "page", "ls"])
            .output()
            .unwrap();
        assert!(
            ls_out.status.success(),
            "live page ls failed: {}",
            String::from_utf8_lossy(&ls_out.stderr)
        );
        let pages: Value = serde_json::from_slice(&ls_out.stdout).unwrap();
        assert!(!pages.as_array().unwrap().is_empty());

        let create_out = Command::new(notra_bin())
            .args([
                "--server",
                &url_clone,
                "--json",
                "page",
                "create",
                "Via Live Server",
                "--markdown",
                "Hello from live agent",
            ])
            .output()
            .unwrap();
        assert!(
            create_out.status.success(),
            "live page create failed: {}",
            String::from_utf8_lossy(&create_out.stderr)
        );
        let page: Value = serde_json::from_slice(&create_out.stdout).unwrap();
        assert_eq!(page["title"], "Via Live Server");

        let get_out = Command::new(notra_bin())
            .args(["--server", &url_clone, "page", "get", "Via Live Server"])
            .output()
            .unwrap();
        assert!(get_out.status.success());
        assert!(String::from_utf8_lossy(&get_out.stdout).contains("Hello from live agent"));
    })
    .await
    .unwrap();

    server_task.abort();
}
