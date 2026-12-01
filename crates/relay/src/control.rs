//! Host-side relay control (R2–R3): the `RelayControl`
//! implementation the remote server calls when a viewer pairs,
//! watches, pauses, resumes, or stops — plus, in R3, points,
//! takes timed control, acts through Luna's policy choke point,
//! and hands back. It owns the pairing/link/pause/grant/control
//! files and writes every event to Luna's audit log (the existing
//! `crates/policy` audit log — no second format). Tokens and
//! pairing codes are never written to the log, only device ids
//! and outcomes. Typed text and clipboard values are never
//! written to the log either.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use luna_desktop_core::error::{Disposition, Envelope, ErrorCode, LunaError};
use luna_desktop_policy::audit::{AuditEntry, AuditKind};
use luna_desktop_remote::RelayControl;
use serde_json::{Value, json};

use crate::grants;
use crate::handover::{self, ControlSession};
use crate::links;
use crate::point;
use crate::session::{read_active, remove_active};

/// Audit one relay event to the global audit log.
pub fn audit_relay(root: &Path, event: &str, detail: &str) {
    let entry = AuditEntry {
        kind: AuditKind::Relay,
        command: "relay".to_string(),
        app: None,
        ref_text: None,
        tier: None,
        outcome: event.to_string(),
        detail: detail.to_string(),
    };
    luna_desktop_policy::audit::record(root, None, &entry);
}

/// Host-side control for one relay session.
pub struct HostControl {
    root: PathBuf,
}

impl HostControl {
    pub fn new(root: &Path) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_path_buf(),
        })
    }
}

/// Ref actions a viewer may drive through `relay.control`, by
/// Luna command name. They go through the normal dispatch (policy
/// choke point, input lease, pause gate) with the viewer as the
/// named agent — exactly like Luna's own actions.
const REF_ACTIONS: &[&str] = &[
    "click",
    "double-click",
    "triple-click",
    "right-click",
    "type",
    "set-value",
    "clear",
    "focus",
    "select",
    "toggle",
    "check",
    "uncheck",
    "expand",
    "collapse",
    "scroll",
    "scroll-to",
    "hover",
    "drag",
];

/// Dispatch-only viewer actions (no XTest fallback): they only
/// make sense through Luna's adapter / policy, never as raw
/// coordinates. High-risk ones (`clipboard-set`,
/// `open-system-surface`) need an approval, enforced by the same
/// `authorize` Luna uses — a denial comes back with the pending
/// approval id and the action does not run.
const DISPATCH_ONLY_ACTIONS: &[&str] = &[
    "clipboard-set",
    "clipboard-clear",
    "open-system-surface",
    "close-app",
    "launch",
];

/// Coordinate actions: tried through dispatch first (the mock
/// adapter answers them; a real adapter may not), and only when
/// the adapter honestly cannot do them does the relay fall back
/// to its own XTest driver — after policy already passed inside
/// dispatch. A `POLICY_DENIED` from dispatch never falls back.
const COORDINATE_ACTIONS: &[&str] = &["mouse-move", "mouse-click", "mouse-wheel", "press"];

/// Error codes that mean "the adapter cannot do this at all", so
/// the XTest fallback may run. Anything else (policy, bad ref,
/// bad args) is a real refusal and is returned as-is.
fn adapter_cannot(code: &str) -> bool {
    matches!(
        code,
        "ACTION_NOT_SUPPORTED" | "PLATFORM_NOT_SUPPORTED" | "PERM_DENIED"
    )
}

fn error_envelope(code: ErrorCode, message: String) -> Envelope {
    Envelope::err(
        "relay",
        &LunaError::new(code, message, Disposition::not_delivered_unsafe()),
    )
}

impl RelayControl for HostControl {
    fn pair(&self, code: &str, device_id: &str) -> Result<String, String> {
        links::pair_device(&self.root, code, device_id)
    }

    fn validate_watch(&self, token: Option<&str>) -> Result<String, String> {
        match token {
            Some(token) => links::validate_token(&self.root, token),
            None => Err(
                "this relay needs a watch link — pair with the host's pairing code first"
                    .to_string(),
            ),
        }
    }

    fn pause(&self, by: &str) -> Result<(), String> {
        luna_desktop_core::pause::set_paused(&self.root, true, by);
        Ok(())
    }

