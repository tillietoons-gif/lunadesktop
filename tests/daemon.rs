//! Daemon integration tests (Phase 2): start/stop/status through
//! the CLI, held input via the daemon, session activation, the task
//! loop against the mock adapter, and stateless refusal once the
//! daemon is stopped. Each test uses an isolated state root, so a
//! running daemon here can never affect other tests.

use std::process::Command;

use serde_json::Value;

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-daemon-{}-{tag}", std::process::id()))
}

fn run(home: &std::path::Path, args: &[&str], mock: bool, daemon: bool) -> (Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    if mock {
        cmd.env("LUNA_DESKTOP_MOCK", "1");
    }
    if daemon {
        cmd.env("LUNA_DESKTOP_DAEMON", "1");
    }
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.args(args);
    let output = cmd.output().expect("run luna-desktop");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| panic!("CLI output was not a JSON envelope: {stdout}"));
    (value, output.status.code().unwrap_or(-1))
}

/// Stops the daemon for a home on drop, even if a test panics.
struct DaemonGuard {
    home: std::path::PathBuf,
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = run(&self.home, &["daemon", "stop"], true, false);
    }
}

fn daemon_status(home: &std::path::Path) -> Value {
    let (status, code) = run(home, &["daemon", "status"], true, false);
    assert_eq!(code, 0, "daemon status failed: {status}");
    status
}

#[test]
fn daemon_lifecycle_held_input_and_session_activation() {
    let home = luna_home("lifecycle");
    let _ = std::fs::remove_dir_all(&home);
    let _guard = DaemonGuard { home: home.clone() };

    let (status, code) = run(&home, &["daemon", "status"], true, false);
    assert_eq!(code, 0);
    assert_eq!(
        status
            .get("data")
            .and_then(|d| d.get("running"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );

    let (started, code) = run(&home, &["daemon", "start"], true, false);
    assert_eq!(code, 0, "daemon start failed: {started}");
    assert_eq!(
        started
            .get("data")
            .and_then(|d| d.get("running"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    // Session start through the daemon activates it for later calls.
    let (session, code) = run(
        &home,
        &["session", "start", "--id", "run-daemon-test-1"],
        true,
        true,
    );
    assert_eq!(code, 0, "session start via daemon failed: {session}");
    let status = daemon_status(&home);
    assert_eq!(
        status
            .get("data")
            .and_then(|d| d.get("active_session"))
            .and_then(|v| v.as_str()),
        Some("run-daemon-test-1"),
        "daemon status: {status}"
    );

    // Held input works via the daemon and is visible in its state.
    let (down, code) = run(&home, &["key-down", "shift"], true, true);
    assert_eq!(code, 0, "key-down via daemon failed: {down}");
    assert_eq!(
        down.get("data")
            .and_then(|d| d.get("held"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let status = daemon_status(&home);
    let keys = status
        .get("data")
        .and_then(|d| d.get("held"))
        .and_then(|h| h.get("keys"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        keys.iter().any(|k| k.as_str() == Some("shift")),
        "daemon status: {status}"
    );

    let (up, code) = run(&home, &["key-up", "shift"], true, true);
    assert_eq!(code, 0, "key-up via daemon failed: {up}");
    let status = daemon_status(&home);
    let keys = status
        .get("data")
        .and_then(|d| d.get("held"))
        .and_then(|h| h.get("keys"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(keys.is_empty(), "daemon status: {status}");

    // Mouse hold/release through the daemon too.
    let (down, code) = run(&home, &["mouse-down", "left"], true, true);
    assert_eq!(code, 0, "mouse-down via daemon failed: {down}");
    let (up, code) = run(&home, &["mouse-up", "left"], true, true);
    assert_eq!(code, 0, "mouse-up via daemon failed: {up}");

    let (stopped, code) = run(&home, &["daemon", "stop"], true, false);
    assert_eq!(code, 0, "daemon stop failed: {stopped}");

    // Stateless again: held input refuses exactly as in Phase 1.
    let (refused, code) = run(&home, &["key-down", "a"], true, false);
    assert_eq!(code, 1);
    assert_eq!(
        refused
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("ACTION_NOT_SUPPORTED")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn task_loop_runs_via_daemon_and_locally() {
    let home = luna_home("task");
    let _ = std::fs::remove_dir_all(&home);
    let _guard = DaemonGuard { home: home.clone() };
    let task_file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("sample-task.json");
    let task_path = task_file.to_string_lossy().to_string();

    let (started, code) = run(&home, &["daemon", "start"], true, false);
    assert_eq!(code, 0, "daemon start failed: {started}");

    let (report, code) = run(&home, &["task", "run", "--steps", &task_path], true, false);
    assert_eq!(code, 0, "task via daemon failed: {report}");
    assert_eq!(report.get("ok").and_then(|v| v.as_bool()), Some(true));
    let steps = report
        .get("data")
        .and_then(|d| d.get("steps"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps.len(), 7, "task report: {report}");
    assert!(
        steps
            .iter()
            .all(|s| s.get("ok").and_then(|v| v.as_bool()) == Some(true))
    );

    // Trace show surfaces the daemon's metrics summary.
    let (trace, code) = run(&home, &["trace", "show"], true, true);
    assert_eq!(code, 0, "trace show failed: {trace}");
    assert!(
        trace.get("data").and_then(|d| d.get("metrics")).is_some(),
        "trace show must include daemon metrics: {trace}"
    );

    let (stopped, code) = run(&home, &["daemon", "stop"], true, false);
    assert_eq!(code, 0, "daemon stop failed: {stopped}");

    // Same task locally (stateless) in a fresh home: the mock tree
    // persists per home, so re-running in the same home would type
    // "Tillie" onto the already-typed value.
    let home2 = luna_home("task-local");
    let _ = std::fs::remove_dir_all(&home2);
    let (report, code) = run(&home2, &["task", "run", "--steps", &task_path], true, false);
    assert_eq!(code, 0, "local task failed: {report}");
    assert_eq!(report.get("ok").and_then(|v| v.as_bool()), Some(true));
    let _ = std::fs::remove_dir_all(&home2);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn daemon_required_env_errors_when_absent() {
    let home = luna_home("required");
    let _ = std::fs::remove_dir_all(&home);
    let (envelope, code) = run(&home, &["key-down", "a"], true, true);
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
