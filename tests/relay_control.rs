//! Luna Relay (R3) integration tests: viewer pointing, timed
//! control, hand-back / take-over, high-risk approval, policy
//! refusal, and password masking — over a real WSS relay against
//! the real test desktop, with the mock adapter for the Luna side
//! (the real Linux adapter fails closed with PERM_DENIED here, so
//! ref actions are proven through the mock, and coordinate input
//! through the relay's own XTest driver in the live e2e, not here).
//!
//! The live tests are gated on the R0 test desktop (X socket
//! /tmp/.X11-unix/X0) and ffmpeg, like tests/relay.rs: without
//! them there is nothing to capture, and the test reports a skip
//! instead of a false pass or fail.

use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

#[path = "support/mod.rs"]
mod support;
use support::RelayServerGuard;

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-relay-r3-{}-{tag}", std::process::id()))
}

/// Run one CLI command to completion; returns (envelope, code).
fn run(home: &std::path::Path, args: &[&str], extra_env: &[(&str, &str)]) -> (Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.env_remove("DISPLAY");
    cmd.env_remove("WAYLAND_DISPLAY");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd.args(args);
    let output = cmd.output().expect("run luna-desktop");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| panic!("CLI output was not a JSON envelope: {stdout}"));
    (value, output.status.code().unwrap_or(-1))
}

fn live_desktop_ready() -> bool {
    if !std::path::Path::new("/tmp/.X11-unix/X0").exists() {
        eprintln!("SKIP: no X socket /tmp/.X11-unix/X0 — the R0 test desktop is not running");
        return false;
    }
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output();
    match out {
        Ok(out) if String::from_utf8_lossy(&out.stdout).contains("libx264") => true,
        _ => {
            eprintln!("SKIP: ffmpeg with libx264 is not installed");
            false
        }
    }
}

