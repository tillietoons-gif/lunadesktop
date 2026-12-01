//! `luna-desktop remote ...` — basic remote mode (N5).
//!
//! - `remote serve [--port N]`: WSS host on 127.0.0.1, foreground.
//!   Generates a self-signed cert on first run, writes the active
//!   indicator, and dispatches every request through the same
//!   policy choke point as the CLI (delegating to the local daemon
//!   when it is running, so sessions and held input work).
//! - `remote connect <wss://host:port> <command> [args...]`: one
//!   command over WSS, same envelope back. The host certificate
//!   must be trusted explicitly (`--trust-cert <path>`, or the
//!   cert in the same state root for localhost).
//! - `remote stop`: host-side stop (kills the host pid).
//! - `remote status`: active / stale / absent indicator.
//!
//! Live screen relay is NOT part of this phase.

use std::sync::Arc;

use luna_desktop_core::dispatch::{self, Context};
use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;
use serde_json::{Value, json};

/// Run a `remote` subcommand. Returns the process exit code.
pub fn command(
    root: &std::path::Path,
    raw: &[String],
    session_id: Option<String>,
    agent_id: Option<String>,
    headed: bool,
) -> i32 {
    let sub = raw.first().map(String::as_str).unwrap_or("status");
    match sub {
        "serve" => serve(root, &raw[1..]),
        "connect" => connect(root, &raw[1..], session_id, agent_id, headed),
        "stop" => stop(root),
        "status" => status(root),
        other => {
            let err = LunaError::invalid_args(format!(
                "unknown remote subcommand '{other}' (serve, connect, stop, status)"
            ));
            println!("{}", Envelope::err("remote", &err).to_json());
            2
        }
    }
}

