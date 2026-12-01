//! `daemon` and `task` CLI commands, moved out of `main.rs` in
//! the Phase 6 cleanup pass: the daemon lifecycle commands and
//! the built-in task loop runner.

use luna_desktop_core::error::LunaError;
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;

/// `luna-desktop daemon start|stop|status`.
pub(crate) fn daemon_command(root: &std::path::Path, raw: &[String]) -> i32 {
    use luna_desktop_core::error::Envelope;
    let sub = raw.first().map(String::as_str).unwrap_or("status");
    match sub {
        "start" => {
            if luna_desktop_daemon::client::daemon_running(root) {
                let pid = read_daemon_pid(root);
                println!(
                    "{}",
                    Envelope::ok(
                        "daemon",
                        serde_json::json!({"running": true, "already": true, "pid": pid, "socket": luna_desktop_daemon::client::socket_path(root).to_string_lossy()})
                    )
                    .to_json()
                );
                return 0;
            }
            let exe = match std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("luna-desktop-daemon")))
            {
                Some(path) if path.exists() => path,
                _ => {
                    let err = LunaError::internal(
                        "luna-desktop-daemon binary was not found next to luna-desktop",
                    );
                    println!("{}", Envelope::err("daemon", &err).to_json());
                    return 1;
                }
            };
            let log_path = root.join("daemon").join("daemon.log");
            let _ = std::fs::create_dir_all(log_path.parent().unwrap_or(root));
            let log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .ok();
            let mut spawn = std::process::Command::new(&exe);
            spawn.stdin(std::process::Stdio::null());
            if let Some(file) = &log {
                if let Ok(stdout) = file.try_clone() {
                    spawn.stdout(stdout);
                }
                if let Ok(stderr) = file.try_clone() {
                    spawn.stderr(stderr);
                }
            }
            match spawn.spawn() {
                Ok(_) => {}
                Err(e) => {
                    let err = LunaError::internal(format!("cannot start luna-desktop-daemon: {e}"));
                    println!("{}", Envelope::err("daemon", &err).to_json());
                    return 1;
                }
            }
            for _ in 0..100 {
                if luna_desktop_daemon::client::daemon_running(root) {
                    let pid = read_daemon_pid(root);
                    println!(
                        "{}",
                        Envelope::ok(
                            "daemon",
                            serde_json::json!({"running": true, "pid": pid, "socket": luna_desktop_daemon::client::socket_path(root).to_string_lossy()})
                        )
                        .to_json()
                    );
                    return 0;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let err = LunaError::timeout("daemon did not come up within 5s")
                .with_suggestion(format!("See {}", log_path.display()));
            println!("{}", Envelope::err("daemon", &err).to_json());
            1
        }
        "stop" => {
            if luna_desktop_daemon::client::daemon_running(root) {
                let req = serde_json::json!({"command": "daemon", "args": ["stop"]});
                match luna_desktop_daemon::client::send_request(root, &req) {
                    Ok(envelope) => {
                        println!("{}", envelope.to_json());
                        for _ in 0..40 {
                            if !luna_desktop_daemon::client::daemon_running(root) {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        return if envelope.ok { 0 } else { 1 };
                    }
                    Err(err) => {
                        println!("{}", Envelope::err("daemon", &err).to_json());
                        return 1;
                    }
                }
            }
            // No live daemon: clean up stale socket/pid files, if any.
            let socket = luna_desktop_daemon::client::socket_path(root);
            let pid_file = luna_desktop_daemon::state::pid_path(root);
            let stale = socket.exists() || pid_file.exists();
            let _ = std::fs::remove_file(&socket);
            let _ = std::fs::remove_file(&pid_file);
            println!(
                "{}",
                Envelope::ok(
                    "daemon",
                    serde_json::json!({"running": false, "stopped": false, "stale_cleaned": stale})
                )
                .to_json()
            );
            0
        }
        "status" => {
            if luna_desktop_daemon::client::daemon_running(root) {
                let req = serde_json::json!({"command": "daemon", "args": ["status"]});
                match luna_desktop_daemon::client::send_request(root, &req) {
                    Ok(envelope) => {
                        let code = if envelope.ok { 0 } else { 1 };
                        println!("{}", envelope.to_json());
                        return code;
                    }
                    Err(err) => {
                        println!("{}", Envelope::err("daemon", &err).to_json());
                        return 1;
                    }
                }
            }
            println!(
                "{}",
                Envelope::ok(
                    "daemon",
                    serde_json::json!({"running": false, "socket": luna_desktop_daemon::client::socket_path(root).to_string_lossy()})
                )
                .to_json()
            );
            0
        }
        // Read-only daemon queries forwarded to a running daemon:
        // `daemon events` (shared redacted event stream, N8),
        // `daemon metrics`, `daemon subscribe <filter>`.
        "events" | "metrics" | "subscribe" => {
            if !luna_desktop_daemon::client::daemon_running(root) {
                let err =
                    LunaError::action_not_supported("no daemon is running for this state root")
                        .with_suggestion("Start it with `luna-desktop daemon start`.");
                println!("{}", Envelope::err("daemon", &err).to_json());
                return 1;
            }
            let req = serde_json::json!({"command": "daemon", "args": raw});
            match luna_desktop_daemon::client::send_request(root, &req) {
                Ok(envelope) => {
                    let code = if envelope.ok { 0 } else { 1 };
                    println!("{}", envelope.to_json());
                    code
                }
                Err(err) => {
                    println!("{}", Envelope::err("daemon", &err).to_json());
                    1
                }
            }
        }
        other => {
            let err = LunaError::invalid_args(format!(
                "unknown daemon subcommand '{other}' (start, stop, status)"
            ));
            println!("{}", Envelope::err("daemon", &err).to_json());
            2
        }
    }
}

/// Pid recorded by the daemon, if any.
fn read_daemon_pid(root: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(luna_desktop_daemon::state::pid_path(root))
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

/// `luna-desktop task run --steps <file>`: the built-in task loop.
/// Delegates to the daemon when it is running (its persistent
/// adapter + held input); otherwise runs locally and statelessly.
pub(crate) fn task_command(
    root: &std::path::Path,
    raw: &[String],
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> i32 {
    use luna_desktop_core::error::Envelope;
    if raw.first().map(String::as_str) != Some("run") {
        let err = LunaError::invalid_args("task needs `run --steps <file>`");
        println!("{}", Envelope::err("task", &err).to_json());
        return 2;
    }
    let mut path: Option<String> = None;
    let mut i = 1;
    while i < raw.len() {
        if raw[i] == "--steps" && i + 1 < raw.len() {
            path = Some(raw[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    let Some(path) = path else {
        let err = LunaError::invalid_args("task run needs --steps <file>");
        println!("{}", Envelope::err("task", &err).to_json());
        return 2;
    };
    let abs = std::fs::canonicalize(&path).unwrap_or_else(|_| std::path::PathBuf::from(&path));
    if luna_desktop_daemon::client::daemon_running(root) {
        let req = serde_json::json!({
            "command": "task",
            "args": ["run", "--steps", abs.to_string_lossy()],
            "session": session_id,
            "headed": policy.headed,
            "mock": mock,
            "dry_run": dry_run,
        });
        return match luna_desktop_daemon::client::send_request(root, &req) {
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
                println!("{}", Envelope::err("task", &err).to_json());
                1
            }
        };
    }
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
    match luna_desktop_daemon::task::run_task_file(
        adapter,
        root,
        &abs,
        luna_desktop_daemon::task::TaskRunOptions::new(
            policy, session_id, mock, false, engine, dry_run,
        ),
    ) {
        Ok(report) => {
            let data = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
            if report.ok {
                println!("{}", Envelope::ok("task", data).to_json());
                0
            } else {
                let err = LunaError::closed(
                    luna_desktop_core::error::ErrorCode::ActionFailed,
                    "task stopped on an unrecoverable step",
                )
                .with_details(data);
                println!("{}", Envelope::err("task", &err).to_json());
                1
            }
        }
        Err(err) => {
            let code = if err.code == luna_desktop_core::error::ErrorCode::InvalidArgs {
                2
            } else {
                1
            };
            println!("{}", Envelope::err("task", &err).to_json());
            code
        }
    }
}
