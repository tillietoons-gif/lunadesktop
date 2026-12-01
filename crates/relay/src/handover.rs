//! Viewer control sessions + take-over / hand-back (R3).
//!
//! Taking control is a handover, not a mode flag:
//!
//! * The viewer holds the input lease — the same lease multi-agent
//!   Luna uses (`crates/core/src/leases.rs`), under the agent id
//!   `viewer:<device>` — so the lease is visible in
//!   `luna-desktop lease list` and Luna (or another named agent)
//!   is refused while the viewer holds it.
//! * While the viewer holds control, Luna waits: the session sets
//!   the R2 pause flag (`by = "viewer:<device>"`), so the daemon
//!   task loop blocks before its next step and core dispatch
//!   refuses Luna's own actions. The viewer's own actions are
//!   exempt from that pause gate (see `core::pause::
//!   control_holder_agent`) — it paused Luna by taking control,
//!   and its actions must run while Luna waits.
//! * Hand-back (viewer) and take-over (host) both release the
//!   lease, restore the pause state Luna had *before* the viewer
//!   took control (a host pause from before is put back, not
//!   silently cleared), and write one audit line naming who held
//!   control and when. Luna then resumes from where it stopped:
//!   the task loop was blocked, not failed, so the next step runs.
//! * A control session ends on its own when the grant's expiry
//!   passes: the next control check finds it expired, releases
//!   everything, and audits `control-expired`.
//!
//! State is `<root>/relay/control.json` (0600, atomic writes like
//! all Luna state). A missing file means nobody holds control.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::control::audit_relay;
use crate::grants::live_grant_for;

/// Window the lease is taken on when the host did not scope the
/// grant to one window: the whole relay desktop.
pub const RELAY_DESKTOP_WINDOW: &str = "relay-desktop";

/// Agent id a viewer acts under: `viewer:<device>`.
pub fn viewer_agent(device: &str) -> String {
    format!("viewer:{device}")
}

/// One live control session: who holds the input, and what Luna's
/// pause state was before they took it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlSession {
    pub holder_device: String,
    pub agent_id: String,
    /// Window title the lease covers (`"relay-desktop"` when the
    /// grant was not scoped to a window).
    pub window: String,
    /// Display the XTest driver acts on (from the active
    /// indicator, or `:0`).
    pub display: String,
    pub grant_id: String,
    pub taken_at: u64,
    pub expires_at: u64,
    /// Luna was already paused when control was taken.
    pub was_paused: bool,
    /// Who had paused Luna then (`""` when it was not paused).
    pub paused_by: String,
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn control_path(root: &Path) -> PathBuf {
    root.join("relay").join("control.json")
}