/// `remote serve [--port N]`: foreground WSS host.
fn serve(root: &std::path::Path, raw: &[String]) -> i32 {
    let mut port: u16 = 0;
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == "--port" && i + 1 < raw.len() {
            match raw[i + 1].parse::<u16>() {
                Ok(value) => port = value,
                Err(_) => {
                    let err = LunaError::invalid_args("--port needs a number");
                    println!("{}", Envelope::err("remote", &err).to_json());
                    return 2;
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    let root = root.to_path_buf();
    let handler_root = root.clone();
    let handler =
        Arc::new(move |request: &Value| -> Envelope { remote_dispatch(&handler_root, request) });
    match luna_desktop_remote::serve(&root, port, handler) {
        Ok(()) => 0,
        Err(err) => {
            println!("{}", Envelope::err("remote", &err).to_json());
            1
        }
    }
}

/// Dispatch one remote request: delegate to the local daemon when
/// it is running, else run it statelessly through the same
/// `core::dispatch` choke point (host policy enforced either way).
/// Shared with `relay_cli`: a relay session answers the same JSON
/// commands over the same connection as `remote serve`.
pub(crate) fn remote_dispatch(root: &std::path::Path, request: &Value) -> Envelope {
    let command = request
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if command.is_empty() {
        return Envelope::err(
            "remote",
            &LunaError::invalid_args("remote request needs a command"),
        );
    }
    if luna_desktop_daemon::client::daemon_running(root) {
        return match luna_desktop_daemon::client::send_request(root, request) {
            Ok(envelope) => envelope,
            Err(err) => Envelope::err(&command, &err),
        };
    }
    let args: Vec<String> = request
        .get("args")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mock = std::env::var("LUNA_DESKTOP_MOCK")
        .map(|v| v == "1")
        .unwrap_or(false);
    let headed = request
        .get("headed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let session_id = request
        .get("session")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let agent_id = request
        .get("agent_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let approval_id = request
        .get("approval_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let dry_run = request
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mock_adapter = MockAdapter::new_with_root(root);
    let linux_adapter = luna_desktop_linux::LinuxAdapter::new();
    let macos_adapter = luna_desktop_macos::MacosAdapter::new();
    let windows_adapter = luna_desktop_windows::WindowsAdapter::new();
    let adapter: &dyn luna_desktop_core::PlatformAdapter = if mock {
        &mock_adapter
    } else if cfg!(target_os = "macos") {
        &macos_adapter
    } else if cfg!(target_os = "windows") {
        &windows_adapter
    } else {
        &linux_adapter
    };
    let read_only = session_id
        .as_deref()
        .and_then(|id| luna_desktop_core::session::load_session(root, id).ok())
        .map(|manifest| manifest.read_only)
        .unwrap_or(false);
    let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load_for(
        root,
        session_id.as_deref(),
        read_only,
    ));
    let ctx = Context {
        adapter,
        root: root.to_path_buf(),
        policy: if headed {
            InteractionPolicy::headed()
        } else {
            InteractionPolicy::headless()
        },
        session_id,
        mock,
        daemon_mode: false,
        engine,
        dry_run,
        approval_id,
        approver: None,
        agent_id,
    };
    let (envelope, _code) = dispatch::dispatch(&ctx, &command, &args);
    envelope
}

/// `remote connect <url> [--trust-cert <path>] <command> [args...]`.
fn connect(
    root: &std::path::Path,
    raw: &[String],
    session_id: Option<String>,
    agent_id: Option<String>,
    headed: bool,
) -> i32 {
    let url = match raw.first() {
        Some(url) => url.clone(),
        None => {
            let err = LunaError::invalid_args("remote connect needs a wss:// URL");
            println!("{}", Envelope::err("remote", &err).to_json());
            return 2;
        }
    };
    let mut trust_cert: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 1;
    while i < raw.len() {
        if raw[i] == "--trust-cert" && i + 1 < raw.len() {
            trust_cert = Some(raw[i + 1].clone());
            i += 2;
        } else {
            rest.push(raw[i].clone());
            i += 1;
        }
    }
    if rest.is_empty() {
        let err = LunaError::invalid_args("remote connect needs a command to run");
        println!("{}", Envelope::err("remote", &err).to_json());
        return 2;
    }
    let command = rest[0].clone();
    let args: Vec<String> = rest[1..].to_vec();
    let trust_pem = match trust_cert {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                let err =
                    LunaError::invalid_args(format!("cannot read --trust-cert '{path}': {e}"));
                println!("{}", Envelope::err("remote", &err).to_json());
                return 2;
            }
        },
        None => {
            let (cert_path, _) = luna_desktop_remote::cert_paths(root);
            match std::fs::read_to_string(&cert_path) {
                Ok(text) => text,
                Err(_) => {
                    let err = LunaError::invalid_args(format!(
                        "no host certificate to trust: copy the host's {} and pass --trust-cert <path>",
                        cert_path.display()
                    ));
                    println!("{}", Envelope::err("remote", &err).to_json());
                    return 2;
                }
            }
        }
    };
    let mock = std::env::var("LUNA_DESKTOP_MOCK")
        .map(|v| v == "1")
        .unwrap_or(false);
    let mut request = json!({
        "command": command,
        "args": args,
        "session": session_id,
        "agent_id": agent_id,
        "headed": headed,
        "mock": mock,
    });
    if let Ok(id) = std::env::var("LUNA_DESKTOP_APPROVAL_ID") {
        request["approval_id"] = json!(id);
    }
    match luna_desktop_remote::connect_once(&url, &trust_pem, &request) {
        Ok(envelope) => {
            let code = if envelope.ok {
                0
            } else if envelope.error.as_ref().map(|e| e.code.as_str()) == Some("INVALID_ARGS") {
                2
            } else {
                1
            };
            println!("{}", envelope.to_json());
            code
        }
        Err(err) => {
            println!("{}", Envelope::err("remote", &err).to_json());
            1
        }
    }
}

/// `remote stop`: host-side stop — kill the host pid and clear the
/// active indicator.
fn stop(root: &std::path::Path) -> i32 {
    let path = luna_desktop_remote::active_path(root);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => {
            println!(
                "{}",
                Envelope::ok("remote", json!({"active": false, "stopped": false, "note": "no remote host is running for this state root"}))
                    .to_json()
            );
            return 0;
        }
    };
    let value: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    let pid = value.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if pid > 0 {
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .output();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let _ = std::fs::remove_file(&path);
    luna_desktop_remote::server::log_line(root, "remote host stopped from the host");
    println!(
        "{}",
        Envelope::ok(
            "remote",
            json!({"active": false, "stopped": true, "pid": pid, "url": url})
        )
        .to_json()
    );
    0
}

/// `remote status`: active / stale / absent.
fn status(root: &std::path::Path) -> i32 {
    let path = luna_desktop_remote::active_path(root);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => {
            println!(
                "{}",
                Envelope::ok("remote", json!({"active": false, "transport": "wss"})).to_json()
            );
            return 0;
        }
    };
    let mut value: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    let pid = value.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
    #[cfg(unix)]
    let alive = pid > 0 && std::path::Path::new(&format!("/proc/{pid}")).exists();
    #[cfg(not(unix))]
    let alive = pid > 0;
    value["alive"] = json!(alive);
    if !alive {
        value["active"] = json!(false);
        value["note"] = json!("stale active indicator: the host process is gone");
    }
    println!("{}", Envelope::ok("remote", value).to_json());
    0
}