    fn resume(&self, by: &str) -> Result<(), String> {
        let _ = by;
        luna_desktop_core::pause::set_paused(&self.root, false, "");
        Ok(())
    }

    fn is_paused(&self) -> bool {
        luna_desktop_core::pause::is_paused(&self.root)
    }

    fn request_stop(&self, by: &str) {
        // Audit detail spells the actor out as separate words:
        // "by=viewer:e2e-manual" would be redacted as password-like
        // (the ':' counts as a strong symbol) and the log would
        // lose who stopped the relay.
        let who = match by.strip_prefix("viewer:") {
            Some(device) => format!("viewer device={device}"),
            None => by.to_string(),
        };
        audit_relay(&self.root, "stop", &format!("by={who}"));
        // Same host-stop as `relay stop`: kill the server, ffmpeg,
        // and indicator pids, remove the indicator, then exit.
        // This runs on a connection thread; exiting the process is
        // how the relay ends (mirrors the on-screen indicator's
        // Stop button, which also exits the process).
        if let Some(info) = read_active(&self.root) {
            for pid in [info.pid, info.ffmpeg_pid, info.indicator_pid] {
                if pid > 0 && pid != std::process::id() {
                    let _ = std::process::Command::new("kill")
                        .arg(pid.to_string())
                        .output();
                }
            }
        }
        remove_active(&self.root);
        std::process::exit(0);
    }

    fn audit(&self, event: &str, detail: &str) {
        audit_relay(&self.root, event, detail);
    }

    fn point(&self, device: &str, x: i64, y: i64, label: &str) -> Result<(), String> {
        let made = point::write_point(&self.root, device, x, y, label)?;
        audit_relay(
            &self.root,
            "point",
            &format!("device={device} x={} y={}", made.x, made.y),
        );
        Ok(())
    }

    fn take_control(&self, device: &str) -> Result<Value, String> {
        let session = handover::take_control(&self.root, device)?;
        Ok(control_session_json(&session))
    }

    fn hand_back(&self, device: &str) -> Result<Value, String> {
        let session = handover::hand_back(&self.root, device)?;
        Ok(control_session_json(&session))
    }

    fn execute_control(
        &self,
        device: &str,
        request: &Value,
        dispatch: &dyn Fn(&Value) -> Envelope,
    ) -> Envelope {
        let action = request
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let approval_id = request
            .get("approval_id")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // The holder check is the gate: no live control session
        // for this device means no viewer action at all — not
        // even a harmless-looking one. Expiry is enforced here
        // too (current_control releases an expired session).
        let session = match handover::current_control(&self.root) {
            Some(session) if session.holder_device == device => session,
            Some(session) => {
                audit_relay(
                    &self.root,
                    "control-refused",
                    &format!(
                        "device={device} action={action} reason=held_by_{}",
                        session.holder_device
                    ),
                );
                return error_envelope(
                    ErrorCode::ActionFailed,
                    format!(
                        "control is held by device {} — wait for hand-back, expiry, or a host take-over",
                        session.holder_device
                    ),
                );
            }
            None => {
                audit_relay(
                    &self.root,
                    "control-refused",
                    &format!("device={device} action={action} reason=no_live_control"),
                );
                return error_envelope(
                    ErrorCode::ActionFailed,
                    "no live control session for this device — take control first (relay.control-take, needs a host grant)".to_string(),
                );
            }
        };
        let agent_id = handover::viewer_agent(device);
        let outcome = self.run_viewer_action(
            &session,
            &agent_id,
            &action,
            request,
            dispatch,
            &approval_id,
        );
        let code = outcome
            .error
            .as_ref()
            .map(|e| e.code.clone())
            .unwrap_or_else(|| "ok".to_string());
        audit_relay(
            &self.root,
            "control-action",
            &format!("device={device} action={action} outcome={code}"),
        );
        outcome
    }
}

fn control_session_json(session: &ControlSession) -> Value {
    json!({
        "holder_device": session.holder_device,
        "agent_id": session.agent_id,
        "window": session.window,
        "grant_id": session.grant_id,
        "taken_at": session.taken_at,
        "expires_at": session.expires_at,
    })
}

