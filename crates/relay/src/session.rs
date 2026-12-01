//! Relay session state and the host-visible active indicator.
//!
//! A relay session writes `<root>/relay/active.json` while it is
//! live — the same pattern as the remote host's
//! `<root>/remote/active.json`. The host (and `doctor`) reads it to
//! see that a relay is running, where the viewer is, and which pid
//! to kill. A killed server leaves a stale file; liveness is always
//! checked against the pid, never trusted from the file alone.

use std::path::{Path, PathBuf};

use luna_desktop_core::error::LunaError;
use serde::{Deserialize, Serialize};

/// Relay session lifecycle. Only the transitions listed in
/// `RelaySession::transition` are legal; anything else is an
/// internal error, not a silent state jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelayState {
    Idle,
    Starting,
    Live,
    Stopping,
    Stopped,
}

/// The active indicator: what the host, `relay status`, and
/// `doctor` read to know a relay is live.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActiveInfo {
    pub active: bool,
    /// R1 only ever writes "watch-only".
    pub mode: String,
    pub url: String,
    pub viewer_url: String,
    pub port: u16,
    /// Pid of the relay server process (`relay stop` kills this).
    pub pid: u32,
    /// Pid of the ffmpeg capture child (killed explicitly on stop).
    pub ffmpeg_pid: u32,
    /// Pid of the on-screen indicator window (0 when there is none).
    pub indicator_pid: u32,
    pub display: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub framing: String,
    pub started_at: u64,
    pub note: String,
    /// R4: was this session started with `--public` (LAN-visible)?
    /// `#[serde(default)]` so indicators written by R1–R3 still
    /// parse (they predate the field).
    #[serde(default)]
    pub public: bool,
    /// R4: the LAN IPv4 the session is reachable on when
    /// `public` is true (`None` for loopback-only sessions).
    #[serde(default)]
    pub lan_ip: Option<String>,
    /// R5: the name of the relay recording for this session, when
    /// the host enabled one (`relay start --record <name>`).
    /// `#[serde(default)]` so older indicators still parse.
    #[serde(default)]
    pub recording: Option<String>,
}

/// Directory holding relay state (`active.json`, log).
pub fn relay_dir(root: &Path) -> PathBuf {
    root.join("relay")
}

/// Path of the active indicator file.
pub fn active_path(root: &Path) -> PathBuf {
    relay_dir(root).join("active.json")
}

