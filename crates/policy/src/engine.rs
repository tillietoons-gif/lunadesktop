//! The policy engine: the single decision point for every action.
//!
//! `PolicyEngine::decide` answers one question — may this action
//! run? — from the policy file, the risk tier, and the approval
//! store. It is pure policy: it never looks at on-screen content.
//! Approvals come only from the user (prompt, approval id, policy
//! file); observed text can never approve an action.
//!
//! Decision order: broken policy file → read-only mode → denylist →
//! allowlist → remembered / session approval → high-risk approval.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::approval::{ApprovalRequest, ApprovalStore};
use crate::file::{PolicyFile, load_policy_file};
use crate::tiers::{RiskTier, group_for, risk_description, tier_for};

/// What an action asks the engine about.
#[derive(Clone, Debug)]
pub struct ActionRequest {
    /// Effective command (`click`, `sandbox:exec`, …).
    pub command: String,
    /// App targeted, if known.
    pub app: Option<String>,
    /// Window title or id targeted, if known.
    pub window: Option<String>,
    /// Ref targeted, if any.
    pub ref_text: Option<String>,
}

/// The engine's answer.
#[derive(Clone, Debug)]
pub enum Decision {
    /// The action may run.
    Allowed,
    /// The action must not run.
    Denied {
        /// Human-readable reason.
        reason: String,
    },
    /// High-risk: the action needs a user approval first.
    NeedsApproval {
        /// The pending request (already recorded in the store).
        request: ApprovalRequest,
    },
}

/// The policy engine for one state root.
pub struct PolicyEngine {
    /// State root.
    root: PathBuf,
    /// Active session id, if any.
    session_id: Option<String>,
    /// Parsed policy file, or the load error (fail closed).
    policy: Result<PolicyFile, String>,
    /// Read-only override from the active session manifest.
    read_only_override: bool,
    /// Approval store (pending requests + session grants).
    approvals: Mutex<ApprovalStore>,
}

impl PolicyEngine {
    /// Load the engine for a state root, with no session.
    pub fn load(root: &Path) -> Self {
        Self::load_for(root, None, false)
    }

    /// Load the engine for a state root, an active session, and a
    /// read-only override from that session's manifest.
    pub fn load_for(root: &Path, session_id: Option<&str>, read_only_override: bool) -> Self {
        let policy = load_policy_file(root);
        let approvals = ApprovalStore::load(root, session_id);
        Self {
            root: root.to_path_buf(),
            session_id: session_id.map(str::to_string),
            policy,
            read_only_override,
            approvals: Mutex::new(approvals),
        }
    }

    /// Whether read-only mode is in effect (policy file or session).
    pub fn read_only(&self) -> bool {
        self.read_only_override || self.policy.as_ref().map(|p| p.read_only).unwrap_or(false)
    }

    /// Redaction mode from the policy file (standard when the file
    /// failed to load — the safe default).
    pub fn redaction_mode(&self) -> crate::redact::RedactionMode {
        self.policy
            .as_ref()
            .map(|p| p.redaction_mode())
            .unwrap_or(crate::redact::RedactionMode::Standard)
    }

    /// The active session id.
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Decide whether an action may run.
    pub fn decide(&self, req: &ActionRequest) -> Decision {
        let tier = tier_for(&req.command);
        let app = req.app.as_deref().unwrap_or("*");
        match &self.policy {
            Err(reason) => Decision::Denied {
                reason: format!("policy file is unusable: {reason}"),
            },
            Ok(policy) => {
                if self.read_only() && tier != RiskTier::Low {
                    return Decision::Denied {
                        reason: format!(
                            "read-only mode: {} is {} tier and only low-tier (observe) commands run",
                            req.command,
                            tier.as_str()
                        ),
                    };
                }
                if let Some(reason) = deny_reason(policy, req, tier) {
                    return Decision::Denied { reason };
                }
                if tier == RiskTier::High {
                    if is_always_approved(policy, app, &req.command) {
                        return Decision::Allowed;
                    }
                    if self
                        .approvals
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .is_session_granted(app, &req.command)
                    {
                        return Decision::Allowed;
                    }
                    let description = format!(
                        "{} on app {} — {}",
                        req.command,
                        app,
                        risk_description(&req.command)
                    );
                    let request = self
                        .approvals
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .request(app, &req.command, &description);
                    return Decision::NeedsApproval { request };
                }
                Decision::Allowed
            }
        }
    }

