//! Human-readable audit log: one line per observation, action,
//! policy decision, and verification outcome, with timestamps.
//!
//! Per session: `<state root>/sessions/<id>/audit.log`. Global:
//! `<state root>/audit.log`. Entries are append-only; history is
//! never rewritten. Every line is run through value-based redaction
//! before it is written, so a secret can never leak into the log
//! through a value that slipped into a message.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

/// Kinds of audit entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditKind {
    /// A policy decision (allowed / denied / approved).
    Policy,
    /// An observation (snapshot, find, get, screenshot, lists).
    Observe,
    /// An action that changes desktop state.
    Action,
    /// A verification outcome after an action.
    Verify,
    /// An approval event (requested / granted / consumed).
    Approval,
    /// A Luna Relay event (session start/end, watcher join/leave,
    /// pause, resume, stop, link issue/renew/expiry).
    Relay,
}

impl AuditKind {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Observe => "observe",
            Self::Action => "action",
            Self::Verify => "verify",
            Self::Approval => "approval",
            Self::Relay => "relay",
        }
    }
}

/// One audit entry. Carries no secret values: commands, apps, refs,
/// tiers, and outcomes only — never typed text, clipboard content,
/// or argument values.
#[derive(Clone, Debug)]
pub struct AuditEntry {
    /// Entry kind.
    pub kind: AuditKind,
    /// Command (effective form, e.g. `sandbox:exec`).
    pub command: String,
    /// App targeted, if any.
    pub app: Option<String>,
    /// Ref targeted, if any.
    pub ref_text: Option<String>,
    /// Risk tier, if known.
    pub tier: Option<String>,
    /// Outcome: `allowed`, `denied`, `ok`, `error:CODE`,
    /// `delivered_verified`, …
    pub outcome: String,
    /// Free-text detail (redacted before writing).
    pub detail: String,
}

impl AuditEntry {
    /// Render one human-readable line (without the trailing newline).
    pub fn render(&self) -> String {
        let mut line = format!("[{}] {} {}", utc_now(), self.kind.as_str(), self.outcome);
        line.push_str(&format!(" command={}", self.command));
        if let Some(app) = &self.app {
            line.push_str(&format!(" app={app}"));
        }
        if let Some(ref_text) = &self.ref_text {
            line.push_str(&format!(" ref={ref_text}"));
        }
        if let Some(tier) = &self.tier {
            line.push_str(&format!(" tier={tier}"));
        }
        if !self.detail.is_empty() {
            line.push_str(&format!(" {}", self.detail));
        }
        crate::redact::redact_text(&line)
    }
}

/// Append an entry to the global audit log and, when a session is
/// active, to that session's audit log. Append-only; failures are
/// ignored (logging must never break the action it records).
pub fn record(root: &Path, session_id: Option<&str>, entry: &AuditEntry) {
    let line = entry.render();
    append_line(&root.join("audit.log"), &line);
    if let Some(id) = session_id {
        append_line(&root.join("sessions").join(id).join("audit.log"), &line);
    }
}

/// Append one line to a log file (creating parent dirs, 0600).
fn append_line(path: &Path, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let mut file = match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => file,
        Err(_) => return,
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let _ = writeln!(file, "{line}");
    let _ = file.sync_all();
}

/// Read the audit log lines for a session (or the global log when
/// no session is given). Returns an empty vec when there is no log.
pub fn read_log(root: &Path, session_id: Option<&str>) -> Vec<String> {
    let path = match session_id {
        Some(id) => root.join("sessions").join(id).join("audit.log"),
        None => root.join("audit.log"),
    };
    std::fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Current UTC time as RFC 3339 (`2026-11-29T21:03:11Z`).
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc(secs)
}

/// Format epoch seconds as UTC RFC 3339 (civil-date algorithm).
pub fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days since the epoch to (year, month, day).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_format_known_date() {
        // 2026-11-29T00:00:00Z.
        assert_eq!(format_utc(1_795_910_400), "2026-11-29T00:00:00Z");
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn audit_log_appends_and_reads_back() {
        let root = std::env::temp_dir().join(format!("luna-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let entry = AuditEntry {
            kind: AuditKind::Policy,
            command: "click".to_string(),
            app: Some("FixtureApp".to_string()),
            ref_text: Some("@sabc:e1".to_string()),
            tier: Some("medium".to_string()),
            outcome: "allowed".to_string(),
            detail: String::new(),
        };
        record(&root, Some("run-1"), &entry);
        record(&root, Some("run-1"), &entry);
        let session_lines = read_log(&root, Some("run-1"));
        assert_eq!(session_lines.len(), 2);
        assert!(session_lines[0].contains("policy allowed command=click"));
        assert!(session_lines[0].contains("app=FixtureApp"));
        assert!(session_lines[0].contains("ref=@sabc:e1"));
        assert!(session_lines[0].contains("tier=medium"));
        let global_lines = read_log(&root, None);
        assert_eq!(global_lines.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn audit_lines_never_carry_secrets() {
        let root = std::env::temp_dir().join(format!("luna-audit-secret-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let entry = AuditEntry {
            kind: AuditKind::Action,
            command: "type".to_string(),
            app: Some("FixtureApp".to_string()),
            ref_text: None,
            tier: Some("medium".to_string()),
            outcome: "ok".to_string(),
            detail: "value=sk-live-4eC39HqLyjWDarjtT1zdp7dc".to_string(),
        };
        record(&root, None, &entry);
        let lines = read_log(&root, None);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].contains("sk-live"), "secret leaked: {}", lines[0]);
        assert!(lines[0].contains("[REDACTED]"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