/// Current epoch seconds.
pub fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read the active indicator, if it exists and parses.
pub fn read_active(root: &Path) -> Option<ActiveInfo> {
    let text = std::fs::read_to_string(active_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the active indicator atomically (private dir, like the
/// remote indicator).
pub fn write_active(root: &Path, info: &ActiveInfo) -> Result<(), LunaError> {
    let dir = relay_dir(root);
    luna_desktop_core::state::create_dir_private(&dir)?;
    let bytes = serde_json::to_vec_pretty(info)
        .map_err(|e| LunaError::internal(format!("cannot write relay active indicator: {e}")))?;
    luna_desktop_core::state::write_atomic(&active_path(root), &bytes)
}

/// Remove the active indicator (best effort).
pub fn remove_active(root: &Path) {
    let _ = std::fs::remove_file(active_path(root));
}

/// Is the process in the indicator still alive? On Linux this is
/// `/proc/<pid>`; elsewhere a positive pid is the best we can say.
/// A stale indicator must never be reported as a live relay.
pub fn session_alive(info: &ActiveInfo) -> bool {
    if info.pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{}", info.pid)).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Append one line to the relay log (`<root>/relay/relay.log`).
pub fn log_line(root: &Path, line: &str) {
    let path = relay_dir(root).join("relay.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = writeln!(file, "[{}] {line}", epoch_secs());
    }
}

/// Session state machine plus its start metadata.
pub struct RelaySession {
    state: RelayState,
    started_at: Option<u64>,
}

impl RelaySession {
    pub fn new() -> Self {
        Self {
            state: RelayState::Idle,
            started_at: None,
        }
    }

    pub fn state(&self) -> RelayState {
        self.state
    }

    pub fn started_at(&self) -> Option<u64> {
        self.started_at
    }

    /// Move to the next state. Legal: Idle -> Starting -> Live ->
    /// Stopping -> Stopped, plus Starting -> Stopped (failed start)
    /// and Live -> Stopped (killed). Anything else is an error.
    pub fn transition(&mut self, next: RelayState) -> Result<(), LunaError> {
        let legal = matches!(
            (self.state, next),
            (RelayState::Idle, RelayState::Starting)
                | (RelayState::Starting, RelayState::Live)
                | (RelayState::Starting, RelayState::Stopped)
                | (RelayState::Live, RelayState::Stopping)
                | (RelayState::Live, RelayState::Stopped)
                | (RelayState::Stopping, RelayState::Stopped)
        );
        if !legal {
            return Err(LunaError::internal(format!(
                "illegal relay state transition {:?} -> {:?}",
                self.state, next
            )));
        }
        if next == RelayState::Live {
            self.started_at = Some(epoch_secs());
        }
        self.state = next;
        Ok(())
    }
}

impl Default for RelaySession {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_allows_the_live_path() {
        let mut session = RelaySession::new();
        assert_eq!(session.state(), RelayState::Idle);
        assert!(session.transition(RelayState::Starting).is_ok());
        assert!(session.transition(RelayState::Live).is_ok());
        assert!(session.started_at().is_some());
        assert!(session.transition(RelayState::Stopping).is_ok());
        assert!(session.transition(RelayState::Stopped).is_ok());
    }

    #[test]
    fn state_machine_rejects_skips_and_revivals() {
        let mut session = RelaySession::new();
        assert!(session.transition(RelayState::Live).is_err());
        assert!(session.transition(RelayState::Stopped).is_err());
        assert!(session.transition(RelayState::Starting).is_ok());
        assert!(session.transition(RelayState::Stopping).is_err());
        assert!(session.transition(RelayState::Stopped).is_ok());
        assert!(session.transition(RelayState::Live).is_err());
    }

    #[test]
    fn stale_indicator_is_not_alive() {
        let info = ActiveInfo {
            active: true,
            mode: "watch-only".to_string(),
            url: "wss://127.0.0.1:1".to_string(),
            viewer_url: "https://127.0.0.1:1/".to_string(),
            port: 1,
            pid: 0,
            ffmpeg_pid: 0,
            indicator_pid: 0,
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
            codec: "h264".to_string(),
            framing: "fmp4".to_string(),
            started_at: 0,
            note: String::new(),
            public: false,
            lan_ip: None,
            recording: None,
        };
        assert!(!session_alive(&info));
    }

    #[test]
    fn active_indicator_round_trips() {
        let home = std::env::temp_dir().join(format!("luna-relay-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let info = ActiveInfo {
            active: true,
            mode: "watch-only".to_string(),
            url: "wss://127.0.0.1:1234".to_string(),
            viewer_url: "https://127.0.0.1:1234/".to_string(),
            port: 1234,
            pid: std::process::id(),
            ffmpeg_pid: 0,
            indicator_pid: 0,
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
            codec: "h264".to_string(),
            framing: "fmp4".to_string(),
            started_at: epoch_secs(),
            note: "test".to_string(),
            public: true,
            lan_ip: Some("198.19.0.2".to_string()),
            recording: Some("demo".to_string()),
        };
        write_active(&home, &info).expect("write active");
        let back = read_active(&home).expect("read active");
        assert_eq!(back.port, 1234);
        assert_eq!(back.mode, "watch-only");
        // R4: the public / lan_ip fields round-trip too.
        assert!(back.public);
        assert_eq!(back.lan_ip.as_deref(), Some("198.19.0.2"));
        // R5: the recording name round-trips too.
        assert_eq!(back.recording.as_deref(), Some("demo"));
        assert!(session_alive(&back));
        remove_active(&home);
        assert!(read_active(&home).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}