fn read_active(home: &std::path::Path) -> Option<Value> {
    let text = std::fs::read_to_string(home.join("relay").join("active.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// WSS client trusting exactly the relay's self-signed cert.
fn wss_connect(
    home: &std::path::Path,
    port: u16,
) -> tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, TcpStream>> {
    luna_desktop_remote::install_crypto_provider();
    let (cert_pem, _) =
        luna_desktop_remote::ensure_cert(home).expect("relay cert must exist by now");
    let certs = luna_desktop_remote::cert::parse_certs(&cert_pem).expect("parse relay cert");
    let mut roots = rustls::RootCertStore::empty();
    for cert in certs {
        roots.add(cert).expect("trust relay cert");
    }
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name: rustls::pki_types::ServerName<'static> =
        "127.0.0.1".try_into().expect("server name");
    let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to relay wss");
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .expect("set timeout");
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name).expect("TLS start");
    let tls = rustls::StreamOwned::new(conn, stream);
    let (ws, _) =
        tungstenite::client(format!("wss://127.0.0.1:{port}"), tls).expect("WebSocket handshake");
    ws
}

fn read_pairing_code(home: &std::path::Path) -> String {
    let text = std::fs::read_to_string(home.join("relay").join("pairing.json"))
        .expect("pairing.json must exist once the relay started");
    let value: Value = serde_json::from_str(&text).expect("pairing.json must parse");
    value
        .get("code")
        .and_then(|v| v.as_str())
        .expect("pairing.json must carry a code")
        .to_string()
}

type Ws = tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>;

/// Read text messages until one contains `needle` (or the
/// deadline passes). Binary messages are ignored here.
fn read_until(ws: &mut Ws, needle: &str, secs: u64) -> Option<String> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        match ws.read() {
            Ok(message) => {
                if message.is_text() {
                    let text = message.to_text().unwrap_or("").to_string();
                    if text.contains(needle) {
                        return Some(text);
                    }
                }
            }
            Err(tungstenite::Error::Io(ref err))
                if err.kind() == std::io::ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    None
}

/// Send one JSON text message and wait for a reply containing
/// `needle`. Returns the reply text.
fn send_and_wait(ws: &mut Ws, msg: Value, needle: &str, secs: u64) -> Option<String> {
    ws.send(tungstenite::Message::Text(msg.to_string().into()))
        .expect("send message");
    read_until(ws, needle, secs)
}

/// Pair with the host code, then watch with the issued token.
/// Returns the watch token.
fn pair_and_watch(ws: &mut Ws, home: &std::path::Path, device: &str) -> String {
    let code = read_pairing_code(home);
    ws.send(tungstenite::Message::Text(
        serde_json::json!({"command": "relay.pair", "code": code, "device_id": device})
            .to_string()
            .into(),
    ))
    .expect("send relay.pair");
    let paired = read_until(ws, "\"paired\":true", 5).expect("server must confirm relay.pair");
    let token = serde_json::from_str::<Value>(&paired)
        .expect("paired reply parses")
        .get("data")
        .and_then(|d| d.get("token"))
        .and_then(|v| v.as_str())
        .expect("paired reply must carry a token")
        .to_string();
    ws.send(tungstenite::Message::Text(
        serde_json::json!({"command": "relay.watch", "token": token})
            .to_string()
            .into(),
    ))
    .expect("send relay.watch");
    read_until(ws, "\"watching\":true", 5).expect("server must confirm relay.watch");
    token
}

/// Spawn a relay server for a fresh home (mock adapter, so the
/// Luna side of control is the mock tree); returns the guard that
/// owns the server child. R4: the guard's Drop is the teardown —
/// the old `stop_server` only ran at the end of a passing test,
/// which is how servers were left running after failed runs.
fn start_server(home: &std::path::Path) -> RelayServerGuard {
    let server: Child = Command::new(env!("CARGO_BIN_EXE_luna-desktop"))
        .env("LUNA_DESKTOP_HOME", home)
        .env("DISPLAY", ":0")
        .env("LUNA_DESKTOP_MOCK", "1")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .args(["relay", "start", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn relay start");
    let mut guard = RelayServerGuard::new(server, home.to_path_buf(), 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let active = loop {
        if let Some(active) = read_active(home) {
            break active;
        }
        if Instant::now() > deadline {
            drop(guard);
            panic!("relay start did not write its active indicator within 15 s");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let port = active
        .get("port")
        .and_then(|v| v.as_u64())
        .expect("active indicator must carry a port") as u16;
    guard.set_port(port);
    guard
}

fn audit_log(home: &std::path::Path) -> String {
    std::fs::read_to_string(home.join("audit.log")).unwrap_or_default()
}

fn grant(home: &std::path::Path, device: &str, secs: u64, window: Option<&str>) {
    let mut args: Vec<&str> = vec!["relay", "grant", "--device", device];
    let secs_text;
    if secs > 0 {
        secs_text = secs.to_string();
        args.push("--secs");
        args.push(&secs_text);
    }
    if let Some(window) = window {
        args.push("--window");
        args.push(window);
    }
    let (granted, code) = run(home, &args, &[]);
    assert_eq!(code, 0, "relay grant failed: {granted}");
    assert_eq!(
        granted
            .get("data")
            .and_then(|d| d.get("granted"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "relay grant must report granted: {granted}"
    );
}

/// Snapshot the mock FixtureApp via the CLI and return the ref
/// text for the element named `name` (e.g. "Submit" -> "@s…:e1").
fn ref_for(home: &std::path::Path, name: &str) -> String {
    let (snap, code) = run(
        home,
        &["snapshot", "--app", "FixtureApp", "-i"],
        &[("LUNA_DESKTOP_MOCK", "1")],
    );
    assert_eq!(code, 0, "mock snapshot failed: {snap}");
    let data = snap.get("data").expect("snapshot data");
    let snapshot_id = data
        .get("snapshot_id")
        .and_then(|v| v.as_str())
        .expect("snapshot_id");
    let groups = data
        .get("groups")
        .and_then(|v| v.as_array())
        .expect("groups");
    for group in groups {
        let elements = group
            .get("elements")
            .and_then(|v| v.as_array())
            .expect("group elements");
        for element in elements {
            if element.get("name").and_then(|v| v.as_str()) == Some(name) {
                let number = element
                    .get("ref")
                    .and_then(|v| v.as_str())
                    .expect("ref number");
                return format!("@{snapshot_id}:{number}");
            }
        }
    }
    panic!("no ref for element {name} in snapshot: {snap}");
}

fn write_policy(home: &std::path::Path, text: &str) {
    std::fs::create_dir_all(home).expect("create home");
    std::fs::write(home.join("policy.toml"), text).expect("write policy");
}

const MOCK: [(&str, &str); 1] = [("LUNA_DESKTOP_MOCK", "1")];

#[test]
fn viewer_control_without_a_grant_is_refused() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("nogrant");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-no-grant");
    // No grant exists for this device: taking control is refused.
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "no live control grant",
        5,
    );
    assert!(
        refused.is_some(),
        "control-take without a grant must be refused"
    );
    // And a control action without a session is refused too.
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "mouse-click", "x": 100, "y": 100}),
        "no live control session",
        5,
    );
    assert!(
        refused.is_some(),
        "control without a session must be refused"
    );
    // A raw Luna command over the relay socket is refused: the
    // R2 side door is closed in R3.
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "click", "args": ["@x:e1"]}),
        "relay.* commands",
        5,
    );
    assert!(
        refused.is_some(),
        "raw Luna commands over the relay socket must be refused"
    );
    assert!(audit_log(&home).contains("control-refused"));
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn viewer_point_works_without_a_control_grant_and_is_broadcast() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("point");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-pointer");
    let reply = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.point", "token": token, "x": 640, "y": 360, "label": "look here"}),
        "\"pointed\":true",
        5,
    );
    assert!(
        reply.is_some(),
        "point must be accepted for a paired watcher"
    );
    // The point is on disk (shared state, not just a reply).
    let point: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("relay").join("point.json")).expect("point.json"),
    )
    .expect("point.json parses");
    assert_eq!(point["x"], 640);
    assert_eq!(point["device"], "e2e-pointer");
    // And the stream broadcasts it to watchers within ~1 s.
    let broadcast = read_until(&mut ws, "\"type\":\"relay.point\"", 5);
    assert!(
        broadcast.is_some(),
        "the stream must broadcast the point: {broadcast:?}"
    );
    assert!(broadcast.unwrap().contains("\"x\":640"));
    assert!(audit_log(&home).contains("point"));
    // An out-of-range point is refused, not silently clamped.
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.point", "token": token, "x": -5, "y": 10}),
        "outside the desktop",
        5,
    );
    assert!(refused.is_some(), "an out-of-range point must be refused");
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn control_take_click_handback_with_mock() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("takeback");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-viewer");
    let submit = ref_for(&home, "Submit");
    grant(&home, "e2e-viewer", 300, Some("FixtureApp — Main"));
    let taken = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "\"control\":true",
        5,
    );
    assert!(
        taken.is_some(),
        "control-take with a live grant must succeed"
    );
    // Luna is paused while the viewer holds control, and the
    // lease is visible under the viewer's agent id.
    let pause: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("relay").join("pause.json")).expect("pause.json"),
    )
    .expect("pause.json parses");
    assert_eq!(pause["paused"], true);
    assert_eq!(pause["by"], "viewer:e2e-viewer");
    let leases: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("leases.json")).expect("leases.json"),
    )
    .expect("leases.json parses");
    assert!(
        leases
            .as_array()
            .map(|arr| {
                arr.iter().any(|l| {
                    l["agent_id"] == "viewer:e2e-viewer" && l["window"] == "FixtureApp — Main"
                })
            })
            .unwrap_or(false),
        "the viewer must visibly hold the lease: {leases}"
    );
    // Luna's own click is refused while paused; the viewer's is not.
    let (luna_click, luna_code) = run(&home, &["click", &submit], &MOCK);
    assert_eq!(
        luna_code, 1,
        "Luna must be refused while the viewer holds control: {luna_click}"
    );
    assert!(
        luna_click.to_string().contains("paused"),
        "Luna's refusal must name the pause: {luna_click}"
    );
    let clicked = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "click", "ref": submit}),
        "delivered_verified",
        5,
    );
    assert!(
        clicked.is_some(),
        "the holder's click must run: {clicked:?}"
    );
    let (got, _) = run(&home, &["get", &submit], &MOCK);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "Submit must be activated by the viewer's click: {got}"
    );
    // Hand back: Luna resumes, and control after hand-back is refused.
    let back = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-handback", "token": token}),
        "\"handed_back\":true",
        5,
    );
    assert!(back.is_some(), "hand-back must succeed");
    let pause: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("relay").join("pause.json")).expect("pause.json"),
    )
    .expect("pause.json parses");
    assert_eq!(pause["paused"], false, "hand-back must clear the pause");
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "click", "ref": submit}),
        "no live control session",
        5,
    );
    assert!(refused.is_some(), "control after hand-back must be refused");
    // Luna can act again after hand-back (resumes where it stopped).
    let subscribe = ref_for(&home, "Subscribe");
    let (luna_click, luna_code) = run(&home, &["click", &subscribe], &MOCK);
    assert_eq!(
        luna_code, 0,
        "Luna must act again after hand-back: {luna_click}"
    );
    let log = audit_log(&home);
    assert!(
        log.contains("control-taken"),
        "audit must record the take: {log}"
    );
    assert!(
        log.contains("control-action"),
        "audit must record the action"
    );
    assert!(
        log.contains("control-handed-back"),
        "audit must record the hand-back"
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn expired_grant_cannot_take_control() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("expiredgrant");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-short");
    grant(&home, "e2e-short", 1, None);
    std::thread::sleep(Duration::from_secs(2));
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "no live control grant",
        5,
    );
    assert!(
        refused.is_some(),
        "an expired grant must not allow control-take"
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn host_takeover_ends_control_instantly() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("takeover");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-held");
    grant(&home, "e2e-held", 300, None);
    let taken = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "\"control\":true",
        5,
    );
    assert!(taken.is_some(), "control-take must succeed");
    let (over, code) = run(&home, &["relay", "takeover"], &[]);
    assert_eq!(code, 0, "relay takeover failed: {over}");
    assert_eq!(
        over.get("data")
            .and_then(|d| d.get("taken_over"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "takeover must report taken_over: {over}"
    );
    assert_eq!(
        over.get("data")
            .and_then(|d| d.get("previous_holder_device"))
            .and_then(|v| v.as_str()),
        Some("e2e-held"),
        "takeover must name the previous holder: {over}"
    );
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "mouse-click", "x": 10, "y": 10}),
        "no live control session",
        5,
    );
    assert!(
        refused.is_some(),
        "control after a host take-over must be refused"
    );
    assert!(audit_log(&home).contains("control-taken-over"));
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn policy_blocked_viewer_action_is_refused() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("policyblocked");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-blocked");
    let submit = ref_for(&home, "Submit");
    write_policy(&home, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    grant(&home, "e2e-blocked", 300, Some("FixtureApp — Main"));
    let taken = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "\"control\":true",
        5,
    );
    assert!(
        taken.is_some(),
        "take must succeed even when the app is denied (policy is checked per action)"
    );
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "click", "ref": submit}),
        "POLICY_DENIED",
        5,
    );
    assert!(
        refused.is_some(),
        "a policy-blocked viewer action must be refused: {refused:?}"
    );
    assert!(refused.unwrap().contains("FixtureApp"));
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn high_risk_viewer_action_needs_approval() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("highrisk");
    let _ = std::fs::remove_dir_all(&home);
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let token = pair_and_watch(&mut ws, &home, "e2e-highrisk");
    grant(&home, "e2e-highrisk", 300, None);
    let taken = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control-take", "token": token}),
        "\"control\":true",
        5,
    );
    assert!(taken.is_some(), "control-take must succeed");
    // High-risk without an approval: refused, with a pending
    // approval id — and the clipboard is untouched.
    let refused = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "clipboard-set", "text": "viewer-secret"}),
        "POLICY_DENIED",
        5,
    )
    .expect("high-risk action without approval must be refused");
    let refused_value: Value = serde_json::from_str(&refused).expect("refusal parses");
    let approval_id = refused_value
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.get("approval_id"))
        .and_then(|v| v.as_str())
        .expect("refusal must carry a pending approval id")
        .to_string();
    assert_eq!(
        refused_value
            .get("error")
            .and_then(|e| e.get("details"))
            .and_then(|d| d.get("approval_required"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "refusal must flag approval_required: {refused}"
    );
    let (got, _) = run(&home, &["clipboard-get"], &MOCK);
    assert_ne!(
        got.get("data")
            .and_then(|d| d.get("text"))
            .and_then(|v| v.as_str()),
        Some("viewer-secret"),
        "the clipboard must not have been written without approval: {got}"
    );
    // Same action with the approval id: allowed.
    let allowed = send_and_wait(
        &mut ws,
        serde_json::json!({"command": "relay.control", "token": token, "action": "clipboard-set", "text": "viewer-approved", "approval_id": approval_id}),
        "\"delivery\"",
        5,
    );
    assert!(
        allowed.is_some(),
        "the approved high-risk action must run: {allowed:?}"
    );
    let (got, _) = run(&home, &["clipboard-get"], &MOCK);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("text"))
            .and_then(|v| v.as_str()),
        Some("viewer-approved"),
        "the clipboard must hold the approved value: {got}"
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn masking_reports_the_password_field_from_a_mock_snapshot() {
    if !live_desktop_ready() {
        return;
    }
    let home = luna_home("masking");
    let _ = std::fs::remove_dir_all(&home);
    let fixture = std::env::current_dir()
        .expect("cwd")
        .join("fixtures")
        .join("fixture-app-password.json");
    // The snapshot is taken by the CLI with the password fixture
    // (stored in the shared home); the stream reads that stored
    // snapshot file, so the server itself needs no fixture env.
    let (snap, code) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "-i"],
        &[
            ("LUNA_DESKTOP_MOCK", "1"),
            (
                "LUNA_DESKTOP_MOCK_FIXTURE",
                fixture.to_str().expect("fixture path"),
            ),
        ],
    );
    assert_eq!(code, 0, "mock snapshot failed: {snap}");
    let guard = start_server(&home);
    let port = guard.port();
    let mut ws = wss_connect(&home, port);
    let _token = pair_and_watch(&mut ws, &home, "e2e-mask");
    // The stream's sync thread emits relay.mask within ~1 s of
    // the snapshot existing; wait for the tree_available one.
    let mask = read_until(&mut ws, "\"tree_available\":true", 10);
    assert!(
        mask.is_some(),
        "the stream must send a mask message once a snapshot exists"
    );
    let mask = mask.unwrap();
    assert!(
        mask.contains("\"type\":\"relay.mask\""),
        "mask message type: {mask}"
    );
    assert!(
        mask.contains("\"x\":120"),
        "mask must cover the Password field at x=120: {mask}"
    );
    assert!(
        mask.contains("\"y\":300"),
        "mask must cover the Password field at y=300: {mask}"
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&home);
}
