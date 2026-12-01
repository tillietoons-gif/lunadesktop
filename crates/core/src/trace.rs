//! Trace: JSONL, one file per process segment, first line `trace.meta`.
//!
//! Caps: file ≤64 MiB, event ≤1 MiB, per-session budget 32 MiB /
//! 100,000 events. Full artifacts: 128 MiB / 200 screenshots / 64 MiB
//! refmaps. `trace show` default limit is 500 events.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::LunaError;
use crate::state::create_dir_private;

/// Maximum size of one trace file (64 MiB).
pub const TRACE_FILE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum size of one trace event (1 MiB).
pub const TRACE_EVENT_MAX_BYTES: usize = 1024 * 1024;
/// Per-session trace budget (32 MiB).
pub const TRACE_SESSION_BUDGET_BYTES: u64 = 32 * 1024 * 1024;
/// Per-session event budget (100,000 events).
pub const TRACE_SESSION_MAX_EVENTS: usize = 100_000;
/// Default `trace show` limit.
pub const TRACE_SHOW_DEFAULT_LIMIT: usize = 500;

/// Trace file for one process segment.
pub struct TraceWriter {
    /// Path of the trace file.
    pub path: PathBuf,
    /// Events written in this segment.
    pub events: usize,
}

impl TraceWriter {
    /// Open (or create) the trace file for this process segment.
    /// The first line of a new file is `trace.meta`.
    pub fn open(root: &Path, session_id: Option<&str>) -> Result<Self, LunaError> {
        let dir = match session_id {
            Some(id) => root.join("sessions").join(id).join("trace"),
            None => root.join("trace"),
        };
        create_dir_private(&dir)?;
        let path = dir.join(format!("segment-{}.jsonl", std::process::id()));
        let is_new = !path.exists();
        if is_new {
            let meta = serde_json::json!({
                "kind": "trace.meta",
                "version": "1.0",
                "pid": std::process::id(),
                "session": session_id,
            });
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| LunaError::internal(format!("cannot open trace file: {e}")))?;
            let _ = writeln!(file, "{}", serde_json::to_string(&meta).unwrap_or_default());
        }
        Ok(Self { path, events: 0 })
    }

    /// Append one event, enforcing the per-event and per-file caps.
    /// Events over the cap are dropped (never truncated mid-JSON).
    pub fn append(&mut self, event: &Value) -> Result<bool, LunaError> {
        if self.events >= TRACE_SESSION_MAX_EVENTS {
            return Ok(false);
        }
        let line = serde_json::to_string(event)
            .map_err(|e| LunaError::internal(format!("cannot serialise trace event: {e}")))?;
        if line.len() > TRACE_EVENT_MAX_BYTES {
            return Ok(false);
        }
        let size = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size + line.len() as u64 > TRACE_FILE_MAX_BYTES {
            return Ok(false);
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| LunaError::internal(format!("cannot open trace file: {e}")))?;
        if writeln!(file, "{line}").is_err() {
            return Ok(false);
        }
        self.events += 1;
        Ok(true)
    }
}

/// Read trace events from a file, newest-first capped at `limit`.
pub fn read_trace(path: &Path, limit: usize) -> Result<Vec<Value>, LunaError> {
    let text = fs::read_to_string(path)
        .map_err(|e| LunaError::internal(format!("cannot read trace file: {e}")))?;
    let mut events: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    events.reverse();
    events.truncate(limit);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_round_trip() {
        let root = std::env::temp_dir().join(format!("luna-trace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut writer = TraceWriter::open(&root, None).expect("open");
        assert!(
            writer
                .append(&serde_json::json!({"kind": "command", "command": "status"}))
                .expect("append")
        );
        let events = read_trace(&writer.path, TRACE_SHOW_DEFAULT_LIMIT).expect("read");
        assert!(
            events
                .iter()
                .any(|e| e.get("kind").and_then(|k| k.as_str()) == Some("command"))
        );
        let _ = fs::remove_dir_all(&root);
    }
}