    /// Try to consume a pending approval id for this action.
    pub fn consume_approval(&self, id: &str, req: &ActionRequest) -> bool {
        let app = req.app.as_deref().unwrap_or("*");
        self.approvals
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .consume(id, app, &req.command)
    }

    /// Grant a session-scoped approval for this app and command.
    pub fn grant_session(&self, app: &str, command: &str) {
        self.approvals
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .grant_session(app, command);
    }

    /// Grant a remembered ("always") approval: appends it to the
    /// policy file. Explicit user opt-in only.
    pub fn grant_always(&self, app: &str, command: &str) -> Result<(), String> {
        crate::file::append_remembered_approval(&self.root, app, command)
    }
}

/// Deny reason from the allowlist / denylist, if any. Deny wins
/// over allow; a non-empty allowlist restricts to listed entries.
fn deny_reason(policy: &PolicyFile, req: &ActionRequest, _tier: RiskTier) -> Option<String> {
    let app = req.app.as_deref();
    let window = req.window.as_deref();
    // Denylist first.
    if let Some(app) = app
        && policy
            .deny
            .apps
            .iter()
            .any(|entry| crate::approval::glob_match(entry, app))
    {
        return Some(format!("app {app} is denied by the policy file"));
    }
    if policy
        .deny
        .commands
        .iter()
        .any(|entry| command_matches(entry, &req.command))
    {
        return Some(format!(
            "command {} is denied by the policy file",
            req.command
        ));
    }
    if let Some(window) = window
        && policy
            .deny
            .windows
            .iter()
            .any(|entry| crate::approval::glob_match(entry, window))
    {
        return Some(format!("window {window} is denied by the policy file"));
    }
    // Allowlist: a non-empty list restricts.
    if !policy.allow.apps.is_empty() {
        let allowed = match app {
            Some(app) => policy
                .allow
                .apps
                .iter()
                .any(|entry| crate::approval::glob_match(entry, app)),
            None => false,
        };
        if !allowed {
            return Some(format!(
                "app {} is not on the policy allowlist",
                app.unwrap_or("unknown")
            ));
        }
    }
    if !policy.allow.commands.is_empty()
        && !policy
            .allow
            .commands
            .iter()
            .any(|entry| command_matches(entry, &req.command))
    {
        return Some(format!(
            "command {} is not on the policy allowlist",
            req.command
        ));
    }
    if !policy.allow.windows.is_empty() {
        let allowed = match window {
            Some(window) => policy
                .allow
                .windows
                .iter()
                .any(|entry| crate::approval::glob_match(entry, window)),
            None => false,
        };
        if !allowed {
            return Some(format!(
                "window {} is not on the policy allowlist",
                window.unwrap_or("unknown")
            ));
        }
    }
    None
}

/// Whether an allow/deny entry matches a command: the entry may
/// name the command itself, its group, or the `parent:sub` form.
fn command_matches(entry: &str, command: &str) -> bool {
    entry == command || entry == group_for(command) || crate::approval::glob_match(entry, command)
}