impl HostControl {
    /// Run one viewer action, already gated on a live control
    /// session. Ref and dispatch-only actions go through the
    /// normal dispatch (policy, lease, pause exemption for the
    /// holder). Coordinate actions try dispatch first and fall
    /// back to XTest only when the adapter honestly cannot do
    /// them. `type-text` has no dispatch equivalent, so it gets
    /// its policy check directly from the engine and then XTest.
    fn run_viewer_action(
        &self,
        session: &ControlSession,
        agent_id: &str,
        action: &str,
        request: &Value,
        dispatch: &dyn Fn(&Value) -> Envelope,
        approval_id: &Option<String>,
    ) -> Envelope {
        if REF_ACTIONS.contains(&action) {
            let Some(reference) = request.get("ref").and_then(|v| v.as_str()) else {
                return error_envelope(
                    ErrorCode::InvalidArgs,
                    format!("viewer action {action} needs a ref (e.g. @snapshot:e1)"),
                );
            };
            let mut args: Vec<Value> = vec![json!(reference)];
            if let Some(text) = request.get("text").and_then(|v| v.as_str()) {
                args.push(json!("--value"));
                args.push(json!(text));
            }
            if let Some(x) = request.get("x").and_then(|v| v.as_i64()) {
                args.push(json!("--x"));
                args.push(json!(x));
            }
            if let Some(y) = request.get("y").and_then(|v| v.as_i64()) {
                args.push(json!("--y"));
                args.push(json!(y));
            }
            return self.dispatch_as_viewer(dispatch, action, args, agent_id, approval_id);
        }
        if DISPATCH_ONLY_ACTIONS.contains(&action) {
            let mut args: Vec<Value> = Vec::new();
            match action {
                "clipboard-set" => {
                    let Some(text) = request.get("text").and_then(|v| v.as_str()) else {
                        return error_envelope(
                            ErrorCode::InvalidArgs,
                            "clipboard-set needs text".to_string(),
                        );
                    };
                    args.push(json!("--value"));
                    args.push(json!(text));
                }
                "open-system-surface" | "close-app" | "launch" => {
                    let Some(target) = request.get("target").and_then(|v| v.as_str()) else {
                        return error_envelope(
                            ErrorCode::InvalidArgs,
                            format!("{action} needs a target"),
                        );
                    };
                    args.push(json!(target));
                }
                _ => {}
            }
            return self.dispatch_as_viewer(dispatch, action, args, agent_id, approval_id);
        }
        if COORDINATE_ACTIONS.contains(&action) {
            let mut args: Vec<Value> = Vec::new();
            match action {
                "mouse-move" | "mouse-click" => {
                    let (Some(x), Some(y)) = (
                        request.get("x").and_then(|v| v.as_i64()),
                        request.get("y").and_then(|v| v.as_i64()),
                    ) else {
                        return error_envelope(
                            ErrorCode::InvalidArgs,
                            format!("{action} needs x and y coordinates"),
                        );
                    };
                    args.push(json!("--x"));
                    args.push(json!(x));
                    args.push(json!("--y"));
                    args.push(json!(y));
                    if action == "mouse-click"
                        && let Some(button) = request.get("button").and_then(|v| v.as_str())
                    {
                        args.push(json!("--button"));
                        args.push(json!(button));
                    }
                }
                "mouse-wheel" => {
                    args.push(json!("--dx"));
                    args.push(json!(
                        request.get("dx").and_then(|v| v.as_i64()).unwrap_or(0)
                    ));
                    args.push(json!("--dy"));
                    args.push(json!(
                        request.get("dy").and_then(|v| v.as_i64()).unwrap_or(0)
                    ));
                }
                "press" => {
                    let Some(key) = request.get("key").and_then(|v| v.as_str()) else {
                        return error_envelope(
                            ErrorCode::InvalidArgs,
                            "press needs a key".to_string(),
                        );
                    };
                    args.push(json!(key));
                }
                _ => unreachable!(),
            }
            let envelope = self.dispatch_as_viewer(dispatch, action, args, agent_id, approval_id);
            if envelope.ok {
                return envelope;
            }
            // Policy, bad args, and bad refs are real refusals:
            // only an adapter that cannot do the action at all
            // falls through to the relay's own XTest driver.
            let code = envelope
                .error
                .as_ref()
                .map(|e| e.code.as_str())
                .unwrap_or("");
            if !adapter_cannot(code) {
                return envelope;
            }
            return self.xtest_coordinate(session, action, request);
        }
        if action == "type-text" {
            let Some(text) = request.get("text").and_then(|v| v.as_str()) else {
                return error_envelope(ErrorCode::InvalidArgs, "type-text needs text".to_string());
            };
            // No Luna command types at the focus without a ref, so
            // the policy check runs directly against the engine —
            // the same engine, the same policy file, the same
            // approval store Luna's own dispatch uses.
            if let Err(envelope) = self.check_type_policy(approval_id) {
                return envelope;
            }
            return match crate::xtest::type_text(&session.display, text) {
                Ok(()) => Envelope::ok(
                    "relay",
                    json!({
                        "delivery": "delivered_unverified",
                        "action": "type-text",
                        "input_path": "relay-xtest",
                        "chars": text.chars().count(),
                    }),
                ),
                Err(reason) => error_envelope(ErrorCode::ActionFailed, reason),
            };
        }
        error_envelope(
            ErrorCode::InvalidArgs,
            format!(
                "viewer action {action} is not allowed from the viewer (only click / type / mouse / key / clipboard / system-surface actions, after relay.control-take)"
            ),
        )
    }

