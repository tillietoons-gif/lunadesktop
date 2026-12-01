//! Group commands with subcommands: skills, session, trace,
//! cursor-overlay, sandbox, and batch. Batch reuses the central
//! dispatcher, so nested batch / sandbox / cursor-overlay are rejected.

use serde_json::{Value, json};

use crate::dispatch::{Args, Context, dispatch, read_stdin_value};
use crate::error::{Envelope, LunaError};
use crate::session;
use crate::state;

pub(crate) fn cmd_skills(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let sub = args.positional(0).unwrap_or("list");
    match sub {
        "get" => {
            let name = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("skills get needs a skill name"))?;
            let text = crate::skills::get_skill(name)?;
            Ok(json!({"skill": name, "version": crate::error::LUNA_VERSION, "text": text}))
        }
        "list" => Ok(json!({
            "skills": crate::skills::SKILL_NAMES,
            "app_skills": crate::app_skills::list_app_skills(&ctx.root),
        })),
        "search" => {
            let term = args.positional(1).unwrap_or("");
            Ok(json!({"term": term, "skills": crate::skills::search_skills(term)}))
        }
        // App-skill generation (Phase 6, N7): a snapshot of one
        // app becomes a versioned, user-editable markdown skill.
        // This leaf is CLI-only — it is deliberately not added to
        // the MCP tool leaves, so the 75-tool surface is unchanged.
        "generate" => {
            let app = args
                .flag("app")
                .or_else(|| args.positional(1))
                .ok_or_else(|| {
                    LunaError::invalid_args("skills generate needs an app (--app <App>)")
                })?;
            let version = args.flag("version").unwrap_or("unknown");
            crate::app_skills::generate_skill(ctx, app, version)
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown skills subcommand '{other}' (get, list, search, generate)"
        ))),
    }
}

pub(crate) fn cmd_session(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let sub = args.positional(0).unwrap_or("list");
    match sub {
        "start" => {
            let id = args
                .flag("id")
                .map(str::to_string)
                .unwrap_or_else(session::generate_session_id);
            let name = args.flag("name").unwrap_or("").to_string();
            let agent = args.flag("agent-id").map(str::to_string);
            // `--read-only` starts a read-only session: only
            // low-tier (observe) commands run while it is active.
            let read_only = args.has("read-only");
            let manifest =
                session::start_session(&ctx.root, &id, &name, agent.as_deref(), read_only)?;
            let note = if ctx.daemon_mode {
                "Session started and activated for daemon and MCP callers; pass --session explicitly to override."
            } else {
                "Phase 1: session start does not activate later processes; pass the id explicitly."
            };
            Ok(json!({"session": manifest, "note": note}))
        }
        "list" => Ok(json!({"sessions": session::list_sessions(&ctx.root)})),
        "end" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("session end needs an id"))?;
            let manifest = session::end_session(&ctx.root, id)?;
            Ok(json!({"session": manifest}))
        }
        "show" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("session show needs an id"))?;
            let manifest = session::load_session(&ctx.root, id)?;
            Ok(json!({"session": manifest}))
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown session subcommand '{other}' (start, list, end, show)"
        ))),
    }
}

pub(crate) fn cmd_trace(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let sub = args.positional(0).unwrap_or("show");
    match sub {
        "show" => {
            let limit = args
                .flag_int("limit")
                .unwrap_or(crate::trace::TRACE_SHOW_DEFAULT_LIMIT as i64)
                .max(1) as usize;
            let dir = match &ctx.session_id {
                Some(id) => ctx.root.join("sessions").join(id).join("trace"),
                None => ctx.root.join("trace"),
            };
            let mut events = Vec::new();
            if let Ok(read) = std::fs::read_dir(&dir) {
                for entry in read.flatten() {
                    if let Ok(found) = crate::trace::read_trace(&entry.path(), limit) {
                        events.extend(found);
                    }
                }
            }
            events.truncate(limit);
            // Trace events are redacted on read (standard mode): a
            // secret-shaped value never leaves in a trace dump.
            let mode = luna_desktop_policy::redact::RedactionMode::Standard;
            let events: Vec<Value> = events
                .into_iter()
                .map(|e| luna_desktop_policy::redact::redact_json(&e, mode))
                .collect();
            let mut out = json!({"events": events, "count": events.len(), "limit": limit});
            // Phase 2 (E7): surface the daemon's stored metrics
            // summary alongside the trace, when the daemon has run.
            if let Some(metrics) = crate::metrics::Metrics::load_summary(&ctx.root) {
                out["metrics"] = metrics;
            }
            Ok(out)
        }
        "export" => {
            // Export includes the trace events and the audit log
            // (global, plus the session log when a session is
            // active), both redacted — a shareable, safe copy.
            let mode = luna_desktop_policy::redact::RedactionMode::Standard;
            let dir = match &ctx.session_id {
                Some(id) => ctx.root.join("sessions").join(id).join("trace"),
                None => ctx.root.join("trace"),
            };
            let mut events = Vec::new();
            if let Ok(read) = std::fs::read_dir(&dir) {
                for entry in read.flatten() {
                    if let Ok(found) = crate::trace::read_trace(&entry.path(), 500) {
                        events.extend(found);
                    }
                }
            }
            let events_json = events
                .iter()
                .map(|e| luna_desktop_policy::redact::redact_json(e, mode))
                .map(|e| serde_json::to_string(&e).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n");
            let audit_lines =
                luna_desktop_policy::audit::read_log(&ctx.root, ctx.session_id.as_deref())
                    .into_iter()
                    .map(|line| luna_desktop_policy::redact::redact_text(&line))
                    .collect::<Vec<_>>()
                    .join("\n");
            // Snapshot-diff view (E7): before/after between the two
            // most recent stored snapshots, redacted like the rest.
            let diff_html = snapshot_diff_html(ctx, mode);
            let path = ctx.root.join("trace").join("export.html");
            let html = format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Luna Desktop trace export</title></head><body><h1>Luna Desktop trace export</h1><p>Trace events and the audit log, redacted (standard mode).</p><h2>Trace</h2><pre>{}</pre><h2>Audit log</h2><pre>{}</pre><h2>Snapshot diff</h2>{}</body></html>",
                html_escape(&events_json),
                html_escape(&audit_lines),
                diff_html
            );
            state::write_atomic(&path, html.as_bytes())?;
            Ok(json!({"export": path.to_string_lossy(), "format": "html"}))
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown trace subcommand '{other}' (show, export)"
        ))),
    }
}