fn read_session(root: &Path) -> Option<ControlSession> {
    std::fs::read_to_string(control_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

fn write_session(root: &Path, session: &ControlSession) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(session)
        .map_err(|e| format!("cannot serialise control session: {e}"))?;
    luna_desktop_core::state::write_atomic(&control_path(root), &bytes).map_err(|e| e.to_string())
}

fn remove_session(root: &Path) {
    let _ = std::fs::remove_file(control_path(root));
}

/// Release the lease + restore the pause state a session saved.
/// Shared by hand-back, take-over, revocation, and expiry — one
/// path, so no exit forgets a step.
fn release_session(root: &Path, session: &ControlSession) {
    let _ = luna_desktop_core::leases::release(root, &session.window, &session.agent_id);
    if session.was_paused {
        luna_desktop_core::pause::set_paused(root, true, &session.paused_by);
    } else {
        luna_desktop_core::pause::set_paused(root, false, "");
    }
    remove_session(root);
}

/// The live control session, if any. An expired session is
/// released on the spot (lease freed, pause restored) and audited
/// as `control-expired` — control ends on its own when the timer
/// ends, it is never left holding the lease past expiry.
pub fn current_control(root: &Path) -> Option<ControlSession> {
    let session = read_session(root)?;
    if session.expires_at <= epoch_secs() {
        release_session(root, &session);
        audit_relay(
            root,
            "control-expired",
            &format!(
                "device={} held_from={} held_to={} window={}",
                session.holder_device, session.taken_at, session.expires_at, session.window
            ),
        );
        return None;
    }
    Some(session)
}

/// Take control for a device: needs a live grant for that device,
/// and nobody else holding control. Takes the input lease visibly
/// and pauses Luna (saving the pause state it replaces). The
/// grant's expiry is the session's expiry — the grant's timer is
/// the control timer.
pub fn take_control(root: &Path, device: &str) -> Result<ControlSession, String> {
    if device.trim().is_empty() {
        return Err("device_id is required to take control".to_string());
    }
    if let Some(holder) = current_control(root) {
        if holder.holder_device == device {
            return Err(format!(
                "device {device} already holds control (until {})",
                holder.expires_at
            ));
        }
        return Err(format!(
            "control is held by device {} until {} — wait for hand-back, expiry, or a host take-over",
            holder.holder_device, holder.expires_at
        ));
    }
    let grant = live_grant_for(root, device).ok_or_else(|| {
        "no live control grant for this device — the host grants control separately from the watch link (relay grant --device <id>)".to_string()
    })?;
    let window = grant
        .window
        .clone()
        .unwrap_or_else(|| RELAY_DESKTOP_WINDOW.to_string());
    let agent_id = viewer_agent(device);
    let now = epoch_secs();
    let ttl = grant.expires_at.saturating_sub(now).max(1);
    luna_desktop_core::leases::acquire(root, &window, &agent_id, None, ttl)
        .map_err(|e| e.to_string())?;
    let pause_before = luna_desktop_core::pause::read_pause(root);
    let display = crate::session::read_active(root)
        .map(|info| info.display)
        .unwrap_or_else(|| ":0".to_string());
    let session = ControlSession {
        holder_device: device.to_string(),
        agent_id: agent_id.clone(),
        window: window.clone(),
        display,
        grant_id: grant.id.clone(),
        taken_at: now,
        expires_at: grant.expires_at,
        was_paused: pause_before.paused,
        paused_by: pause_before.by.clone(),
    };
    if let Err(err) = write_session(root, &session) {
        let _ = luna_desktop_core::leases::release(root, &window, &agent_id);
        return Err(err);
    }
    luna_desktop_core::pause::set_paused(root, true, &agent_id);
    audit_relay(
        root,
        "control-taken",
        &format!(
            "device={device} grant={} window={window} expires_at={} luna_was_paused={}",
            grant.id, grant.expires_at, pause_before.paused
        ),
    );
    Ok(session)
}

/// Hand control back to Luna (viewer-initiated). Only the holder
/// can hand back; anyone else gets a refusal, not a silent
/// release. Luna resumes from where it stopped: the task loop was
/// blocked on the pause, and the pause is restored to what it was
/// before the viewer took control.
pub fn hand_back(root: &Path, device: &str) -> Result<ControlSession, String> {
    let session =
        current_control(root).ok_or_else(|| "no viewer holds control to hand back".to_string())?;
    if session.holder_device != device {
        return Err(format!(
            "control is held by device {}, not {device} — only the holder hands back",
            session.holder_device
        ));
    }
    let held_secs = epoch_secs().saturating_sub(session.taken_at);
    release_session(root, &session);
    audit_relay(
        root,
        "control-handed-back",
        &format!(
            "device={device} held_from={} held_secs={} window={}",
            session.taken_at, held_secs, session.window
        ),
    );
    Ok(session)
}

/// Host take-over: the host takes control back instantly, whoever
/// holds it. Returns the previous holder (if any) so the host
/// sees who was holding control and when they took it.
pub fn takeover(root: &Path) -> Option<ControlSession> {
    let session = current_control(root)?;
    let held_secs = epoch_secs().saturating_sub(session.taken_at);
    release_session(root, &session);
    audit_relay(
        root,
        "control-taken-over",
        &format!(
            "device={} held_from={} held_secs={} window={} by=host",
            session.holder_device, session.taken_at, held_secs, session.window
        ),
    );
    Some(session)
}

/// End a live control session for a device (used when the host
/// revokes that device's grant mid-session): same release path,
/// audited as a revocation so the reason is visible.
pub fn end_control_for_device(root: &Path, device: &str) -> Option<ControlSession> {
    let session = current_control(root)?;
    if session.holder_device != device {
        return None;
    }
    release_session(root, &session);
    audit_relay(
        root,
        "control-revoked",
        &format!(
            "device={device} held_from={} window={} grant_revoked",
            session.taken_at, session.window
        ),
    );
    Some(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grants::grant_control;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-handover-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create tmp root");
        root
    }

    #[test]
    fn take_without_a_grant_is_refused() {
        let root = tmp_root("nogrant");
        assert!(take_control(&root, "dev-1").is_err());
        assert!(current_control(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn take_holds_the_lease_and_pauses_luna_then_hand_back_resumes() {
        let root = tmp_root("takeback");
        grant_control(&root, "dev-1", 300, Some("FixtureApp — Main")).expect("grant");
        let session = take_control(&root, "dev-1").expect("take");
        assert_eq!(session.holder_device, "dev-1");
        assert_eq!(session.agent_id, "viewer:dev-1");
        assert_eq!(session.window, "FixtureApp — Main");
        // The lease is visible, and Luna is paused while held.
        let holder =
            luna_desktop_core::leases::holder_for(&root, "FixtureApp — Main").expect("lease held");
        assert_eq!(holder.agent_id, "viewer:dev-1");
        assert!(luna_desktop_core::pause::is_paused(&root));
        // A second device cannot take control while it is held.
        grant_control(&root, "dev-2", 300, None).expect("grant dev-2");
        assert!(take_control(&root, "dev-2").is_err());
        // Only the holder hands back; the other device is refused.
        assert!(hand_back(&root, "dev-2").is_err());
        assert!(current_control(&root).is_some());
        let back = hand_back(&root, "dev-1").expect("hand back");
        assert_eq!(back.holder_device, "dev-1");
        assert!(current_control(&root).is_none());
        assert!(!luna_desktop_core::pause::is_paused(&root));
        assert!(luna_desktop_core::leases::holder_for(&root, "FixtureApp — Main").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hand_back_after_expiry_is_refused_and_the_session_is_gone() {
        let root = tmp_root("expired");
        grant_control(&root, "dev-1", 1, None).expect("grant");
        take_control(&root, "dev-1").expect("take");
        // Push the session past expiry by hand (a 1 s grant would
        // also expire on its own, but the test must be deterministic).
        let mut session = read_session(&root).expect("session");
        session.expires_at = epoch_secs() - 1;
        write_session(&root, &session).expect("rewrite");
        assert!(current_control(&root).is_none());
        assert!(!luna_desktop_core::pause::is_paused(&root));
        assert!(hand_back(&root, "dev-1").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn host_takeover_releases_the_holder_instantly() {
        let root = tmp_root("takeover");
        grant_control(&root, "dev-1", 300, None).expect("grant");
        take_control(&root, "dev-1").expect("take");
        assert!(luna_desktop_core::pause::is_paused(&root));
        let taken = takeover(&root).expect("takeover");
        assert_eq!(taken.holder_device, "dev-1");
        assert!(current_control(&root).is_none());
        assert!(!luna_desktop_core::pause::is_paused(&root));
        assert!(takeover(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hand_back_restores_a_host_pause_from_before() {
        let root = tmp_root("restorepause");
        luna_desktop_core::pause::set_paused(&root, true, "host");
        grant_control(&root, "dev-1", 300, None).expect("grant");
        take_control(&root, "dev-1").expect("take");
        hand_back(&root, "dev-1").expect("hand back");
        // The host pause is back — hand-back did not silently
        // clear a pause Luna already had.
        assert!(luna_desktop_core::pause::is_paused(&root));
        assert_eq!(luna_desktop_core::pause::read_pause(&root).by, "host");
        let _ = std::fs::remove_dir_all(&root);
    }
}
