//! Recorder / replay (Phase 6, N4): record a session into a
//! readable, editable script, and replay that script as a test.
//!
//! A recorded script is a task file (the same JSON the built-in
//! task loop runs): `snapshot` steps, `action` steps that address
//! elements by stable identity (role / name / description /
//! window / app — never by snapshot ref, which is only valid for
//! one snapshot), `verify` steps with expected element fields,
//! and `wait` steps. Scripts live under
//! `<state root>/recordings/<name>.json` and are plain JSON, so
//! the user can read and edit them by hand.
//!
//! Recording hooks into the central dispatch: after a command
//! succeeds, [`maybe_record`] appends one script step. Replay
//! goes through the same task loop — and therefore the same
//! policy choke point (`core::policy::authorize`) and the same
//! ref-action pipeline — as every other surface. There is no
//! side door: a replayed high-risk step without an approval id
//! is denied, and a replayed action against a changed UI fails
//! honestly with the step and the error that stopped it.
//!
//! Values typed during recording are stored in the script only
//! when they are not secret-shaped; a secret-shaped value is
//! replaced by `"value_redacted": true` and the step must be
//! edited before replay.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::error::LunaError;
use crate::policy::saved_ref_for;
use crate::state;

/// Subdirectory of the state root holding recordings.
pub const RECORDINGS_DIR: &str = "recordings";
/// The in-progress recording, while `record start` is active.
const ACTIVE_FILE: &str = "active.json";
/// Marker file a replay creates so its own dispatches are not
/// recorded back into the active recording.
const REPLAY_GUARD: &str = ".replaying";

/// Directory holding recordings for this state root.
pub fn recordings_dir(root: &Path) -> PathBuf {
    root.join(RECORDINGS_DIR)
}

/// Path of the in-progress recording, if one is active.
pub fn active_path(root: &Path) -> PathBuf {
    recordings_dir(root).join(ACTIVE_FILE)
}

/// Whether a recording is currently active.
pub fn is_recording(root: &Path) -> bool {
    active_path(root).exists()
}

/// Whether a replay is currently running (its dispatches must
/// not be recorded).
pub fn replay_guard_active(root: &Path) -> bool {
    recordings_dir(root).join(REPLAY_GUARD).exists()
}

/// Create the replay guard for the duration of a replay run.
pub fn create_replay_guard(root: &Path) -> Result<(), LunaError> {
    let dir = recordings_dir(root);
    state::create_dir_private(&dir)?;
    state::write_atomic(&dir.join(REPLAY_GUARD), b"replaying")
}

/// Remove the replay guard.
pub fn remove_replay_guard(root: &Path) {
    let _ = std::fs::remove_file(recordings_dir(root).join(REPLAY_GUARD));
}

/// A recording name is safe to use as a file name.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// File name for a finished recording.
pub fn script_path(root: &Path, name: &str) -> Result<PathBuf, LunaError> {
    if !valid_name(name) {
        return Err(LunaError::invalid_args(format!(
            "recording name '{name}' is not valid (use 1-64 letters, digits, '-' or '_')"
        )));
    }
    Ok(recordings_dir(root).join(format!("{name}.json")))
}

/// Start a recording. Fails if one is already active.
pub fn start_recording(root: &Path, name: &str, app: Option<&str>) -> Result<Value, LunaError> {
    if !valid_name(name) {
        return Err(LunaError::invalid_args(format!(
            "recording name '{name}' is not valid (use 1-64 letters, digits, '-' or '_')"
        )));
    }
    let dir = recordings_dir(root);
    state::create_dir_private(&dir)?;
    let active = active_path(root);
    if active.exists() {
        return Err(LunaError::invalid_args(
            "a recording is already active; stop it with `record stop` first",
        ));
    }
    let started_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut doc = json!({
        "name": name,
        "started_at_ms": started_at,
        "steps": [],
    });
    if let Some(app) = app {
        doc["app"] = json!(app);
    }
    state::write_atomic(
        &active,
        serde_json::to_vec_pretty(&doc)
            .map_err(|e| LunaError::internal(format!("cannot serialise recording: {e}")))?
            .as_slice(),
    )?;
    Ok(json!({"recording": name, "active": true, "app": app}))
}