/// Whether a remembered "always" approval in the policy file covers
/// this app and command.
fn is_always_approved(policy: &PolicyFile, app: &str, command: &str) -> bool {
    policy.approve.iter().any(|rule| {
        rule.scope == "always"
            && (rule.app == "*" || rule.app == app || app == "*")
            && (rule.command == command || rule.command == group_for(command))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    fn write_policy(root: &Path, text: &str) {
        crate::write_private(&crate::file::policy_path(root), text.as_bytes()).expect("write");
    }

    fn req(command: &str, app: Option<&str>) -> ActionRequest {
        ActionRequest {
            command: command.to_string(),
            app: app.map(str::to_string),
            window: None,
            ref_text: None,
        }
    }

    #[test]
    fn default_policy_allows_low_and_medium_needs_approval_for_high() {
        let root = tmp_root("default");
        let engine = PolicyEngine::load(&root);
        assert!(matches!(
            engine.decide(&req("snapshot", Some("FixtureApp"))),
            Decision::Allowed
        ));
        assert!(matches!(
            engine.decide(&req("click", Some("FixtureApp"))),
            Decision::Allowed
        ));
        assert!(matches!(
            engine.decide(&req("clipboard-set", None)),
            Decision::NeedsApproval { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deny_app_blocks_observe_and_act() {
        let root = tmp_root("deny-app");
        write_policy(&root, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
        let engine = PolicyEngine::load(&root);
        assert!(matches!(
            engine.decide(&req("snapshot", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        assert!(matches!(
            engine.decide(&req("click", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        assert!(matches!(
            engine.decide(&req("snapshot", Some("OtherApp"))),
            Decision::Allowed
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn allowlist_restricts_and_deny_wins() {
        let root = tmp_root("allow");
        write_policy(
            &root,
            "version = 1\n[allow]\napps = [\"FixtureApp\"]\ncommands = [\"observe\"]\n[deny]\ncommands = [\"snapshot\"]\n",
        );
        let engine = PolicyEngine::load(&root);
        // Snapshot is denied explicitly, even though observe is allowed.
        assert!(matches!(
            engine.decide(&req("snapshot", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        // Click is not in the allowed command group.
        assert!(matches!(
            engine.decide(&req("click", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        // An unlisted app is denied.
        assert!(matches!(
            engine.decide(&req("find", Some("OtherApp"))),
            Decision::Denied { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_only_blocks_medium_and_high() {
        let root = tmp_root("readonly");
        write_policy(&root, "version = 1\nread_only = true\n");
        let engine = PolicyEngine::load(&root);
        assert!(matches!(
            engine.decide(&req("snapshot", Some("FixtureApp"))),
            Decision::Allowed
        ));
        assert!(matches!(
            engine.decide(&req("click", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        assert!(matches!(
            engine.decide(&req("clipboard-set", None)),
            Decision::Denied { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn broken_policy_denies_everything() {
        let root = tmp_root("broken");
        write_policy(&root, "version = [\n");
        let engine = PolicyEngine::load(&root);
        assert!(matches!(
            engine.decide(&req("snapshot", Some("FixtureApp"))),
            Decision::Denied { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remembered_always_approval_allows_high_risk() {
        let root = tmp_root("always");
        write_policy(
            &root,
            "version = 1\n[[approve]]\napp = \"FixtureApp\"\ncommand = \"clipboard-set\"\nscope = \"always\"\n",
        );
        let engine = PolicyEngine::load(&root);
        assert!(matches!(
            engine.decide(&req("clipboard-set", Some("FixtureApp"))),
            Decision::Allowed
        ));
        assert!(matches!(
            engine.decide(&req("clipboard-set", Some("OtherApp"))),
            Decision::NeedsApproval { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_grant_allows_high_risk_for_the_session() {
        let root = tmp_root("session-grant");
        let engine = PolicyEngine::load_for(&root, Some("run-9"), false);
        assert!(matches!(
            engine.decide(&req("clipboard-set", Some("FixtureApp"))),
            Decision::NeedsApproval { .. }
        ));
        engine.grant_session("FixtureApp", "clipboard-set");
        assert!(matches!(
            engine.decide(&req("clipboard-set", Some("FixtureApp"))),
            Decision::Allowed
        ));
        let _ = std::fs::remove_dir_all(&root);
    }
}