pub(crate) fn cmd_cursor_overlay(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let sub = args.positional(0).unwrap_or("start");
    match sub {
        "start" => {
            let label = args.flag("label").unwrap_or("agent");
            let words = label.split_whitespace().count();
            if words > 6 || label.len() > 512 {
                return Err(LunaError::invalid_args(
                    "cursor overlay label is limited to 6 words / 512 bytes",
                ));
            }
            if ctx.mock {
                return Ok(json!({"enabled": true, "label": label, "cursor": "hand"}));
            }
            ctx.adapter.cursor_overlay_start(label)
        }
        "stop" => {
            if ctx.mock {
                return Ok(json!({"enabled": false}));
            }
            ctx.adapter.cursor_overlay_stop()
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown cursor-overlay subcommand '{other}' (start, stop)"
        ))),
    }
}

/// Snapshot-diff section for the trace export: the two most
/// recent stored snapshots, diffed and redacted. When fewer than
/// two snapshots exist, the section says so instead of inventing
/// a diff.
fn snapshot_diff_html(
    ctx: &Context<'_>,
    mode: luna_desktop_policy::redact::RedactionMode,
) -> String {
    let ids = crate::state::list_snapshot_ids(&ctx.root);
    if ids.len() < 2 {
        return "<p>Not enough snapshots for a diff (need at least two stored snapshots).</p>"
            .to_string();
    }
    let (new_id, old_id) = (ids[0].clone(), ids[1].clone());
    let (Ok(new), Ok(old)) = (
        crate::state::load_snapshot(&ctx.root, &new_id),
        crate::state::load_snapshot(&ctx.root, &old_id),
    ) else {
        return "<p>Stored snapshots could not be read for a diff.</p>".to_string();
    };
    let diff = crate::smart::diff_snapshots(&old, &new);
    let redacted = luna_desktop_policy::redact::redact_json(&diff, mode);
    let text = serde_json::to_string_pretty(&redacted).unwrap_or_default();
    format!(
        "<p>Before: <code>{}</code> &rarr; after: <code>{}</code></p><pre>{}</pre>",
        html_escape(&old_id),
        html_escape(&new_id),
        html_escape(&text)
    )
}

/// Escape text for embedding in the trace export HTML.
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(crate) fn cmd_batch(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let text = if args.has("stdin") {
        read_stdin_value()?
    } else if let Some(file) = args.flag("file") {
        std::fs::read_to_string(file)
            .map_err(|e| LunaError::invalid_args(format!("cannot read batch file: {e}")))?
    } else {
        return Err(LunaError::invalid_args(
            "batch needs --file <path> or --stdin",
        ));
    };
    let items: Vec<Value> = serde_json::from_str(&text)
        .map_err(|e| LunaError::invalid_args(format!("batch JSON is invalid: {e}")))?;
    let mut results = Vec::new();
    for item in items {
        let command = item.get("command").and_then(|v| v.as_str()).unwrap_or("");
        if command == "batch" || command == "sandbox" || command == "cursor-overlay" {
            results.push(
                serde_json::to_value(Envelope::err(
                    command,
                    &LunaError::invalid_args(format!("{command} is rejected inside batch")),
                ))
                .unwrap_or(Value::Null),
            );
            continue;
        }
        let mut raw: Vec<String> = item
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        // Per-item dry-run and approval: the nested dispatch goes
        // through the same policy choke point as every other call.
        if item.get("dry_run").and_then(|v| v.as_bool()) == Some(true) {
            raw.push("--dry-run".to_string());
        }
        if let Some(id) = item.get("approval_id").and_then(|v| v.as_str()) {
            raw.push("--approval-id".to_string());
            raw.push(id.to_string());
        }
        let (envelope, _exit) = dispatch(ctx, command, &raw);
        results.push(serde_json::to_value(envelope).unwrap_or(Value::Null));
    }
    Ok(json!({"results": results, "count": results.len()}))
}
