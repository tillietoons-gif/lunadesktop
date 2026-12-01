//! Parity matrix tests (Phase 2, E2): `docs/PARITY.md` must match
//! the adapters' reported capabilities — the code table in
//! `crates/core/src/parity.rs`, the mock adapter (supported), and
//! the real Linux adapter (denied on this headless VM) — and every
//! macOS/Windows cell must be honestly marked `untested-here` or
//! `not-supported`.

use std::process::Command;

use serde_json::Value;

fn parity_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("PARITY.md")
}

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-parity-{}-{tag}", std::process::id()))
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

#[test]
fn matrix_file_matches_code_table() {
    let text = std::fs::read_to_string(parity_path()).expect("read PARITY.md");
    let rows = luna_desktop_core::parity::parity_rows();
    assert_eq!(rows.len(), 12, "matrix must cover 12 command groups");
    for row in &rows {
        let line = text
            .lines()
            .find(|l| l.contains(row.group))
            .unwrap_or_else(|| panic!("PARITY.md has no row for group '{}'", row.group));
        assert!(
            line.contains(row.macos.status),
            "row '{}' macOS cell must say '{}': {line}",
            row.group,
            row.macos.status
        );
        assert!(
            line.contains(row.windows.status),
            "row '{}' Windows cell must say '{}': {line}",
            row.group,
            row.windows.status
        );
        assert!(
            line.contains(row.linux.status),
            "row '{}' Linux cell must say '{}': {line}",
            row.group,
            row.linux.status
        );
        for cell in [row.macos, row.windows] {
            assert!(
                cell.status.contains("untested-here") || cell.status == "not-supported",
                "row '{}' cell '{}' must be marked untested-here or not-supported",
                row.group,
                cell.status
            );
        }
    }
    assert!(
        text.contains("untested-here"),
        "matrix must explain untested-here"
    );
    assert!(
        text.contains("mock"),
        "matrix must distinguish the mock adapter"
    );
    assert!(
        text.contains("no D-Bus"),
        "matrix must name the headless-VM limit"
    );
}

#[test]
fn linux_capabilities_match_matrix_claims() {
    let home = luna_home("caps");
    let _ = std::fs::remove_dir_all(&home);
    // Mock adapter: observation works (matrix says "supported (mock)").
    let (mock_status, code) = run(&home, &["status"], true);
    assert_eq!(code, 0, "mock status failed: {mock_status}");
    assert_eq!(
        mock_status
            .get("data")
            .and_then(|d| d.get("mock"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"], true);
    assert_eq!(code, 0, "mock snapshot failed: {snap}");
    // Real adapter: denied on this headless VM (matrix says so).
    let (real_status, code) = run(&home, &["status"], false);
    assert_eq!(code, 0, "real status failed: {real_status}");
    assert_eq!(
        real_status
            .get("data")
            .and_then(|d| d.get("accessibility"))
            .and_then(|v| v.as_str()),
        Some("denied")
    );
    let (real_snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"], false);
    assert_eq!(code, 1, "real snapshot must fail closed: {real_snap}");
    assert_eq!(
        real_snap
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("PERM_DENIED")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn wayland_and_macos_windows_reports_are_honest() {
    // Linux adapter reports the Wayland paths as unavailable and
    // untested here (unit-tested in the linux crate); the macOS
    // adapter reports ScreenCaptureKit, never a shell-out.
    let wayland = luna_desktop_linux::wayland::wayland_capabilities();
    assert!(wayland.iter().all(|c| !c.available && !c.tested_here));
    assert!(!luna_desktop_macos::capture::uses_shell_out());
    assert_eq!(
        luna_desktop_macos::capture::CAPTURE_BACKEND,
        "screencapturekit"
    );
    let win_status = luna_desktop_windows::WindowsAdapter::status();
    assert_eq!(
        win_status
            .get("action_ops_coverage")
            .and_then(|v| v.as_str()),
        Some("7/7")
    );
    assert_eq!(
        win_status.get("retained_tokens").and_then(|v| v.as_bool()),
        Some(true)
    );
}
