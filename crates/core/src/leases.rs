//! Multi-agent input leases (N8): named agents hold a lease on one
//! window at a time, so two agents cannot fight over the same window.
//!
//! A lease names a window by title (the stable handle the mock and
//! the platform adapters both report). Leases live in
//! `<root>/leases.json`, expire after their TTL (default 300 s), and
//! are checked by dispatch for ref actions: an agent whose id
//! differs from the lease holder gets `ACTION_FAILED` with
//! `lease_conflict: true` and the holder named in the error details.
//! An agent with no `--agent-id` is never lease-checked (leases only
//! make sense between named agents).

use serde_json::{Value, json};

use crate::error::{Disposition, ErrorCode, LunaError};
use crate::state;

/// Default lease lifetime, seconds.
pub const DEFAULT_TTL_SECS: u64 = 300;

/// One input lease.
#[derive(Clone, Debug)]
pub struct Lease {
    /// Window title the lease covers.
    pub window: String,
    /// Agent holding the lease.
    pub agent_id: String,
    /// Session the holder was acting in, if any.
    pub session_id: Option<String>,
    /// Epoch seconds when the lease was acquired.
    pub acquired_at: u64,
    /// Lifetime in seconds.
    pub ttl_secs: u64,
}

impl Lease {
    /// Whether the lease has expired at `now` (epoch seconds).
    pub fn expired(&self, now: u64) -> bool {
        now >= self.acquired_at.saturating_add(self.ttl_secs)
    }

    /// JSON form, as stored in `leases.json`.
    pub fn to_json(&self) -> Value {
        json!({
            "window": self.window,
            "agent_id": self.agent_id,
            "session_id": self.session_id,
            "acquired_at": self.acquired_at,
            "ttl_secs": self.ttl_secs,
        })
    }

