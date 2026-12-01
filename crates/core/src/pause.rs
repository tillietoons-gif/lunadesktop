//! Pause gate (R2): the shared "Luna is paused" flag between the
//! relay (viewer or host pauses), the daemon task loop (which must
//! actually halt new actions while paused), and core dispatch
//! (which refuses new action commands while paused).
//!
//! State is a file, `<root>/relay/pause.json`, because the relay
//! server, the daemon, and the CLI are separate processes: a
//! viewer pause in one process must freeze a task running in
//! another. The file is tiny (`{"paused": true, ...}`), written
//! atomically with 0600 perms like all Luna state. Absent file
//! means "not paused" — pausing is opt-in, never the default.
//!
//! Semantics: pausing freezes *actions*, not observation. A paused
//! Luna can still be snapshotted (the viewer needs a fresh picture
//! of what it is looking at), but it will not click, type, launch,
//! or otherwise change the desktop until the host or a watcher
//! resumes it. The task loop blocks *before* each step (it waits,
//! it does not fail the step), so a resume continues the same task
//! where it stopped.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Commands that keep working while paused: observations and
/// read-only queries. Everything else is an action and is refused
/// (dispatch) or waited out (task loop) while paused.
pub const PAUSE_EXEMPT_COMMANDS: &[&str] = &[
    "snapshot",
    "find",
    "get",
    "is",
    "screenshot",
    "clipboard-get",
    "list-apps",
    "list-windows",
    "list-notifications",
    "status",
    "version",
    "doctor",
    "trace",
    "session",
    "permissions",
    "skills",
    "wait",
];

/// Pause state on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PauseState {
    pub paused: bool,
    /// Epoch seconds when the pause started (0 when not paused).
    pub paused_at: u64,
    /// Who paused: "viewer:<device>" or "host".
    #[serde(default)]
    pub by: String,
}

/// Path of the pause file.
pub fn pause_path(root: &Path) -> PathBuf {
    root.join("relay").join("pause.json")
}

/// Current epoch seconds.
pub fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read the pause state; absent or unreadable means not paused
/// (a corrupt pause file must never freeze Luna forever — the
/// failure is fail-open here because the file is Luna's own state,
/// written atomically, and the host can always delete it).
pub fn read_pause(root: &Path) -> PauseState {
    let text = match std::fs::read_to_string(pause_path(root)) {
        Ok(text) => text,
        Err(_) => return PauseState::default(),
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Is Luna currently paused?
pub fn is_paused(root: &Path) -> bool {
    read_pause(root).paused
}

/// Set (or clear) the pause flag, atomically. Returns the state
/// that was written.
pub fn set_paused(root: &Path, paused: bool, by: &str) -> PauseState {
    let state = PauseState {
        paused,
        paused_at: if paused { epoch_secs() } else { 0 },
        by: if paused {
            by.to_string()
        } else {
            String::new()
        },
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
        let _ = crate::state::write_atomic(&pause_path(root), &bytes);
    }
    state
}

/// Block until Luna is resumed. Polls every 100 ms; returns as
/// soon as the pause file is cleared (or was never set). This is
/// what the task loop calls before each step, so a paused task
/// genuinely halts mid-task instead of failing or racing ahead.
pub fn wait_while_paused(root: &Path) {
    while is_paused(root) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Is this command an action that must halt while paused?
pub fn command_halts_when_paused(command: &str) -> bool {
    !PAUSE_EXEMPT_COMMANDS.contains(&command)
}

/// R3: the viewer agent holding control, if Luna is paused *for*
/// viewer control. While a viewer holds control Luna is paused with
/// `by = "viewer:<device>"`; that viewer's own actions (agent id
/// `viewer:<device>`) are exempt from the pause gate so it can act,
/// while every other agent — including Luna itself — is still
/// refused. A watch-only pause (`by = "host"` or a plain viewer
/// pause) exempts nobody.
pub fn control_holder_agent(root: &Path) -> Option<String> {
    let state = read_pause(root);
    if !state.paused {
        return None;
    }
    state
        .by
        .strip_prefix("viewer:")
        .filter(|device| !device.is_empty())
        .map(|device| format!("viewer:{device}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-pause-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn absent_file_means_not_paused() {
        let root = tmp_root("absent");
        assert!(!is_paused(&root));
        assert!(!read_pause(&root).paused);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pause_round_trips_and_clears() {
        let root = tmp_root("roundtrip");
        let state = set_paused(&root, true, "viewer:dev-1");
        assert!(state.paused);
        assert!(state.paused_at > 0);
        assert_eq!(state.by, "viewer:dev-1");
        assert!(is_paused(&root));
        set_paused(&root, false, "");
        assert!(!is_paused(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_returns_at_once_when_not_paused() {
        let root = tmp_root("wait");
        let start = std::time::Instant::now();
        wait_while_paused(&root);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_blocks_until_resume() {
        let root = tmp_root("block");
        set_paused(&root, true, "host");
        let probe = root.clone();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&done);
        let handle = std::thread::spawn(move || {
            wait_while_paused(&probe);
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!done.load(std::sync::atomic::Ordering::SeqCst));
        set_paused(&root, false, "");
        handle.join().expect("wait thread");
        assert!(done.load(std::sync::atomic::Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn observe_commands_are_exempt_actions_halt() {
        assert!(!command_halts_when_paused("snapshot"));
        assert!(!command_halts_when_paused("get"));
        assert!(!command_halts_when_paused("status"));
        assert!(command_halts_when_paused("click"));
        assert!(command_halts_when_paused("type"));
        assert!(command_halts_when_paused("clipboard-set"));
    }
}