    /// Dispatch one Luna command as the viewer agent (the server
    /// sets `agent_id` itself — a viewer message cannot spoof
    /// another agent). The approval id travels the same way Luna's
    /// own second-call approvals do.
    fn dispatch_as_viewer(
        &self,
        dispatch: &dyn Fn(&Value) -> Envelope,
        command: &str,
        args: Vec<Value>,
        agent_id: &str,
        approval_id: &Option<String>,
    ) -> Envelope {
        let mut req = json!({
            "command": command,
            "args": args,
            "agent_id": agent_id,
        });
        if let Some(id) = approval_id {
            req["approval_id"] = json!(id);
        }
        dispatch(&req)
    }

    /// Policy check for `type-text` (no dispatch equivalent):
    /// the engine's decision, with the approval consumed when the
    /// viewer supplies one. Denials and approval requests are
    /// returned as `POLICY_DENIED` envelopes, exactly as
    /// `authorize` returns them for Luna.
    fn check_type_policy(&self, approval_id: &Option<String>) -> Result<(), Envelope> {
        use luna_desktop_policy::engine::{ActionRequest, Decision};
        let engine = luna_desktop_policy::PolicyEngine::load(&self.root);
        let req = ActionRequest {
            command: "type".to_string(),
            app: None,
            window: None,
            ref_text: None,
        };
        match engine.decide(&req) {
            Decision::Allowed => Ok(()),
            Decision::Denied { reason } => Err(policy_denied_envelope(&reason, None)),
            Decision::NeedsApproval { request } => {
                if let Some(id) = approval_id
                    && engine.consume_approval(id, &req)
                {
                    return Ok(());
                }
                Err(policy_denied_envelope(
                    &format!("high-risk action needs approval: {}", request.description),
                    Some(&request.id),
                ))
            }
        }
    }

    /// XTest fallback for a coordinate action the adapter could
    /// not do. Policy already passed inside dispatch, so this
    /// only drives the input — it never re-decides policy.
    fn xtest_coordinate(
        &self,
        session: &ControlSession,
        action: &str,
        request: &Value,
    ) -> Envelope {
        let display = &session.display;
        let result = match action {
            "mouse-move" => {
                let (x, y) = (
                    request.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                    request.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                );
                crate::xtest::move_to(display, x, y)
            }
            "mouse-click" => {
                let (x, y) = (
                    request.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                    request.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                );
                let button = match request.get("button").and_then(|v| v.as_str()) {
                    Some("right") => 3,
                    Some("middle") => 2,
                    _ => 1,
                };
                crate::xtest::click_at(display, x, y, button)
            }
            "mouse-wheel" => {
                // XTest has no wheel event in this helper: buttons
                // 4/5 are wheel up/down. A zero delta is a no-op
                // success only when the caller asked for nothing.
                let dy = request.get("dy").and_then(|v| v.as_i64()).unwrap_or(0);
                if dy == 0 {
                    Ok(())
                } else {
                    let button = if dy < 0 { 4 } else { 5 };
                    let (x, y) = crate::cursor::pointer_position(display).unwrap_or((0, 0));
                    crate::xtest::click_at(display, i64::from(x), i64::from(y), button)
                }
            }
            "press" => {
                let key = request.get("key").and_then(|v| v.as_str()).unwrap_or("");
                crate::xtest::press_key(display, key)
            }
            _ => {
                return error_envelope(
                    ErrorCode::InvalidArgs,
                    format!("no XTest path for {action}"),
                );
            }
        };
        match result {
            Ok(()) => Envelope::ok(
                "relay",
                json!({
                    "delivery": "delivered_unverified",
                    "action": action,
                    "input_path": "relay-xtest",
                }),
            ),
            Err(reason) => error_envelope(ErrorCode::ActionFailed, reason),
        }
    }
}