    /// Parse one stored lease; `None` for malformed entries.
    pub fn from_json(value: &Value) -> Option<Lease> {
        Some(Lease {
            window: value.get("window")?.as_str()?.to_string(),
            agent_id: value.get("agent_id")?.as_str()?.to_string(),
            session_id: value
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            acquired_at: value.get("acquired_at")?.as_u64()?,
            ttl_secs: value
                .get("ttl_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(DEFAULT_TTL_SECS),
        })
    }
}

/// Current epoch seconds.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Path of the lease registry.
pub fn leases_path(root: &std::path::Path) -> std::path::PathBuf {
    root.join("leases.json")
}

/// All live (unexpired) leases; expired ones are dropped on read.
pub fn list_leases(root: &std::path::Path) -> Vec<Lease> {
    let now = now_secs();
    let text = std::fs::read_to_string(leases_path(root)).unwrap_or_default();
    let values: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    let live: Vec<Lease> = values
        .iter()
        .filter_map(Lease::from_json)
        .filter(|lease| !lease.expired(now))
        .collect();
    // Prune expired entries opportunistically (best effort).
    if live.len() != values.len() {
        let _ = write_leases(root, &live);
    }
    live
}

fn write_leases(root: &std::path::Path, leases: &[Lease]) -> Result<(), LunaError> {
    let values: Vec<Value> = leases.iter().map(Lease::to_json).collect();
    let bytes = serde_json::to_vec_pretty(&values)
        .map_err(|e| LunaError::internal(format!("cannot serialise leases: {e}")))?;
    state::write_atomic(&leases_path(root), &bytes)
}

/// Acquire a lease on `window` for `agent_id`. A live lease held by
/// a different agent is a conflict: the error names the holder.
pub fn acquire(
    root: &std::path::Path,
    window: &str,
    agent_id: &str,
    session_id: Option<&str>,
    ttl_secs: u64,
) -> Result<Lease, LunaError> {
    let mut leases = list_leases(root);
    if let Some(holder) = leases.iter().find(|l| l.window == window)
        && holder.agent_id != agent_id
    {
        return Err(lease_conflict(window, &holder.agent_id));
    }
    leases.retain(|l| l.window != window);
    let lease = Lease {
        window: window.to_string(),
        agent_id: agent_id.to_string(),
        session_id: session_id.map(str::to_string),
        acquired_at: now_secs(),
        ttl_secs,
    };
    leases.push(lease.clone());
    write_leases(root, &leases)?;
    Ok(lease)
}

/// Release the lease on `window` held by `agent_id`. Releasing
/// another agent's lease is refused.
pub fn release(root: &std::path::Path, window: &str, agent_id: &str) -> Result<(), LunaError> {
    let mut leases = list_leases(root);
    match leases.iter().find(|l| l.window == window) {
        None => Err(LunaError::invalid_args(format!(
            "no live lease on window '{window}'"
        ))),
        Some(holder) if holder.agent_id != agent_id => {
            Err(lease_conflict(window, &holder.agent_id))
        }
        Some(_) => {
            leases.retain(|l| l.window != window);
            write_leases(root, &leases)
        }
    }
}

/// The lease covering `window`, if any live one exists.
pub fn holder_for(root: &std::path::Path, window: &str) -> Option<Lease> {
    list_leases(root).into_iter().find(|l| l.window == window)
}

/// Check a ref action against the leases: `Ok(())` when the acting
/// agent may touch `window` (no lease, its own lease, or no agent
/// id); a conflict error naming the holder otherwise.
pub fn check_action(
    root: &std::path::Path,
    agent_id: Option<&str>,
    window: Option<&str>,
) -> Result<(), LunaError> {
    let Some(agent) = agent_id else {
        return Ok(());
    };
    let Some(window) = window else {
        return Ok(());
    };
    if window.is_empty() {
        return Ok(());
    }
    match holder_for(root, window) {
        Some(holder) if holder.agent_id != agent => Err(lease_conflict(window, &holder.agent_id)),
        _ => Ok(()),
    }
}

/// The lease-conflict error: `ACTION_FAILED`, not retryable while
/// the lease is live, holder named in the details.
pub fn lease_conflict(window: &str, holder: &str) -> LunaError {
    LunaError::new(
        ErrorCode::ActionFailed,
        format!("window '{window}' is leased by agent '{holder}'"),
        Disposition::not_delivered_safe(),
    )
    .with_details(json!({
        "lease_conflict": true,
        "window": window,
        "lease_holder": holder,
    }))
    .with_suggestion(format!(
        "Wait for agent '{holder}' to release the lease, or use `luna-desktop lease list` to see live leases."
    ))
    .with_recovery("lease-release", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-lease-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create tmp root");
        root
    }

    #[test]
    fn acquire_release_and_conflict() {
        let root = tmp_root("a");
        let lease = acquire(&root, "Main", "agent-a", None, 300).expect("acquire");
        assert_eq!(lease.agent_id, "agent-a");
        // Same agent re-acquiring is fine (renewal).
        acquire(&root, "Main", "agent-a", None, 300).expect("re-acquire");
        // A different agent conflicts, and the holder is named.
        let err = acquire(&root, "Main", "agent-b", None, 300).expect_err("conflict");
        assert_eq!(err.code, ErrorCode::ActionFailed);
        let details = err.details.expect("details");
        assert_eq!(details["lease_conflict"], json!(true));
        assert_eq!(details["lease_holder"], json!("agent-a"));
        // Releasing another agent's lease is refused.
        release(&root, "Main", "agent-b").expect_err("foreign release");
        release(&root, "Main", "agent-a").expect("release");
        acquire(&root, "Main", "agent-b", None, 300).expect("acquire after release");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_leases_do_not_block() {
        let root = tmp_root("b");
        acquire(&root, "Main", "agent-a", None, 0).expect("acquire ttl 0");
        // TTL 0 expires immediately, so another agent can take it.
        acquire(&root, "Main", "agent-b", None, 300).expect("acquire after expiry");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn check_action_rules() {
        let root = tmp_root("c");
        acquire(&root, "Main", "agent-a", None, 300).expect("acquire");
        assert!(check_action(&root, None, Some("Main")).is_ok());
        assert!(check_action(&root, Some("agent-a"), Some("Main")).is_ok());
        assert!(check_action(&root, Some("agent-b"), Some("Main")).is_err());
        assert!(check_action(&root, Some("agent-b"), Some("Other")).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }
}
