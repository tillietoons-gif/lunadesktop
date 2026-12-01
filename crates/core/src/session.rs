//! Sessions: manifests under `<root>/sessions/<id>/`, id rules, and
//! selection precedence (explicit `--session` > `LUNA_DESKTOP_SESSION`
//! env > none). In Phase 1, `session start` does NOT activate later
//! processes; the caller must pass the id every time.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::LunaError;
use crate::state::{create_dir_private, reject_symlink, write_atomic};

/// Maximum manifest size (64 KiB).
pub const MANIFEST_MAX_BYTES: usize = 64 * 1024;

static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A session manifest (`session.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionManifest {
    /// Session id.
    pub id: String,
    /// Human-readable name.
    #[serde(default)]
    pub name: String,
    /// Epoch millis at creation.
    pub created_at: u64,
    /// Epoch millis at end, if ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Trace mode: `off`, `minimal`, or `full`.
    #[serde(default = "default_trace_mode")]
    pub trace_mode: String,
    /// Artifacts mode: `off`, `minimal`, or `full`.
    #[serde(default = "default_artifacts_mode")]
    pub artifacts_mode: String,
    /// Whether the cursor overlay is enabled.
    #[serde(default)]
    pub cursor_overlay: bool,
    /// Whether this session is read-only (Phase 3): only low-tier
    /// (observe) commands run while it is active.
    #[serde(default)]
    pub read_only: bool,
    /// Agent id that owns the session, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

fn default_trace_mode() -> String {
    "minimal".to_string()
}

fn default_artifacts_mode() -> String {
    "minimal".to_string()
}

/// Validate a session id: 1–64 chars of `[A-Za-z0-9_-]`.
pub fn validate_session_id(id: &str) -> Result<(), LunaError> {
    if id.is_empty() || id.len() > 64 {
        return Err(LunaError::invalid_args(
            "session id must be 1-64 characters",
        ));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(LunaError::invalid_args(
            "session id may only contain A-Za-z0-9, '-' and '_'",
        ));
    }
    Ok(())
}

/// Generate a session id: `run-<epoch_millis>-<pid>-<counter>`.
pub fn generate_session_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let counter = SESSION_COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("run-{millis}-{}-{counter}", std::process::id())
}

/// Selection precedence: explicit flag > env var > none.
pub fn select_session(explicit: Option<&str>, env: Option<&str>) -> Option<String> {
    if let Some(id) = explicit.filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    if let Some(id) = env.filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    None
}

/// Directory for one session.
pub fn session_dir(root: &Path, id: &str) -> PathBuf {
    root.join("sessions").join(id)
}

/// Start a session: validate the id, write the manifest (≤64 KiB).
pub fn start_session(
    root: &Path,
    id: &str,
    name: &str,
    agent_id: Option<&str>,
    read_only: bool,
) -> Result<SessionManifest, LunaError> {
    validate_session_id(id)?;
    let dir = session_dir(root, id);
    reject_symlink(&dir)?;
    create_dir_private(&dir)?;
    let manifest = SessionManifest {
        id: id.to_string(),
        name: name.to_string(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        ended_at: None,
        trace_mode: default_trace_mode(),
        artifacts_mode: default_artifacts_mode(),
        cursor_overlay: false,
        read_only,
        agent_id: agent_id.map(str::to_string),
    };
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| LunaError::internal(format!("cannot serialise session: {e}")))?;
    if bytes.len() > MANIFEST_MAX_BYTES {
        return Err(LunaError::internal(
            "session manifest exceeds the 64 KiB cap",
        ));
    }
    write_atomic(&dir.join("session.json"), &bytes)?;
    Ok(manifest)
}

/// Load a session manifest.
pub fn load_session(root: &Path, id: &str) -> Result<SessionManifest, LunaError> {
    validate_session_id(id)?;
    let path = session_dir(root, id).join("session.json");
    reject_symlink(&path)?;
    let bytes = fs::read(&path).map_err(|_| {
        LunaError::invalid_args(format!("no such session: {id}"))
            .with_suggestion("Start a session first with `session start`.")
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LunaError::internal(format!("corrupt session manifest for {id}: {e}")))
}

/// Resume a session after a crash (Phase 2, E6): load the manifest
/// and the refmaps on disk. An ended session cannot be resumed.
/// Held input is released by the daemon, not here — the manifest
/// alone never claims held keys are still down.
pub fn resume_session(root: &Path, id: &str) -> Result<SessionManifest, LunaError> {
    let manifest = load_session(root, id)?;
    if manifest.ended_at.is_some() {
        return Err(LunaError::invalid_args(format!(
            "session {id} has ended and cannot be resumed"
        ))
        .with_suggestion("Start a new session."));
    }
    Ok(manifest)
}

/// List session ids under the state root.
pub fn list_sessions(root: &Path) -> Vec<String> {
    let dir = root.join("sessions");
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = read
        .flatten()
        .filter(|e| e.path().join("session.json").exists())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    ids.sort();
    ids
}

/// End a session by stamping `ended_at` on its manifest.
pub fn end_session(root: &Path, id: &str) -> Result<SessionManifest, LunaError> {
    let mut manifest = load_session(root, id)?;
    manifest.ended_at = Some(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    );
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| LunaError::internal(format!("cannot serialise session: {e}")))?;
    write_atomic(&session_dir(root, id).join("session.json"), &bytes)?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_rules_and_precedence() {
        assert!(validate_session_id("run-1-2-3").is_ok());
        assert!(validate_session_id("").is_err());
        assert!(validate_session_id("bad id!").is_err());
        assert_eq!(select_session(Some("a"), Some("b")), Some("a".to_string()));
        assert_eq!(select_session(None, Some("b")), Some("b".to_string()));
        assert_eq!(select_session(None, None), None);
        assert!(generate_session_id().starts_with("run-"));
    }
}
