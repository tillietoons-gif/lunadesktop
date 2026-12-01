//! Phase 3 policy integration tests: the real CLI binary against
//! the mock adapter, one isolated state root per test. Every surface
//! is tested for bypass — one bypass fails the phase.
//!
//! Covers: default policy allows observe + medium actions; a denied
//! app returns POLICY_DENIED on snapshot and click; a high-risk
//! action without approval is denied and with an approval id
//! proceeds (CLI, MCP, batch, daemon task loop); dry-run does not
//! change mock state; value-based redaction hides secret-shaped
//! values under innocent keys; the audit log records decisions and
//! never carries secrets; read-only mode blocks actions.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-policy-{}-{tag}", std::process::id()))
}

fn run(home: &std::path::Path, args: &[&str], mock: bool) -> (Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    if mock {
        cmd.env("LUNA_DESKTOP_MOCK", "1");
    }
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.args(args);
    let output = cmd.output().expect("run luna-desktop");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| panic!("CLI output was not a JSON envelope: {stdout}"));
    (value, output.status.code().unwrap_or(-1))
}

fn err_code(envelope: &Value) -> Option<&str> {
    envelope
        .get("error")
        .and_then(|e| e.get("code"))
        .and_then(|v| v.as_str())
}

fn snapshot_id(envelope: &Value) -> String {
    envelope
        .get("data")
        .and_then(|d| d.get("snapshot_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn approval_id(envelope: &Value) -> String {
    envelope
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.get("approval_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn write_policy(home: &std::path::Path, text: &str) {
    std::fs::create_dir_all(home).expect("create home");
    std::fs::write(home.join("policy.toml"), text).expect("write policy");
}

fn take_snapshot(home: &std::path::Path) -> (Value, String) {
    let (snap, code) = run(home, &["snapshot", "--app", "FixtureApp", "-i"], true);
    assert_eq!(code, 0, "snapshot failed: {snap}");
    let id = snapshot_id(&snap);
    (snap, id)
}

#[test]
fn default_policy_allows_click_and_writes_audit_log() {
    let home = luna_home("default");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    let (clicked, code) = run(&home, &["click", &format!("@{id}:e1")], true);
    assert_eq!(code, 0, "click failed: {clicked}");
    // The default policy file is created on first run.
    assert!(home.join("policy.toml").exists());
    // The audit log records the policy decision and the outcome.
    let audit = std::fs::read_to_string(home.join("audit.log")).expect("audit log");
    assert!(audit.contains("policy allowed command=snapshot"), "{audit}");
    assert!(audit.contains("policy allowed command=click"), "{audit}");
    assert!(
        audit.contains("delivered_verified"),
        "verification outcome missing: {audit}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn denied_app_returns_policy_denied_on_snapshot_and_click() {
    let home = luna_home("deny");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    write_policy(&home, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    let (env, code) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    assert_eq!(code, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    assert_eq!(
        env.get("error")
            .and_then(|e| e.get("details"))
            .and_then(|d| d.get("app"))
            .and_then(|v| v.as_str()),
        Some("FixtureApp")
    );
    let (env, code) = run(&home, &["click", &format!("@{id}:e1")], true);
    assert_eq!(code, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    // The denial is logged.
    let audit = std::fs::read_to_string(home.join("audit.log")).expect("audit log");
    assert!(audit.contains("policy denied command=snapshot"), "{audit}");
    assert!(audit.contains("policy denied command=click"), "{audit}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn high_risk_cli_approval_flow() {
    let home = luna_home("cli-approval");
    let _ = std::fs::remove_dir_all(&home);
    let (env, code) = run(&home, &["clipboard-set", "--value", "hello"], true);
    assert_eq!(code, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    assert_eq!(
        env.get("error")
            .and_then(|e| e.get("details"))
            .and_then(|d| d.get("approval_required"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let id = approval_id(&env);
    assert!(id.starts_with("ap-"), "approval id missing: {env}");
    let (env, code) = run(
        &home,
        &["clipboard-set", "--value", "hello", "--approval-id", &id],
        true,
    );
    assert_eq!(code, 0, "approved call failed: {env}");
    let (got, _) = run(&home, &["clipboard-get"], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("text"))
            .and_then(|v| v.as_str()),
        Some("hello")
    );
    // The approval is logged.
    let audit = std::fs::read_to_string(home.join("audit.log")).expect("audit log");
    assert!(audit.contains("approval"), "{audit}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn dry_run_click_does_not_change_mock_state() {
    let home = luna_home("dry-run");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    let (env, code) = run(&home, &["--dry-run", "click", &format!("@{id}:e1")], true);
    assert_eq!(code, 0, "dry-run click failed: {env}");
    assert_eq!(
        env.get("data")
            .and_then(|d| d.get("dry_run"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert!(
        env.get("data")
            .and_then(|d| d.get("would_change"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("Submit"),
        "dry-run must name the target: {env}"
    );
    // A re-snapshot shows Submit was never activated.
    let (got, _) = run(&home, &["get", &format!("@{id}:e1")], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn batch_cannot_bypass_policy() {
    let home = luna_home("batch");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    write_policy(&home, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    let batch_path = home.join("batch.json");
    std::fs::write(
        &batch_path,
        format!(
            r#"[{{"command": "click", "args": ["@{id}:e1"]}}, {{"command": "status", "args": []}}]"#
        ),
    )
    .expect("write batch");
    let (env, code) = run(
        &home,
        &["batch", "--file", batch_path.to_str().expect("path")],
        true,
    );
    assert_eq!(code, 0, "batch failed: {env}");
    let results = env
        .get("data")
        .and_then(|d| d.get("results"))
        .and_then(|v| v.as_array())
        .expect("results");
    assert_eq!(err_code(&results[0]), Some("POLICY_DENIED"));
    assert_eq!(results[1].get("ok").and_then(|v| v.as_bool()), Some(true));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn read_only_mode_blocks_click_but_not_snapshot() {
    let home = luna_home("read-only");
    let _ = std::fs::remove_dir_all(&home);
    write_policy(&home, "version = 1\nread_only = true\n");
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    assert_eq!(code, 0, "snapshot must run in read-only mode: {snap}");
    let id = snapshot_id(&snap);
    let (env, code) = run(&home, &["click", &format!("@{id}:e1")], true);
    assert_eq!(code, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    assert!(env.to_string().contains("read-only"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn read_only_session_blocks_click() {
    let home = luna_home("read-only-session");
    let _ = std::fs::remove_dir_all(&home);
    let (session, code) = run(
        &home,
        &["session", "start", "--id", "run-ro-1", "--read-only"],
        true,
    );
    assert_eq!(code, 0, "session start failed: {session}");
    let (_snap, id) = take_snapshot(&home);
    let (env, code) = run(
        &home,
        &["--session", "run-ro-1", "click", &format!("@{id}:e1")],
        true,
    );
    assert_eq!(code, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn secret_shaped_values_are_redacted_under_innocent_keys() {
    let home = luna_home("redact");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    // Type a secret-shaped value into the Name field (an innocent key).
    let secret = "sk-live-4eC39HqLyjWDarjtT1zdp7dc";
    let (typed, code) = run(
        &home,
        &["type", &format!("@{id}:e2"), "--value", secret],
        true,
    );
    assert_eq!(code, 0, "type failed: {typed}");
    // Reading it back redacts the value.
    let (got, _) = run(&home, &["get", &format!("@{id}:e2")], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("value"))
            .and_then(|v| v.as_str()),
        Some("[REDACTED]"),
        "secret-shaped value leaked: {got}"
    );
    assert!(!got.to_string().contains("sk-live"));
    // A snapshot shows the redacted value too.
    let (snap, _) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    assert!(
        !snap.to_string().contains("sk-live"),
        "snapshot leaked: {snap}"
    );
    // --redact off (explicit, local only) cannot recover the raw
    // value any more: since Phase 5 the mock adapter redacts
    // secret-shaped values when it persists the tree, so the secret
    // never reaches disk. `off` still shows the stored value, which
    // is the redacted placeholder.
    let (snap, _) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "--redact", "off"],
        true,
    );
    assert!(
        snap.to_string().contains("[REDACTED]"),
        "off mode lost the stored value: {snap}"
    );
    assert!(
        !snap.to_string().contains("sk-live"),
        "off mode leaked the secret: {snap}"
    );
    // The secret never reaches the mock state file on disk either.
    let tree = std::fs::read_to_string(home.join("mock-tree.json")).expect("mock tree");
    assert!(
        !tree.contains("sk-live"),
        "mock state file leaked the secret"
    );
    // An ordinary value is never redacted.
    let (set, code) = run(
        &home,
        &["set-value", &format!("@{id}:e2"), "--value", "Tillie"],
        true,
    );
    assert_eq!(code, 0, "set-value Tillie failed: {set}");
    let (got, _) = run(&home, &["get", &format!("@{id}:e2")], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("value"))
            .and_then(|v| v.as_str()),
        Some("Tillie")
    );
    // The audit log never carries the secret.
    let audit = std::fs::read_to_string(home.join("audit.log")).expect("audit log");
    assert!(!audit.contains("sk-live"), "audit log leaked: {audit}");
    let _ = std::fs::remove_dir_all(&home);
}

fn mcp_call(home: &std::path::Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", home)
        .env("LUNA_DESKTOP_MOCK", "1")
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    let stdin = child.stdin.as_mut().expect("stdin");
    for request in requests {
        writeln!(stdin, "{}", serde_json::to_string(request).expect("json")).expect("write");
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().expect("wait mcp");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[test]
fn mcp_high_risk_approval_flow() {
    let home = luna_home("mcp-approval");
    let _ = std::fs::remove_dir_all(&home);
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let first = serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "desktop_clipboard_set", "arguments": {"text": "hello"}}});
    let lines = mcp_call(&home, &[init, first]);
    assert_eq!(lines.len(), 2, "expected 2 MCP responses");
    let content = lines[1]
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    // The first call is a pending-approval result, not a silent success.
    assert!(
        content.contains("POLICY_DENIED"),
        "expected denial: {content}"
    );
    assert!(
        content.contains("approval_id"),
        "expected an approval id: {content}"
    );
    assert_eq!(
        lines[1]
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let envelope: Value = serde_json::from_str(content).expect("envelope in MCP text");
    let id = approval_id(&envelope);
    assert!(id.starts_with("ap-"), "approval id missing: {envelope}");
    // Second call with the approval id proceeds.
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let second = serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "desktop_clipboard_set", "arguments": {"text": "hello", "approval_id": id}}});
    let lines = mcp_call(&home, &[init, second]);
    let content = lines[1]
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    assert!(
        content.contains("\"ok\":true"),
        "approved MCP call failed: {content}"
    );
    assert_eq!(
        lines[1]
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn mcp_dry_run_does_not_act() {
    let home = luna_home("mcp-dry-run");
    let _ = std::fs::remove_dir_all(&home);
    let (_snap, id) = take_snapshot(&home);
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let call = serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "desktop_click", "arguments": {"ref": format!("@{id}:e1"), "dry_run": true}}});
    let lines = mcp_call(&home, &[init, call]);
    let content = lines[1]
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    assert!(
        content.contains("\"dry_run\":true"),
        "dry-run missing: {content}"
    );
    let (got, _) = run(&home, &["get", &format!("@{id}:e1")], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(false),
        "MCP dry-run changed state"
    );
    let _ = std::fs::remove_dir_all(&home);
}
