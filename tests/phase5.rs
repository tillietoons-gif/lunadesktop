//! Phase 5 remote + sandbox + lease integration tests: the real
//! CLI binary against the mock adapter, one isolated state root
//! per test. Remote runs WSS on loopback in a scratch home; the
//! sandbox runs the real Linux namespace tier; leases are exercised
//! through the CLI and through dispatch enforcement.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-p5-{}-{tag}", std::process::id()))
}

fn run(home: &std::path::Path, args: &[&str]) -> (Value, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", home)
        .env("LUNA_DESKTOP_MOCK", "1")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .args(args)
        .output()
        .expect("run luna-desktop");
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

/// Start `remote serve` in the background; returns the child and
/// the WSS url once the active indicator appears.
fn start_remote(home: &std::path::Path) -> (Child, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", home)
        .env("LUNA_DESKTOP_MOCK", "1")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .args(["remote", "serve", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn remote serve");
    let active = home.join("remote").join("active.json");
    let mut url = String::new();
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&active)
            && let Ok(value) = serde_json::from_str::<Value>(&text)
            && let Some(found) = value.get("url").and_then(|v| v.as_str())
        {
            url = found.to_string();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!url.is_empty(), "remote host did not come up");
    // Drain the serve banner line so the child does not block on a
    // full stdout pipe.
    if let Some(stdout) = child.stdout.as_mut() {
        use std::io::BufRead;
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
    }
    (child, url)
}

#[test]
fn remote_wss_roundtrip_with_host_policy_and_stop() {
    let home = luna_home("remote");
    let _ = std::fs::remove_dir_all(&home);
    let (mut host, url) = start_remote(&home);
    assert!(url.starts_with("wss://127.0.0.1:"), "unexpected url {url}");
    // A plain-TCP client cannot handshake: TLS is enforced.
    let plain = {
        let (plain_host, port) = url
            .trim_start_matches("wss://")
            .split_once(':')
            .expect("url host:port");
        let _ = plain_host;
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).expect("tcp connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .expect("write probe");
        let mut buf = [0u8; 64];
        let read = stream.read(&mut buf).unwrap_or(0);
        !buf[..read].starts_with(b"HTTP/1.1 101")
    };
    assert!(plain, "plain HTTP was answered — TLS is not enforced");
    // The active indicator is visible, and `status` reports it.
    let (status, code) = run(&home, &["status"]);
    assert_eq!(code, 0, "status failed: {status}");
    assert_eq!(
        status["data"]["remote_active"],
        json!(true),
        "status does not show the active remote session"
    );
    // A snapshot over remote returns the mock tree.
    let (snap, code) = run(
        &home,
        &["remote", "connect", &url, "snapshot", "--app", "FixtureApp"],
    );
    assert_eq!(code, 0, "remote snapshot failed: {snap}");
    assert_eq!(snap["ok"], json!(true));
    assert_eq!(snap["data"]["windows"][0]["app"], json!("FixtureApp"));
    // Host-side policy is enforced: deny the app, the remote click
    // is POLICY_DENIED on the host.
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(
        home.join("policy.toml"),
        "version = 1\n\n[deny]\napps = [\"FixtureApp\"]\n",
    )
    .expect("write policy");
    let (denied, code) = run(
        &home,
        &["remote", "connect", &url, "snapshot", "--app", "FixtureApp"],
    );
    assert_eq!(code, 1, "denied remote call succeeded: {denied}");
    assert_eq!(err_code(&denied), Some("POLICY_DENIED"));
    // Host-side stop ends the session.
    let (stopped, code) = run(&home, &["remote", "stop"]);
    assert_eq!(code, 0, "remote stop failed: {stopped}");
    assert_eq!(stopped["data"]["stopped"], json!(true));
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !home.join("remote").join("active.json").exists(),
        "active indicator survived remote stop"
    );
    let _ = host.wait();
    let _ = std::fs::remove_dir_all(&home);
}

/// Run `sandbox exec`, fetching a pending approval first when the
/// policy asks for one (approvals are single-use).
fn exec_sandbox(home: &std::path::Path, id: &str, command: &str) -> Value {
    let (first, code) = run(home, &["sandbox", "exec", id, command]);
    if code == 0 {
        return first;
    }
    assert_eq!(
        err_code(&first),
        Some("POLICY_DENIED"),
        "unexpected sandbox exec failure: {first}"
    );
    let approval = first["error"]["details"]["approval_id"]
        .as_str()
        .expect("approval id")
        .to_string();
    let (second, code) = run(
        home,
        &["sandbox", "exec", id, command, "--approval-id", &approval],
    );
    assert_eq!(code, 0, "sandbox exec with approval failed: {second}");
    second
}

#[test]
fn sandbox_linux_tier_create_start_exec_status_reset_rm() {
    let home = luna_home("sandbox");
    let _ = std::fs::remove_dir_all(&home);
    let (install, code) = run(&home, &["sandbox", "install"]);
    assert_eq!(code, 0, "sandbox install failed: {install}");
    let providers = install["data"]["providers"].as_array().expect("providers");
    let linux = providers
        .iter()
        .find(|p| p["provider"] == json!("linux-namespace"))
        .expect("linux tier");
    assert_eq!(
        linux["available"],
        json!(true),
        "linux tier unavailable: {linux}"
    );
    assert_eq!(linux["network_isolated"], json!(true));
    // Windows / macOS report honestly that they cannot run here.
    for name in ["windows-sandbox", "macos-vm"] {
        let entry = providers
            .iter()
            .find(|p| p["provider"] == json!(name))
            .unwrap_or_else(|| panic!("{name} missing"));
        assert_eq!(
            entry["available"],
            json!(false),
            "{name} claims availability here"
        );
        assert_eq!(entry["network_isolated"], json!(false));
    }
    let (created, code) = run(&home, &["sandbox", "create"]);
    assert_eq!(code, 0, "sandbox create failed: {created}");
    assert_eq!(created["data"]["provider"], json!("linux-namespace"));
    let id = created["data"]["id"]
        .as_str()
        .expect("sandbox id")
        .to_string();
    let (started, code) = run(&home, &["sandbox", "start", &id]);
    assert_eq!(code, 0, "sandbox start failed: {started}");
    // exec is high-risk: it needs an approval first.
    let (denied, code) = run(&home, &["sandbox", "exec", &id, "id -u"]);
    assert_eq!(code, 1, "sandbox exec without approval succeeded");
    assert_eq!(err_code(&denied), Some("POLICY_DENIED"));
    assert_eq!(
        denied["error"]["details"]["approval_required"],
        json!(true),
        "no approval offered: {denied}"
    );
    // Inside the namespace: uid 0, only loopback, no host eth0.
    let execed = exec_sandbox(&home, &id, "id -u; cat /proc/net/dev");
    let stdout = execed["data"]["stdout"].as_str().unwrap_or("");
    assert!(stdout.starts_with("0\n"), "guest is not root: {stdout}");
    assert!(stdout.contains("lo:"), "no loopback in guest: {stdout}");
    assert!(!stdout.contains("eth0"), "host interface visible: {stdout}");
    // A file written in the sandbox disappears on reset.
    let execed = exec_sandbox(&home, &id, "echo hi > marker.txt; cat marker.txt");
    assert!(
        execed["data"]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("hi")
    );
    let (reset, code) = run(&home, &["sandbox", "reset", &id]);
    assert_eq!(code, 0, "sandbox reset failed: {reset}");
    let (started, code) = run(&home, &["sandbox", "start", &id]);
    assert_eq!(code, 0, "sandbox restart failed: {started}");
    let execed = exec_sandbox(
        &home,
        &id,
        "test -f marker.txt && echo PRESENT || echo GONE",
    );
    assert!(
        execed["data"]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("GONE"),
        "reset did not wipe the sandbox: {execed}"
    );
    let (status, code) = run(&home, &["sandbox", "status", &id]);
    assert_eq!(code, 0, "sandbox status failed: {status}");
    assert_eq!(
        status["data"]["sandbox"]["provider"],
        json!("linux-namespace")
    );
    let (removed, code) = run(&home, &["sandbox", "rm", &id]);
    assert_eq!(code, 0, "sandbox rm failed: {removed}");
    let (listed, _) = run(&home, &["sandbox", "list"]);
    assert_eq!(listed["data"]["count"], json!(0));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn two_agents_one_lease_conflict() {
    let home = luna_home("leases");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"]);
    assert_eq!(code, 0, "snapshot failed: {snap}");
    let id = snap["data"]["snapshot_id"].as_str().expect("snapshot id");
    let reference = format!("@{id}:e1");
    // Agent A takes the window.
    let (acquired, code) = run(
        &home,
        &[
            "lease",
            "acquire",
            "--window",
            "FixtureApp — Main",
            "--agent-id",
            "agent-a",
        ],
    );
    assert_eq!(code, 0, "lease acquire failed: {acquired}");
    // Agent B cannot act on the window: a clear conflict error
    // naming the holder.
    let (refused, code) = run(&home, &["--agent-id", "agent-b", "click", &reference]);
    assert_eq!(code, 1, "conflicting click succeeded: {refused}");
    assert_eq!(err_code(&refused), Some("ACTION_FAILED"));
    assert_eq!(
        refused["error"]["details"]["lease_conflict"],
        json!(true),
        "no lease_conflict flag: {refused}"
    );
    assert_eq!(
        refused["error"]["details"]["lease_holder"],
        json!("agent-a"),
        "holder not named: {refused}"
    );
    // Agent A can still act.
    let (clicked, code) = run(&home, &["--agent-id", "agent-a", "click", &reference]);
    assert_eq!(code, 0, "lease holder click failed: {clicked}");
    // After release, agent B can act.
    let (released, code) = run(
        &home,
        &[
            "lease",
            "release",
            "--window",
            "FixtureApp — Main",
            "--agent-id",
            "agent-a",
        ],
    );
    assert_eq!(code, 0, "lease release failed: {released}");
    let (clicked, code) = run(&home, &["--agent-id", "agent-b", "click", &reference]);
    assert_eq!(code, 0, "click after release failed: {clicked}");
    let _ = std::fs::remove_dir_all(&home);
}
