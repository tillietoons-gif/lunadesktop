//! Phase 5 MCP v2 integration tests: the real CLI binary over
//! stdio, one isolated state root per test. Covers: tools/list
//! returns 75 tools (same names as v1); a tools/call to
//! desktop_status works in-process; a long action streams progress
//! events; a per-call timeout cancels a slow call; a session
//! started via MCP v2 is inherited by the next call; a secret-typed
//! type call is redacted in traces and on disk.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-mcpv2-{}-{tag}", std::process::id()))
}

/// A running `luna-desktop mcp --v2` child with line IO.
struct McpV2 {
    child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
}

impl McpV2 {
    fn spawn(home: &std::path::Path) -> McpV2 {
        let mut child = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
            .env("LUNA_DESKTOP_HOME", home)
            .env("LUNA_DESKTOP_MOCK", "1")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .arg("mcp")
            .arg("--v2")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mcp --v2");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        McpV2 {
            child,
            stdin,
            reader: BufReader::new(stdout),
        }
    }

    /// Send one request object.
    fn send(&mut self, request: &Value) {
        let line = serde_json::to_string(request).expect("serialise request");
        writeln!(self.stdin, "{line}").expect("write request");
        self.stdin.flush().expect("flush request");
    }

    /// Read messages until the response with `id` arrives, collecting
    /// any progress notifications seen on the way.
    fn read_until(&mut self, id: &Value) -> (Value, Vec<Value>) {
        let mut progress = Vec::new();
        loop {
            let mut line = String::new();
            let read = self
                .reader
                .read_line(&mut line)
                .expect("read MCP v2 response");
            assert!(read > 0, "MCP v2 server closed the stream");
            let value: Value = serde_json::from_str(line.trim()).expect("MCP v2 line is JSON");
            if value.get("method").and_then(|m| m.as_str()) == Some("notifications/progress") {
                progress.push(value);
                continue;
            }
            if value.get("id") == Some(id) {
                return (value, progress);
            }
        }
    }

    /// Call one tool and return (result, progress events).
    fn call(&mut self, id: i64, name: &str, arguments: Value) -> (Value, Vec<Value>) {
        self.send(&json!({
            "jsonrpc": "2.0", "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }));
        self.read_until(&json!(id))
    }

    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One-shot CLI run (for the snapshot ref used by the wait test).
fn run(home: &std::path::Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", home)
        .env("LUNA_DESKTOP_MOCK", "1")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .args(args)
        .output()
        .expect("run luna-desktop");
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
        .expect("CLI output is a JSON envelope")
}

fn result_text(response: &Value) -> String {
    response
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string()
}

fn result_envelope(response: &Value) -> Value {
    serde_json::from_str(&result_text(response)).unwrap_or(Value::Null)
}

#[test]
fn tools_list_returns_75_in_process() {
    let home = luna_home("list");
    let _ = std::fs::remove_dir_all(&home);
    let mut server = McpV2::spawn(&home);
    server.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let (init, _) = server.read_until(&json!(1));
    assert_eq!(
        init["result"]["serverInfo"]["name"],
        json!("luna-desktop"),
        "initialize failed: {init}"
    );
    server.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let (list, _) = server.read_until(&json!(2));
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 75, "MCP v2 must list 75 tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
        .collect();
    assert!(names.contains(&"desktop_snapshot"));
    assert!(names.contains(&"desktop_status"));
    assert!(names.contains(&"desktop_sandbox_exec"));
    // v2 schemas carry the new fields.
    let snapshot = tools
        .iter()
        .find(|t| t.get("name").and_then(|n| n.as_str()) == Some("desktop_snapshot"))
        .expect("desktop_snapshot tool");
    assert!(
        snapshot["inputSchema"]["properties"]
            .get("timeout_ms")
            .is_some(),
        "timeout_ms missing from v2 schema"
    );
    assert!(
        snapshot["inputSchema"]["properties"]
            .get("session")
            .is_some(),
        "session missing from v2 schema"
    );
    // A tools/call works in-process (no child process per call).
    let (status, progress) = server.call(3, "desktop_status", json!({}));
    assert!(!progress.is_empty(), "even a fast call emits progress");
    let envelope = result_envelope(&status);
    assert_eq!(
        envelope["ok"],
        json!(true),
        "desktop_status failed: {envelope}"
    );
    assert_eq!(envelope["command"], json!("status"));
    server.stop();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn session_started_via_mcp_v2_is_inherited() {
    let home = luna_home("session");
    let _ = std::fs::remove_dir_all(&home);
    let mut server = McpV2::spawn(&home);
    server.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let _ = server.read_until(&json!(1));
    let (started, _) = server.call(2, "desktop_session_start", json!({"id": "mcp2-inherit"}));
    let envelope = result_envelope(&started);
    assert_eq!(
        envelope["ok"],
        json!(true),
        "session start failed: {envelope}"
    );
    // The next call carries no session argument, yet the trace
    // lands in the started session's directory — the session was
    // inherited.
    let (snap, _) = server.call(3, "desktop_snapshot", json!({"app": "FixtureApp"}));
    let envelope = result_envelope(&snap);
    assert_eq!(envelope["ok"], json!(true), "snapshot failed: {envelope}");
    let trace_dir = home.join("sessions").join("mcp2-inherit").join("trace");
    assert!(
        trace_dir.exists(),
        "inherited session has no trace dir: {}",
        trace_dir.display()
    );
    server.stop();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn slow_call_streams_progress_and_times_out() {
    let home = luna_home("timeout");
    let _ = std::fs::remove_dir_all(&home);
    let snap = run(&home, &["snapshot", "--app", "FixtureApp"]);
    let id = snap["data"]["snapshot_id"].as_str().expect("snapshot id");
    let reference = format!("@{id}:e1");
    let mut server = McpV2::spawn(&home);
    server.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let _ = server.read_until(&json!(1));
    // `wait --wait-for-gone` on a present element blocks until its
    // wait-timeout (10 s); the per-call timeout (600 ms) must end
    // the call first, after streaming progress events.
    let started = std::time::Instant::now();
    let (response, progress) = server.call(
        2,
        "desktop_wait",
        json!({"wait_for_gone": reference, "wait_timeout": 10000, "timeout_ms": 600}),
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "timeout did not fire promptly: {elapsed:?}"
    );
    assert!(
        progress.len() >= 2,
        "expected progress events while waiting, got {}",
        progress.len()
    );
    assert!(
        progress
            .iter()
            .any(|p| p["params"]["progress"].as_u64() == Some(0)),
        "no progress 0 event"
    );
    let envelope = result_envelope(&response);
    assert_eq!(envelope["ok"], json!(false), "timed-out call reported ok");
    assert_eq!(
        envelope["error"]["code"],
        json!("TIMEOUT"),
        "expected TIMEOUT, got {envelope}"
    );
    assert_eq!(response["result"]["isError"], json!(true));
    server.stop();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn secret_typed_over_mcp_v2_is_redacted_end_to_end() {
    let home = luna_home("secret");
    let _ = std::fs::remove_dir_all(&home);
    let snap = run(&home, &["snapshot", "--app", "FixtureApp"]);
    let id = snap["data"]["snapshot_id"].as_str().expect("snapshot id");
    let reference = format!("@{id}:e2");
    let mut server = McpV2::spawn(&home);
    server.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let _ = server.read_until(&json!(1));
    let secret = "sk-live-mcp2secret9";
    let (response, _) = server.call(
        2,
        "desktop_type",
        json!({"ref": reference, "secret_value": secret}),
    );
    let envelope = result_envelope(&response);
    assert_eq!(
        envelope["ok"],
        json!(true),
        "secret type failed: {envelope}"
    );
    assert_eq!(
        envelope["data"]["delivery"],
        json!("delivered_verified"),
        "secret type was not verified: {envelope}"
    );
    server.stop();
    // The secret appears nowhere under the state root: not in
    // traces, not in the audit log, not in the mock state file.
    let mut leaked = Vec::new();
    collect_files(&home, &mut leaked);
    for path in leaked {
        let bytes = std::fs::read(&path).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "secret leaked into {}",
            path.display()
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// All files under a directory, recursively.
fn collect_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(read) = std::fs::read_dir(dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
}
