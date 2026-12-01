//! Approvals: pending approval requests, session-scoped grants,
//! and remembered ("always") grants.
//!
//! An approval is NEVER grantable by on-screen text. Policy is
//! independent of observed content: element text, window titles,
//! notification bodies, and anything an app displays cannot approve
//! an action. Approvals come only from the user — an interactive
//! prompt, an explicit approval id, or an entry the user wrote in
//! the policy file. This rule is load-bearing for the threat model
//! (a prompt-injected agent must not be able to approve its own
//! high-risk action by painting "yes" on screen).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How long a pending approval request stays usable (5 minutes).
pub const APPROVAL_TTL_MS: u64 = 5 * 60 * 1000;

/// File holding pending approvals and session grants.
pub const APPROVALS_FILE: &str = "approvals.json";

static APPROVAL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// What the user decided at an approval prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// Approve this one action, once.
    Once,
    /// Approve this action for the rest of the session.
    Session,
    /// Approve this action always (written to the policy file).
    Always,
    /// Deny.
    Deny,
}

/// What the interactive approver is asked about. Carries no secret
/// values — only the action, its target, and its risk.
#[derive(Clone, Debug)]
pub struct ApprovalRequest {
    /// Pending approval id (`ap-…`).
    pub id: String,
    /// App the action targets (`*` when the action has no app).
    pub app: String,
    /// Effective command (`clipboard-set`, `sandbox:exec`, …).
    pub command: String,
    /// Risk tier (always high for an approval request).
    pub tier: crate::tiers::RiskTier,
    /// Human-readable description of what would happen.
    pub description: String,
}

/// The interactive approver: a plain function pointer so the core
/// dispatcher can call it without capturing terminal state. The CLI
/// supplies a prompt on stdin; MCP and the daemon supply none.
pub type ApproverFn = fn(&ApprovalRequest) -> ApprovalDecision;

/// One pending approval request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingApproval {
    /// Id (`ap-…`).
    pub id: String,
    /// App the approval covers (`*` = any app).
    pub app: String,
    /// Command the approval covers.
    pub command: String,
    /// Epoch millis it was created.
    pub created_at_ms: u64,
    /// Epoch millis it expires.
    pub expires_at_ms: u64,
}

/// One session-scoped grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionGrant {
    /// App the grant covers (`*` = any app).
    pub app: String,
    /// Command the grant covers.
    pub command: String,
    /// Session id, or `None` for the default (no-session) scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Epoch millis it was granted.
    pub granted_at_ms: u64,
}

/// On-disk approval store.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ApprovalStoreFile {
    pending: Vec<PendingApproval>,
    session_grants: Vec<SessionGrant>,
}

/// The approval store, persisted under the state root.
pub struct ApprovalStore {
    /// State root.
    root: PathBuf,
    /// Active session id, if any (scopes session grants).
    session_id: Option<String>,
    /// In-memory copy of the file.
    file: ApprovalStoreFile,
}

impl ApprovalStore {
    /// Load the store for a state root and session. Expired pending
    /// approvals are dropped on load.
    pub fn load(root: &Path, session_id: Option<&str>) -> Self {
        let path = root.join(APPROVALS_FILE);
        let mut file: ApprovalStoreFile = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let now = now_ms();
        file.pending.retain(|p| p.expires_at_ms > now);
        let store = Self {
            root: root.to_path_buf(),
            session_id: session_id.map(str::to_string),
            file,
        };
        store.persist();
        store
    }

    /// Persist the store (best effort, 0600).
    fn persist(&self) {
        let bytes = serde_json::to_vec_pretty(&self.file).unwrap_or_default();
        let _ = crate::write_private(&self.root.join(APPROVALS_FILE), &bytes);
    }

    /// Create a pending approval request for an action. Returns the
    /// request, with a fresh id.
    pub fn request(&mut self, app: &str, command: &str, description: &str) -> ApprovalRequest {
        let now = now_ms();
        let id = new_approval_id();
        self.file.pending.push(PendingApproval {
            id: id.clone(),
            app: app.to_string(),
            command: command.to_string(),
            created_at_ms: now,
            expires_at_ms: now + APPROVAL_TTL_MS,
        });
        self.persist();
        ApprovalRequest {
            id,
            app: app.to_string(),
            command: command.to_string(),
            tier: crate::tiers::RiskTier::High,
            description: description.to_string(),
        }
    }

