//! Daemon on-disk state and crash recovery (Phase 2, E6).
//!
//! The daemon writes `<root>/daemon/state.json` on start and on
//! every state change (held input, active session, in-flight
//! command). If a new daemon starts and finds state from a dead
//! process, that is a crash: held input is safely released,
//! in-flight actions are reported as `unknown` (never succeeded),
//! and the active session is resumed from its manifest + refmaps
//! on disk. The recovery is recorded in `<root>/daemon/recovery.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use luna_desktop_core::error::LunaError;
use luna_desktop_core::session;
use luna_desktop_core::state::{create_dir_private, write_atomic};

use crate::held::HeldInput;

/// On-disk daemon state.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DaemonState {
    /// Pid of the daemon that wrote this state.
    #[serde(default)]
    pub pid: u32,
    /// Epoch millis at daemon start.
    #[serde(default)]
    pub started_at_ms: u64,
    /// Session activated for daemon/MCP callers, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_session: Option<String>,
    /// Held keys/buttons.
    #[serde(default)]
    pub held: HeldInput,
    /// Commands that were dispatched but never reported back.
    #[serde(default)]
    pub in_flight: Vec<String>,
    /// Notification subscription filters.
    #[serde(default)]
    pub subscriptions: Vec<String>,
    /// Cursor overlay label, if the overlay is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_overlay: Option<String>,
}

/// What a crash recovery found and did.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoveryReport {
    /// Pid of the crashed daemon.
    pub previous_pid: u32,
    /// Keys released because the previous daemon died holding them.
    pub released_keys: Vec<String>,
    /// Buttons released because the previous daemon died holding them.
    pub released_buttons: Vec<String>,
    /// In-flight commands at crash time: outcome `unknown`.
    pub in_flight_unknown: Vec<String>,
    /// Active session resumed from its manifest, if it was resumable.
    pub resumed_session: Option<String>,
    /// Epoch millis of the recovery.
    pub recovered_at_ms: u64,
}

/// Directory holding daemon state files.
pub fn daemon_dir(root: &Path) -> PathBuf {
    root.join("daemon")
}

/// Path of the daemon state file.
pub fn state_path(root: &Path) -> PathBuf {
    daemon_dir(root).join("state.json")
}

/// Path of the last crash-recovery report.
pub fn recovery_path(root: &Path) -> PathBuf {
    daemon_dir(root).join("recovery.json")
}

/// Path of the daemon pid file.
pub fn pid_path(root: &Path) -> PathBuf {
    daemon_dir(root).join("daemon.pid")
}

/// Whether a pid is still alive (Unix: `/proc/<pid>` exists).
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Pid liveness on non-Unix hosts: not probed (stub transport).
#[cfg(not(unix))]
pub fn pid_alive(_pid: u32) -> bool {
    false
}

/// Current epoch millis.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Load the on-disk daemon state, if any.
pub fn load_state(root: &Path) -> Option<DaemonState> {
    std::fs::read_to_string(state_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// Persist the daemon state atomically.
pub fn save_state(root: &Path, state: &DaemonState) -> Result<(), LunaError> {
    create_dir_private(&daemon_dir(root))?;
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| LunaError::internal(format!("cannot serialise daemon state: {e}")))?;
    write_atomic(&state_path(root), &bytes)
}

/// Recover from a previous daemon's state file.
///
/// Returns `None` when there is nothing to recover (no state file,
/// or the previous daemon is still alive). Otherwise releases held
/// input, marks in-flight actions `unknown`, tries to resume the
/// active session from its manifest, writes `recovery.json`, and
/// removes the stale state file.
pub fn recover(root: &Path) -> Result<Option<RecoveryReport>, LunaError> {
    let Some(mut state) = load_state(root) else {
        return Ok(None);
    };
    if state.pid != 0 && pid_alive(state.pid) {
        return Ok(None);
    }
    let (released_keys, released_buttons) = state.held.release_all();
    let in_flight_unknown = std::mem::take(&mut state.in_flight);
    let resumed_session = state
        .active_session
        .clone()
        .filter(|id| session::resume_session(root, id).is_ok());
    let report = RecoveryReport {
        previous_pid: state.pid,
        released_keys,
        released_buttons,
        in_flight_unknown,
        resumed_session,
        recovered_at_ms: now_ms(),
    };
    create_dir_private(&daemon_dir(root))?;
    let bytes = serde_json::to_vec_pretty(&report)
        .map_err(|e| LunaError::internal(format!("cannot serialise recovery report: {e}")))?;
    write_atomic(&recovery_path(root), &bytes)?;
    let _ = std::fs::remove_file(state_path(root));
    Ok(Some(report))
}

/// Load the last recovery report, if any.
pub fn load_recovery(root: &Path) -> Option<Value> {
    std::fs::read_to_string(recovery_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-daemon-state-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn crash_recovery_releases_held_and_marks_in_flight_unknown() {
        let root = tmp_root("crash");
        let mut state = DaemonState {
            pid: 99_999_999,
            started_at_ms: 1,
            active_session: None,
            held: HeldInput::default(),
            in_flight: vec!["click".to_string()],
            subscriptions: vec![],
            cursor_overlay: None,
        };
        state.held.key_down("shift");
        state.held.mouse_down("left");
        save_state(&root, &state).expect("save");
        let report = recover(&root).expect("recover").expect("report");
        assert_eq!(report.previous_pid, 99_999_999);
        assert_eq!(report.released_keys, vec!["shift".to_string()]);
        assert_eq!(report.released_buttons, vec!["left".to_string()]);
        assert_eq!(report.in_flight_unknown, vec!["click".to_string()]);
        assert!(report.resumed_session.is_none());
        assert!(load_state(&root).is_none());
        assert!(load_recovery(&root).is_some());
        // Second recovery finds nothing left to recover.
        assert!(recover(&root).expect("recover2").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn live_pid_is_not_recovered() {
        let root = tmp_root("live");
        let state = DaemonState {
            pid: std::process::id(),
            ..Default::default()
        };
        save_state(&root, &state).expect("save");
        assert!(recover(&root).expect("recover").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_resumes_an_active_session() {
        let root = tmp_root("resume");
        let manifest =
            session::start_session(&root, "run-resume-1", "", None, false).expect("session");
        let mut state = DaemonState {
            pid: 99_999_999,
            active_session: Some(manifest.id.clone()),
            ..Default::default()
        };
        state.held.key_down("a");
        save_state(&root, &state).expect("save");
        let report = recover(&root).expect("recover").expect("report");
        assert_eq!(report.resumed_session, Some("run-resume-1".to_string()));
        assert_eq!(report.released_keys, vec!["a".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
