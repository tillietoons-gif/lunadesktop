//! Shared, redacted event stream (N8): every dispatch outcome the
//! daemon sees is appended to `<root>/events.jsonl` as one redacted
//! JSON object per line — command, agent, session, outcome, delivery
//! — so several agents can follow what the others did without
//! reading each other's traces. Values are never recorded: only
//! command names, refs, apps, and outcomes. The file is capped at
//! 10,000 lines (oldest dropped).

use serde_json::{Value, json};

use crate::error::Envelope;

/// Maximum lines kept in the event stream.
pub const EVENTS_MAX_LINES: usize = 10_000;

/// Path of the shared event stream.
pub fn events_path(root: &std::path::Path) -> std::path::PathBuf {
    root.join("events.jsonl")
}

/// Append one redacted event for a finished dispatch. Best effort:
/// a failure to record never fails the action itself.
pub fn record_event(
    root: &std::path::Path,
    agent_id: Option<&str>,
    command: &str,
    envelope: &Envelope,
) {
    let event = build_event(agent_id, command, envelope);
    let line = match serde_json::to_string(&event) {
        Ok(line) => line,
        Err(_) => return,
    };
    let path = events_path(root);
    let mut existing = std::fs::read_to_string(&path).unwrap_or_default();
    if !existing.is_empty() && !existing.ends_with('\n') {
        existing.push('\n');
    }
    existing.push_str(&line);
    existing.push('\n');
    // Cap: keep only the newest lines.
    let lines: Vec<&str> = existing.lines().collect();
    let kept: Vec<&str> = if lines.len() > EVENTS_MAX_LINES {
        lines[lines.len() - EVENTS_MAX_LINES..].to_vec()
    } else {
        lines
    };
    let text = kept.join("\n") + "\n";
    let _ = crate::state::write_atomic(&path, text.as_bytes());
}

/// Build the event object for one envelope (no argument values).
pub fn build_event(agent_id: Option<&str>, command: &str, envelope: &Envelope) -> Value {
    let outcome = match &envelope.error {
        Some(error) => json!({"ok": false, "code": error.code}),
        None => {
            let delivery = envelope
                .data
                .as_ref()
                .and_then(|d| d.get("delivery"))
                .and_then(|v| v.as_str())
                .unwrap_or("ok");
            json!({"ok": true, "delivery": delivery})
        }
    };
    let mut event = json!({
        "command": command,
        "outcome": outcome,
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    });
    if let Some(agent) = agent_id {
        event["agent_id"] = json!(agent);
    }
    if let Some(session) = &envelope.data
        && let Some(id) = session.get("session").and_then(|s| s.get("id"))
    {
        event["session"] = id.clone();
    }
    event
}

/// Read the newest `limit` events (oldest first).
pub fn read_events(root: &std::path::Path, limit: usize) -> Vec<Value> {
    let text = std::fs::read_to_string(events_path(root)).unwrap_or_default();
    let mut events: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if events.len() > limit {
        events = events.split_off(events.len() - limit);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LunaError;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-events-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create tmp root");
        root
    }

    #[test]
    fn records_and_reads_redacted_events() {
        let root = tmp_root("a");
        let ok = Envelope::ok("click", json!({"delivery": "delivered_verified"}));
        record_event(&root, Some("agent-a"), "click", &ok);
        let err = Envelope::err(
            "click",
            &LunaError::closed(crate::error::ErrorCode::PolicyDenied, "denied"),
        );
        record_event(&root, Some("agent-b"), "click", &err);
        let events = read_events(&root, 10);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["agent_id"], json!("agent-a"));
        assert_eq!(
            events[0]["outcome"]["delivery"],
            json!("delivered_verified")
        );
        assert_eq!(events[1]["outcome"]["code"], json!("POLICY_DENIED"));
        // No argument values ever leak into an event.
        assert!(events[0].get("args").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
