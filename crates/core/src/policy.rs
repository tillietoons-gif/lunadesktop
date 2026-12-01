//! Interaction policy (headless by default) and the policy
//! choke point: every action on every surface goes through
//! [`authorize`] before it runs. No side doors.
//!
//! An approval can never be granted by on-screen text. Policy is
//! independent of observed content: element text, window titles,
//! notification bodies, and anything an app displays cannot approve
//! an action. Approvals come only from the user — an interactive
//! prompt, an explicit approval id, or an entry the user wrote in
//! the policy file.

use serde_json::json;

use crate::dispatch::{Args, Context};
use crate::error::{Disposition, ErrorCode, LunaError};
use crate::refs::{SavedRef, parse_ref};
use crate::state;

pub use luna_desktop_policy::{
    ActionRequest, ApprovalDecision, ApprovalRequest, ApproverFn, Decision, PolicyEngine,
    RedactionMode, RiskTier,
};

/// Headless / headed interaction policy for one invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteractionPolicy {
    /// Whether `--headed` was passed.
    pub headed: bool,
}

impl InteractionPolicy {
    /// Headless (default).
    pub fn headless() -> Self {
        Self { headed: false }
    }

    /// Headed (explicit `--headed`).
    pub fn headed() -> Self {
        Self { headed: true }
    }

    /// Whether a command may run under this policy. Physical-only
    /// commands and clipboard write require headed mode.
    pub fn allows(&self, command: &str) -> bool {
        const HEADED_ONLY: [&str; 8] = [
            "double-click",
            "triple-click",
            "hover",
            "drag",
            "mouse-click",
            "mouse-move",
            "mouse-wheel",
            "clipboard-set",
        ];
        if HEADED_ONLY.contains(&command) {
            return self.headed;
        }
        true
    }
}

/// Group commands that take a subcommand as their first positional.
const GROUP_COMMANDS: [&str; 5] = ["session", "trace", "cursor-overlay", "sandbox", "skills"];

/// Effective command for tiering and policy: `parent:sub` for group
/// commands (e.g. `sandbox:exec`), the command itself otherwise.
pub fn effective_command(command: &str, args: &Args) -> String {
    if GROUP_COMMANDS.contains(&command)
        && let Some(sub) = args.positional(0)
    {
        return format!("{command}:{sub}");
    }
    command.to_string()
}

/// Load the saved ref behind a ref positional, if any. A missing or
/// invalid ref yields `None` — the policy check then runs with the
/// app unknown (fail closed under a non-empty allowlist), and the
/// normal resolver reports the real error afterwards.
pub fn saved_ref_for(ctx: &Context<'_>, args: &Args) -> Option<SavedRef> {
    let text = args.positional(0)?;
    if !text.starts_with('@') {
        return None;
    }
    let parsed = parse_ref(text).ok()?;
    let map = state::load_refmap(&ctx.root, &parsed.snapshot_id).ok()?;
    map.refs
        .into_iter()
        .find(|r| r.number == parsed.number && crate::observe::ref_kind_matches(r, parsed.kind))
}

/// Build the action request for the policy check: the effective
/// command, the app and window the action targets, and the ref.
pub fn build_request(ctx: &Context<'_>, command: &str, args: &Args) -> ActionRequest {
    let effective = effective_command(command, args);
    let mut app: Option<String> = None;
    let mut window: Option<String> = None;
    let mut ref_text: Option<String> = None;
    if let Some(saved) = saved_ref_for(ctx, args) {
        if !saved.app.is_empty() {
            app = Some(saved.app.clone());
        } else if !saved.window_title.is_empty() {
            app = Some(saved.window_title.clone());
        }
        if !saved.window_title.is_empty() {
            window = Some(saved.window_title.clone());
        }
        ref_text = Some(saved.render());
    }
    if app.is_none() {
        app = args
            .flag("app")
            .map(str::to_string)
            .or_else(|| match command {
                "launch" | "close-app" => args.positional(0).map(str::to_string),
                _ => None,
            });
    }
    if window.is_none() {
        window = match command {
            "focus-window" | "resize-window" | "move-window" | "minimize" | "maximize"
            | "restore" => args.positional(0).map(str::to_string),
            _ => None,
        };
    }
    ActionRequest {
        command: effective,
        app,
        window,
        ref_text,
    }
}