    /// Consume a pending approval: it must exist, not be expired,
    /// and match the app and command. Consumed approvals cannot be
    /// reused.
    pub fn consume(&mut self, id: &str, app: &str, command: &str) -> bool {
        let now = now_ms();
        let found = self.file.pending.iter().position(|p| {
            p.id == id
                && p.expires_at_ms > now
                && (p.app == "*" || p.app == app || app == "*")
                && p.command == command
        });
        match found {
            Some(index) => {
                self.file.pending.remove(index);
                self.persist();
                true
            }
            None => false,
        }
    }

    /// Grant an approval for the rest of the session.
    pub fn grant_session(&mut self, app: &str, command: &str) {
        let grant = SessionGrant {
            app: app.to_string(),
            command: command.to_string(),
            session: self.session_id.clone(),
            granted_at_ms: now_ms(),
        };
        if !self
            .file
            .session_grants
            .iter()
            .any(|g| g.app == grant.app && g.command == grant.command && g.session == grant.session)
        {
            self.file.session_grants.push(grant);
            self.persist();
        }
    }

    /// Whether a session grant covers this app and command.
    pub fn is_session_granted(&self, app: &str, command: &str) -> bool {
        self.file.session_grants.iter().any(|g| {
            (g.app == "*" || g.app == app || app == "*")
                && g.command == command
                && g.session == self.session_id
        })
    }

    /// Pending approvals (for tests and debugging).
    pub fn pending(&self) -> &[PendingApproval] {
        &self.file.pending
    }

    /// Session grants (for tests).
    pub fn session_grants(&self) -> &[SessionGrant] {
        &self.file.session_grants
    }
}

/// Generate an approval id: `ap-` + base36.
pub fn new_approval_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = APPROVAL_COUNTER.fetch_add(1, Ordering::SeqCst);
    let mut state = nanos ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ std::process::id() as u64;
    state ^= state >> 33;
    state = state.wrapping_mul(0xff51_afd7_ed55_8ccd);
    state ^= state >> 33;
    format!("ap-{}", to_base36(state))
}

fn to_base36(mut value: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".to_string();
    }
    let mut out = Vec::new();
    while value > 0 {
        out.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_else(|_| "0".to_string())
}

/// Epoch millis now.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether a map key matches a pattern: exact, or a `*` glob
/// (leading/trailing/double `*`).
pub fn glob_match(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(inner) = pattern.strip_prefix('*').and_then(|p| p.strip_suffix('*')) {
        return value.contains(inner);
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return value.starts_with(prefix);
    }
    if let Some(suffix) = pattern.strip_prefix('*') {
        return value.ends_with(suffix);
    }
    pattern == value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-approval-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    #[test]
    fn request_consume_once() {
        let root = tmp_root("once");
        let mut store = ApprovalStore::load(&root, None);
        let req = store.request("FixtureApp", "clipboard-set", "write clipboard");
        assert!(req.id.starts_with("ap-"));
        // Wrong command does not consume it.
        assert!(!store.consume(&req.id, "FixtureApp", "click"));
        // Right command consumes it exactly once.
        assert!(store.consume(&req.id, "FixtureApp", "clipboard-set"));
        assert!(!store.consume(&req.id, "FixtureApp", "clipboard-set"));
        // A fresh store (new process) sees the consumed state.
        let store2 = ApprovalStore::load(&root, None);
        assert!(store2.pending().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_grant_scopes_to_session() {
        let root = tmp_root("session");
        let mut store = ApprovalStore::load(&root, Some("run-1"));
        store.grant_session("FixtureApp", "clipboard-set");
        assert!(store.is_session_granted("FixtureApp", "clipboard-set"));
        assert!(!store.is_session_granted("OtherApp", "clipboard-set"));
        let other = ApprovalStore::load(&root, Some("run-2"));
        assert!(!other.is_session_granted("FixtureApp", "clipboard-set"));
        let same = ApprovalStore::load(&root, Some("run-1"));
        assert!(same.is_session_granted("FixtureApp", "clipboard-set"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn glob_match_basics() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("Fixture*", "FixtureApp"));
        assert!(glob_match("*App", "FixtureApp"));
        assert!(glob_match("*ixt*", "FixtureApp"));
        assert!(!glob_match("Fixture*", "OtherApp"));
        assert!(glob_match("FixtureApp", "FixtureApp"));
    }
}