/// A `POLICY_DENIED` envelope in the same shape `authorize`
/// returns: reason + tier + approval details when one is pending.
fn policy_denied_envelope(reason: &str, approval_id: Option<&str>) -> Envelope {
    let mut details = json!({
        "app": "*",
        "command": "type",
        "tier": "medium",
        "reason": reason,
    });
    if let Some(id) = approval_id {
        details["approval_required"] = json!(true);
        details["approval_id"] = json!(id);
    }
    Envelope::err(
        "relay",
        &LunaError::new(
            ErrorCode::PolicyDenied,
            format!("policy denied type: {reason}"),
            Disposition::not_delivered_unsafe(),
        )
        .with_details(details),
    )
}

/// Issue a watch link for the host CLI (`relay link`): a token for
/// the host's own handoff, expiring per policy. The token itself is
/// returned (the CLI prints the full URL once); only the device id
/// and expiry go to the audit log.
pub fn issue_host_link(root: &Path) -> Result<(String, u64), LunaError> {
    let expiry = links::link_expiry_secs(root);
    let token = links::issue_link(root, "host", expiry)?;
    let expires_at = links::read_links(root)
        .links
        .into_iter()
        .find(|link| link.token == token)
        .map(|link| link.expires_at)
        .unwrap_or(0);
    audit_relay(
        root,
        "link-issued",
        &format!("device=host expires_at={expires_at}"),
    );
    Ok((token, expires_at))
}

/// Renew a live watch link for the host CLI (`relay link --renew`).
/// Refuses when no relay session is live (links are renewable
/// while live only) and when the link is already expired.
pub fn renew_host_link(root: &Path, token: &str) -> Result<u64, String> {
    match read_active(root) {
        Some(info) if crate::session::session_alive(&info) => {}
        _ => return Err("no relay session is live — links are renewable while live only".into()),
    }
    let renewed = links::renew_link(root, token)?;
    audit_relay(
        root,
        "link-renewed",
        &format!(
            "device={} expires_at={}",
            renewed.device_id, renewed.expires_at
        ),
    );
    Ok(renewed.expires_at)
}

/// Host grant of viewer control (`relay grant --device <id>`).
pub fn grant_host_control(
    root: &Path,
    device: &str,
    secs: u64,
    window: Option<&str>,
) -> Result<grants::ControlGrant, String> {
    let grant = grants::grant_control(root, device, secs, window)?;
    audit_relay(
        root,
        "control-granted",
        &format!(
            "device={device} grant={} expires_at={} window={}",
            grant.id,
            grant.expires_at,
            grant
                .window
                .clone()
                .unwrap_or_else(|| "relay-desktop".to_string())
        ),
    );
    Ok(grant)
}

/// Host revocation (`relay revoke --device <id>`): revokes the
/// grant and ends a live control session for that device at once.
pub fn revoke_host_control(root: &Path, device: &str) -> Vec<grants::ControlGrant> {
    let revoked = grants::revoke_control(root, device);
    handover::end_control_for_device(root, device);
    if !revoked.is_empty() {
        audit_relay(
            root,
            "control-revoked",
            &format!("device={device} grants={}", revoked.len()),
        );
    }
    revoked
}

/// Host take-over (`relay takeover`): take control back instantly.
pub fn takeover_host_control(root: &Path) -> Option<ControlSession> {
    handover::takeover(root)
}