/// The single policy choke point. Every dispatch path calls this
/// before acting. Returns `Ok(())` when the action may run, or a
/// `POLICY_DENIED` error (with the reason, app, command, and tier)
/// when it may not.
pub fn authorize(ctx: &Context<'_>, req: &ActionRequest) -> Result<(), LunaError> {
    match ctx.engine.decide(req) {
        Decision::Allowed => {
            audit_decision(ctx, req, "allowed", "");
            Ok(())
        }
        Decision::Denied { reason } => {
            audit_decision(ctx, req, "denied", &reason);
            Err(policy_denied(ctx, req, &reason, None))
        }
        Decision::NeedsApproval { request } => {
            // 1. An approval id supplied with this call?
            if let Some(id) = &ctx.approval_id
                && ctx.engine.consume_approval(id, req)
            {
                audit_decision(
                    ctx,
                    req,
                    "approved",
                    &format!("approved by approval id {id}"),
                );
                return Ok(());
            }
            // 2. Interactive approver (the CLI prompt)?
            if let Some(approver) = ctx.approver {
                return match approver(&request) {
                    ApprovalDecision::Once => {
                        audit_decision(ctx, req, "approved", "approved once by the user");
                        Ok(())
                    }
                    ApprovalDecision::Session => {
                        ctx.engine
                            .grant_session(req.app.as_deref().unwrap_or("*"), &req.command);
                        audit_decision(
                            ctx,
                            req,
                            "approved",
                            "approved for the session by the user",
                        );
                        Ok(())
                    }
                    ApprovalDecision::Always => {
                        match ctx
                            .engine
                            .grant_always(req.app.as_deref().unwrap_or("*"), &req.command)
                        {
                            Ok(()) => {
                                audit_decision(
                                    ctx,
                                    req,
                                    "approved",
                                    "approved always by the user (saved in policy.toml)",
                                );
                                Ok(())
                            }
                            Err(reason) => Err(LunaError::internal(format!(
                                "could not save the remembered approval: {reason}"
                            ))),
                        }
                    }
                    ApprovalDecision::Deny => {
                        audit_decision(ctx, req, "denied", "denied by the user at the prompt");
                        Err(policy_denied(
                            ctx,
                            req,
                            "denied by the user at the approval prompt",
                            Some(&request),
                        ))
                    }
                };
            }
            // 3. No approver: hand back the pending approval so the
            // caller can confirm it with a second call.
            audit_decision(
                ctx,
                req,
                "approval-requested",
                &format!("pending approval {}", request.id),
            );
            Err(policy_denied(
                ctx,
                req,
                &format!("high-risk action needs approval: {}", request.description),
                Some(&request),
            ))
        }
    }
}

/// Build the `POLICY_DENIED` error for a denied action: the reason,
/// the app, the command, and the tier, plus the pending approval id
/// when one was issued.
fn policy_denied(
    ctx: &Context<'_>,
    req: &ActionRequest,
    reason: &str,
    approval: Option<&ApprovalRequest>,
) -> LunaError {
    let tier = luna_desktop_policy::tiers::tier_for(&req.command);
    let mut details = json!({
        "app": req.app.as_deref().unwrap_or("*"),
        "command": req.command,
        "tier": tier.as_str(),
        "reason": reason,
    });
    let mut suggestion = format!(
        "Edit the policy file at {} to allow this app or command.",
        luna_desktop_policy::file::policy_path(&ctx.root).display()
    );
    if let Some(request) = approval {
        details["approval_required"] = json!(true);
        details["approval_id"] = json!(request.id);
        suggestion = format!(
            "Approve it and re-run with --approval-id {} (CLI), or pass approval_id \"{}\" (MCP).",
            request.id, request.id
        );
    }
    LunaError::new(
        ErrorCode::PolicyDenied,
        format!("policy denied {}: {reason}", req.command),
        Disposition::not_delivered_unsafe(),
    )
    .with_details(details)
    .with_suggestion(suggestion)
}

/// Log one policy decision to the audit log.
fn audit_decision(ctx: &Context<'_>, req: &ActionRequest, outcome: &str, detail: &str) {
    let tier = luna_desktop_policy::tiers::tier_for(&req.command);
    luna_desktop_policy::audit::record(
        &ctx.root,
        ctx.session_id.as_deref(),
        &luna_desktop_policy::AuditEntry {
            kind: luna_desktop_policy::AuditKind::Policy,
            command: req.command.clone(),
            app: req.app.clone(),
            ref_text: req.ref_text.clone(),
            tier: Some(tier.as_str().to_string()),
            outcome: outcome.to_string(),
            detail: detail.to_string(),
        },
    );
}

/// Log one dispatch outcome (observation, action, or verification)
/// to the audit log. Never includes argument values.
pub fn audit_outcome(ctx: &Context<'_>, req: &ActionRequest, envelope: &crate::error::Envelope) {
    let tier = luna_desktop_policy::tiers::tier_for(&req.command);
    let (kind, outcome, detail) = match &envelope.error {
        Some(error) => (
            luna_desktop_policy::AuditKind::Action,
            format!("error:{}", error.code),
            error.message.clone(),
        ),
        None => {
            let delivery = envelope
                .data
                .as_ref()
                .and_then(|d| d.get("delivery"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if delivery.is_empty() {
                (
                    luna_desktop_policy::AuditKind::Observe,
                    "ok".to_string(),
                    String::new(),
                )
            } else {
                (
                    luna_desktop_policy::AuditKind::Verify,
                    delivery.to_string(),
                    String::new(),
                )
            }
        }
    };
    luna_desktop_policy::audit::record(
        &ctx.root,
        ctx.session_id.as_deref(),
        &luna_desktop_policy::AuditEntry {
            kind,
            command: req.command.clone(),
            app: req.app.clone(),
            ref_text: req.ref_text.clone(),
            tier: Some(tier.as_str().to_string()),
            outcome,
            detail,
        },
    );
}

/// Text for the interactive approval prompt (stderr). States the
/// app, the action, the ref, and the risk — never on-screen content.
pub fn describe_approval(request: &ApprovalRequest) -> String {
    format!(
        "Luna Desktop approval required\n  action: {} ({} risk)\n  app: {}\n  approval id: {}\n  {}\nApprove? [y] once · [s] for session · [a] always (saved in policy.toml) · [n] deny",
        request.command,
        request.tier.as_str(),
        request.app,
        request.id,
        request.description
    )
}

/// The policy engine for tests: a default engine on a temp root.
#[cfg(test)]
pub fn test_engine(root: &std::path::Path) -> std::sync::Arc<PolicyEngine> {
    std::sync::Arc::new(PolicyEngine::load(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_blocks_physical() {
        let policy = InteractionPolicy::headless();
        assert!(!policy.allows("drag"));
        assert!(!policy.allows("clipboard-set"));
        assert!(policy.allows("click"));
        assert!(InteractionPolicy::headed().allows("drag"));
    }
}