/// Stop the active recording and save it as a finished script.
pub fn stop_recording(root: &Path) -> Result<Value, LunaError> {
    let active = active_path(root);
    let text = std::fs::read_to_string(&active).map_err(|_| {
        LunaError::invalid_args("no recording is active; start one with `record start`")
    })?;
    let doc: Value = serde_json::from_str(&text)
        .map_err(|e| LunaError::internal(format!("active recording is not valid JSON: {e}")))?;
    let name = doc
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("recording")
        .to_string();
    let steps = doc
        .get("steps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let path = script_path(root, &name)?;
    state::write_atomic(
        &path,
        serde_json::to_vec_pretty(&doc)
            .map_err(|e| LunaError::internal(format!("cannot serialise recording: {e}")))?
            .as_slice(),
    )?;
    let _ = std::fs::remove_file(&active);
    Ok(json!({
        "recording": name,
        "path": path.to_string_lossy(),
        "steps": steps.len(),
        "stopped": true,
    }))
}

/// List finished recordings (name + step count each).
pub fn list_recordings(root: &Path) -> Vec<Value> {
    let dir = recordings_dir(root);
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_script = path.extension().and_then(|e| e.to_str()) == Some("json")
            && path.file_name().and_then(|n| n.to_str()) != Some(ACTIVE_FILE);
        if !is_script {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let steps = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("steps").and_then(|s| s.as_array()).map(|a| a.len()))
            .unwrap_or(0);
        out.push(json!({"name": name, "steps": steps, "path": path.to_string_lossy()}));
    }
    out.sort_by(|a, b| {
        a.get("name")
            .and_then(|v| v.as_str())
            .cmp(&b.get("name").and_then(|v| v.as_str()))
    });
    out
}

/// Read a finished recording script as JSON.
pub fn read_script(root: &Path, name: &str) -> Result<Value, LunaError> {
    let path = script_path(root, name)?;
    let text = std::fs::read_to_string(&path).map_err(|_| {
        LunaError::invalid_args(format!("no recording named '{name}' (see `record list`)"))
    })?;
    serde_json::from_str(&text)
        .map_err(|e| LunaError::invalid_args(format!("recording '{name}' is not valid JSON: {e}")))
}

/// Append one step to the active recording, if any. Best effort:
///
/// Recording must never break the action it observes, so every
/// failure here is swallowed by the caller.
///
/// R5: each step carries `recorded_at_ms` (epoch ms, the same
/// clock the relay recording's event timeline uses), so a replay
/// can line a step up with the video moment it happened at. The
/// task loop ignores unknown step fields, so old scripts without
/// it still replay.
pub fn record_step(root: &Path, step: Value) {
    if !is_recording(root) || replay_guard_active(root) {
        return;
    }
    let mut step = step;
    if let Some(obj) = step.as_object_mut() {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        obj.insert("recorded_at_ms".to_string(), json!(now_ms));
    }
    let active = active_path(root);
    let text = match std::fs::read_to_string(&active) {
        Ok(text) => text,
        Err(_) => return,
    };
    let mut doc: Value = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(_) => return,
    };
    if let Some(steps) = doc.get_mut("steps").and_then(|s| s.as_array_mut()) {
        steps.push(step);
    }
    let bytes = match serde_json::to_vec_pretty(&doc) {
        Ok(bytes) => bytes,
        Err(_) => return,
    };
    let _ = state::write_atomic(&active, &bytes);
}

/// Record a wait step (used by the task loop, which sleeps
/// directly instead of dispatching the `wait` command).
pub fn record_wait(root: &Path, ms: u64) {
    record_step(root, json!({"kind": "wait", "ms": ms}));
}

/// Value for a recorded `type` / `set-value` / `select` /
/// `clipboard-set` step: the plain value, or a redaction marker
/// when the value looks secret-shaped. Secret-shaped values are
/// never written into a recording.
fn recorded_value(args: &Args) -> Option<Value> {
    let value = args
        .flag("value")
        .or_else(|| args.flag("text"))
        .map(str::to_string)?;
    if luna_desktop_policy::redact::looks_like_secret(&value) {
        return Some(json!({"value_redacted": true}));
    }
    Some(json!({"value": value}))
}

