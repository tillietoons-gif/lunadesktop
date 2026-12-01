//! End-to-end conformance: the real CLI binary against the mock
//! adapter (LUNA_DESKTOP_MOCK=1), with an isolated state root.

use std::process::Command;

use serde_json::Value;

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-conformance-{}-{tag}", std::process::id()))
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

fn snapshot_id(envelope: &Value) -> String {
    envelope
        .get("data")
        .and_then(|d| d.get("snapshot_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn first_button_ref(envelope: &Value) -> String {
    let windows = envelope
        .get("data")
        .and_then(|d| d.get("windows"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for window in windows {
        if let Some(children) = window
            .get("root")
            .and_then(|r| r.get("children"))
            .and_then(|v| v.as_array())
        {
            for child in children {
                if child.get("role").and_then(|v| v.as_str()) == Some("button") {
                    let id = child.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let snap = snapshot_id(envelope);
                    return format!("@{snap}:{id}");
                }
            }
        }
    }
    panic!("no button in fixture snapshot")
}

#[test]
fn mock_snapshot_click_resnapshot_verifies() {
    let home = luna_home("snap");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp", "-i"], true);
    assert_eq!(code, 0, "snapshot failed: {snap}");
    assert_eq!(snap.get("ok").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(snap.get("version").and_then(|v| v.as_str()), Some("1.0"));
    let button_ref = first_button_ref(&snap);
    let (clicked, code) = run(&home, &["click", &button_ref], true);
    assert_eq!(code, 0, "click failed: {clicked}");
    assert_eq!(
        clicked
            .get("data")
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str()),
        Some("delivered_verified"),
        "click was not verified: {clicked}"
    );
    let (snap2, code) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    assert_eq!(code, 0, "re-snapshot failed: {snap2}");
    let snap2_id = snapshot_id(&snap2);
    assert_ne!(snap2_id, snapshot_id(&snap));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn mock_type_set_value_check_flow() {
    let home = luna_home("type");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    let snap_id = snapshot_id(&snap);
    // e2 is the text field, e3 the checkbox (tree order in the fixture).
    let (typed, code) = run(
        &home,
        &["type", &format!("@{snap_id}:e2"), "--value", "Tillie"],
        true,
    );
    assert_eq!(code, 0, "type failed: {typed}");
    assert_eq!(
        typed
            .get("data")
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str()),
        Some("delivered_verified")
    );
    let (checked, code) = run(&home, &["check", &format!("@{snap_id}:e3")], true);
    assert_eq!(code, 0, "check failed: {checked}");
    assert_eq!(
        checked
            .get("data")
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str()),
        Some("delivered_verified")
    );
    let (got, _) = run(&home, &["get", &format!("@{snap_id}:e2")], true);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("value"))
            .and_then(|v| v.as_str()),
        Some("Tillie")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn bare_ref_rejected_and_held_input_refuses() {
    let home = luna_home("bare");
    let _ = std::fs::remove_dir_all(&home);
    let (envelope, code) = run(&home, &["click", "@e1"], true);
    assert_eq!(code, 2);
    assert_eq!(
        envelope
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("INVALID_ARGS")
    );
    let (envelope, code) = run(&home, &["key-down", "a"], true);
    assert_eq!(code, 1);
    assert_eq!(
        envelope
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("ACTION_NOT_SUPPORTED")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn real_adapter_fails_closed_without_bus() {
    let home = luna_home("real");
    let _ = std::fs::remove_dir_all(&home);
    let (envelope, code) = run(&home, &["snapshot", "--app", "FixtureApp"], false);
    assert_eq!(code, 1);
    assert_eq!(
        envelope
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("PERM_DENIED")
    );
    let (status, code) = run(&home, &["status"], false);
    assert_eq!(code, 0, "status failed: {status}");
    assert_eq!(
        status
            .get("data")
            .and_then(|d| d.get("accessibility"))
            .and_then(|v| v.as_str()),
        Some("denied")
    );
    assert_eq!(
        status
            .get("data")
            .and_then(|d| d.get("supported_surfaces"))
            .and_then(|v| v.as_array())
            .map(|a| a.len()),
        Some(0)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn mcp_tools_list_returns_75() {
    let home = luna_home("mcp");
    let _ = std::fs::remove_dir_all(&home);
    let mut child = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", &home)
        .env("LUNA_DESKTOP_MOCK", "1")
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    use std::io::Write;
    let stdin = child.stdin.as_mut().expect("stdin");
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    writeln!(stdin, "{}", serde_json::to_string(&init).expect("init")).expect("write init");
    let list = serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
    writeln!(stdin, "{}", serde_json::to_string(&list).expect("list")).expect("write list");
    let call = serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "desktop_status", "arguments": {}}});
    writeln!(stdin, "{}", serde_json::to_string(&call).expect("call")).expect("write call");
    drop(child.stdin.take());
    let output = child.wait_with_output().expect("wait mcp");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let lines: Vec<Value> = stdout
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(lines.len(), 3, "expected 3 MCP responses, got: {stdout}");
    let tools = lines[1]
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(tools.len(), 75, "MCP tools/list must return 75 tools");
    let status_text = lines[2]
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let status_envelope: Value = serde_json::from_str(status_text).expect("status envelope");
    assert_eq!(
        status_envelope.get("ok").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        status_envelope.get("command").and_then(|v| v.as_str()),
        Some("status")
    );
    let _ = std::fs::remove_dir_all(&home);
}