/// Stable identity object for a saved ref, as stored in a
/// recorded action / verify step. The task loop resolves it
/// against a fresh snapshot at replay time.
fn identity_of(saved: &crate::refs::SavedRef) -> Value {
    let mut identity = json!({
        "role": saved.role,
        "name": saved.name,
        "description": saved.description,
    });
    if !saved.window_title.is_empty() {
        identity["window"] = json!(saved.window_title);
    }
    if !saved.app.is_empty() {
        identity["app"] = json!(saved.app);
    }
    identity
}

/// Dispatch hook: after a command succeeds, append one script
/// step to the active recording, if any. Called from
/// [`crate::dispatch::dispatch`] only — replay, the task loop,
/// MCP, FFI, and the daemon all funnel through there, so every
/// surface records the same way, and a replay in progress is
/// never recorded (see the replay guard).
pub fn maybe_record(ctx: &Context<'_>, command: &str, args: &Args, data: &Value) {
    if !is_recording(&ctx.root) || replay_guard_active(&ctx.root) {
        return;
    }
    let step: Option<Value> = match command {
        "snapshot" => {
            let mut step = json!({"kind": "snapshot"});
            if let Some(app) = args
                .flag("app")
                .map(str::to_string)
                .or_else(|| data.get("app").and_then(|v| v.as_str()).map(str::to_string))
            {
                step["app"] = json!(app);
            }
            if args.has("vision") {
                step["vision"] = json!(true);
            }
            Some(step)
        }
        "get" | "is" => {
            let saved = match saved_ref_for(ctx, args) {
                Some(saved) => saved,
                None => return,
            };
            let mut step = json!({"kind": "verify", "identity": identity_of(&saved)});
            if let Some(element) = data.get("element").and_then(|e| e.as_object()) {
                let mut expect = serde_json::Map::new();
                for key in [
                    "value",
                    "checked",
                    "activated",
                    "expanded",
                    "focused",
                    "visible",
                    "enabled",
                ] {
                    if let Some(field) = element.get(key) {
                        expect.insert(key.to_string(), field.clone());
                    }
                }
                if !expect.is_empty() {
                    step["expect"] = Value::Object(expect);
                }
            }
            Some(step)
        }
        "wait" => {
            // Condition waits (`--wait-for` / `--wait-for-gone`)
            // cannot be expressed as a task step, so they are not
            // recorded; a plain timed wait is.
            if args.has("wait-for") || args.has("wait-for-gone") {
                None
            } else {
                let ms = args
                    .flag_int("wait-timeout")
                    .or_else(|| args.positional(0).and_then(|v| v.parse().ok()))
                    .unwrap_or(0);
                Some(json!({"kind": "wait", "ms": ms}))
            }
        }
        "press" => {
            let value = match args.positional(0) {
                Some(value) => value.to_string(),
                None => return,
            };
            Some(json!({"kind": "action", "command": "press", "value": value}))
        }
        "clipboard-set" => {
            let mut step = json!({"kind": "action", "command": "clipboard-set"});
            if let Some(marker) = recorded_value(args) {
                if marker.get("value_redacted").is_some() {
                    step["value_redacted"] = json!(true);
                } else if let Some(value) = marker.get("value") {
                    step["value"] = value.clone();
                }
            }
            step["approval_required"] = json!(true);
            Some(step)
        }
        "clipboard-clear" => Some(json!({"kind": "action", "command": "clipboard-clear"})),
        _ if crate::dispatch::REF_ACTION_COMMANDS.contains(&command)
            || matches!(command, "hover" | "drag" | "scroll" | "scroll-to") =>
        {
            let saved = match saved_ref_for(ctx, args) {
                Some(saved) => saved,
                None => return,
            };
            let mut step = json!({
                "kind": "action",
                "command": command,
                "identity": identity_of(&saved),
            });
            if matches!(command, "type" | "set-value" | "select")
                && let Some(marker) = recorded_value(args)
            {
                if marker.get("value_redacted").is_some() {
                    step["value_redacted"] = json!(true);
                } else if let Some(value) = marker.get("value") {
                    step["value"] = value.clone();
                }
            }
            Some(step)
        }
        _ => None,
    };
    if let Some(step) = step {
        record_step(&ctx.root, step);
    }
}
