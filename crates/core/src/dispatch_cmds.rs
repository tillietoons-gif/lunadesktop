//! Single-command implementations used by the dispatcher:
//! held input, window operations, launch, dismiss, wait, and
//! the small argument helpers (`secret_value`, `xy`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::error::{Delivery, ErrorCode, LunaError};
use crate::refs::{parse_ref, resolve_or_error};
use crate::state;

/// Read `--stdin` input (≤128 KiB, UTF-8, no NUL) for the commands
/// that support it. The value is never echoed back in JSON.
pub(crate) fn read_stdin_value() -> Result<String, LunaError> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::io::stdin()
        .read_to_end(&mut buf)
        .map_err(|e| LunaError::internal(format!("cannot read stdin: {e}")))?;
    if buf.len() > 128 * 1024 {
        return Err(LunaError::invalid_args(
            "--stdin input exceeds the 128 KiB cap",
        ));
    }
    let text = String::from_utf8(buf)
        .map_err(|_| LunaError::invalid_args("--stdin input must be UTF-8"))?;
    if text.contains('\0') {
        return Err(LunaError::invalid_args(
            "--stdin input must not contain NUL",
        ));
    }
    Ok(text)
}

/// Held-input commands, only reachable with `daemon_mode` set:
/// the daemon owns the held state and releases it on session end,
/// daemon stop, or crash recovery.
pub(crate) fn cmd_held(ctx: &Context<'_>, command: &str, args: &Args) -> Result<Value, LunaError> {
    match command {
        "key-down" => {
            let key = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("key-down needs a key"))?;
            ctx.adapter.key_down(key)?;
            Ok(
                json!({"delivery": Delivery::DeliveredUnverified.as_str(), "key": key, "held": true}),
            )
        }
        "key-up" => {
            let key = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("key-up needs a key"))?;
            ctx.adapter.key_up(key)?;
            Ok(
                json!({"delivery": Delivery::DeliveredUnverified.as_str(), "key": key, "held": false}),
            )
        }
        "mouse-down" => {
            let button = args
                .positional(0)
                .or_else(|| args.flag("button"))
                .unwrap_or("left");
            ctx.adapter.mouse_down(button)?;
            Ok(
                json!({"delivery": Delivery::DeliveredUnverified.as_str(), "button": button, "held": true}),
            )
        }
        "mouse-up" => {
            let button = args
                .positional(0)
                .or_else(|| args.flag("button"))
                .unwrap_or("left");
            ctx.adapter.mouse_up(button)?;
            Ok(
                json!({"delivery": Delivery::DeliveredUnverified.as_str(), "button": button, "held": false}),
            )
        }
        _ => Err(LunaError::invalid_args(format!(
            "unsupported held command '{command}'"
        ))),
    }
}

pub(crate) fn windows_len(windows: &[crate::snapshot::Window]) -> usize {
    windows.len()
}

pub(crate) fn list_json<T: serde::Serialize>(
    result: Result<Vec<T>, LunaError>,
    key: &str,
) -> Result<Value, LunaError> {
    let items = result?;
    let count = items.len();
    Ok(json!({ key: items, "count": count }))
}

pub(crate) fn required_app(args: &Args) -> Result<String, LunaError> {
    args.positional(0)
        .or_else(|| args.flag("app"))
        .map(str::to_string)
        .ok_or_else(|| {
            LunaError::invalid_args("this command needs an app name (--app or positional)")
        })
}

/// Secret value for `type`, `set-value`, `clipboard-set`: `--stdin`,
/// `--value`, or `--text`. Never echoed back.
pub(crate) fn secret_value(args: &Args) -> Result<String, LunaError> {
    if args.has("stdin") {
        return read_stdin_value();
    }
    if let Some(value) = args.flag("value").or_else(|| args.flag("text")) {
        return Ok(value.to_string());
    }
    if let Some(value) = args.positional(0) {
        return Ok(value.to_string());
    }
    Err(LunaError::invalid_args(
        "a value is required (--value, --text, or --stdin)",
    ))
}

pub(crate) fn xy(args: &Args) -> Result<(i64, i64), LunaError> {
    let x = args
        .flag_int("x")
        .or_else(|| args.positional(0).and_then(|v| v.parse().ok()))
        .ok_or_else(|| LunaError::invalid_args("an x coordinate is required"))?;
    let y = args
        .flag_int("y")
        .or_else(|| args.positional(1).and_then(|v| v.parse().ok()))
        .ok_or_else(|| LunaError::invalid_args("a y coordinate is required"))?;
    Ok((x, y))
}

pub(crate) fn cmd_launch(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let app = required_app(args)?;
    if args.has("cdp") {
        // --cdp opens a port every local account can reach (see docs).
        let port = args.flag("cdp").unwrap_or("9222");
        let extra: Vec<String> = args.positionals.iter().skip(1).cloned().collect();
        if extra.iter().any(|a| a.contains("remote-debugging")) {
            return Err(LunaError::invalid_args(
                "caller-supplied --remote-debugging-* switches are rejected with --cdp",
            ));
        }
        let mut launch_args = vec![
            format!("--remote-debugging-port={port}"),
            "--remote-debugging-address=127.0.0.1".to_string(),
        ];
        launch_args.extend(extra);
        let launched = ctx.adapter.launch_app(&app, &launch_args)?;
        return Ok(
            json!({"launched": launched, "cdp_port": port, "warning": "every local account can reach the --cdp port"}),
        );
    }
    let launched = ctx.adapter.launch_app(&app, &[])?;
    Ok(json!({"launched": launched}))
}

pub(crate) fn cmd_dismiss(ctx: &Context<'_>, args: &Args, _all: bool) -> Result<Value, LunaError> {
    let id = args
        .positional(0)
        .ok_or_else(|| LunaError::invalid_args("dismiss-notification needs a notification id"))?;
    if let Some(expected_app) = args.flag("expected-app") {
        let list = ctx.adapter.list_notifications()?;
        let found = list
            .iter()
            .find(|n| n.get("id").and_then(|v| v.as_str()) == Some(id));
        match found {
            Some(n) if n.get("app").and_then(|v| v.as_str()) == Some(expected_app) => {}
            Some(_) => {
                return Err(LunaError::closed(
                    ErrorCode::ActionFailed,
                    "notification identity mismatch: --expected-app does not match",
                ));
            }
            None => {
                return Err(LunaError::closed(
                    ErrorCode::NotificationNotFound,
                    format!("no notification '{id}'"),
                ));
            }
        }
    }
    if let Some(expected_title) = args.flag("expected-title") {
        let list = ctx.adapter.list_notifications()?;
        let found = list
            .iter()
            .find(|n| n.get("id").and_then(|v| v.as_str()) == Some(id));
        if found
            .map(|n| n.get("title").and_then(|v| v.as_str()) != Some(expected_title))
            .unwrap_or(true)
        {
            return Err(LunaError::closed(
                ErrorCode::ActionFailed,
                "notification identity mismatch: --expected-title does not match",
            ));
        }
    }
    ctx.adapter.dismiss_notification(id)?;
    Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "id": id}))
}

pub(crate) fn cmd_wait(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let timeout_ms = args
        .flag_int("wait-timeout")
        .or_else(|| args.flag_int("timeout"))
        .unwrap_or(30_000)
        .max(0) as u64;
    if let Some(target) = args.flag("wait-for").or_else(|| args.positional(0)) {
        let parsed = parse_ref(target)?;
        let map = state::load_refmap(&ctx.root, &parsed.snapshot_id)?;
        let saved = map
            .refs
            .iter()
            .find(|r| r.number == parsed.number && crate::observe::ref_kind_matches(r, parsed.kind))
            .cloned()
            .ok_or_else(|| {
                LunaError::closed(ErrorCode::ElementNotFound, "no such element in snapshot")
            })?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if let Ok(snap) = ctx.adapter.observe_tree(None)
                && resolve_or_error(&saved, &snap).is_ok()
            {
                return Ok(json!({"waited": true, "found": true}));
            }
            if Instant::now() >= deadline {
                return Err(LunaError::timeout(
                    "wait timed out before the element appeared",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if let Some(target) = args.flag("wait-for-gone") {
        let parsed = parse_ref(target)?;
        let map = state::load_refmap(&ctx.root, &parsed.snapshot_id)?;
        let saved = map
            .refs
            .iter()
            .find(|r| r.number == parsed.number && crate::observe::ref_kind_matches(r, parsed.kind))
            .cloned()
            .ok_or_else(|| {
                LunaError::closed(ErrorCode::ElementNotFound, "no such element in snapshot")
            })?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let gone = ctx
                .adapter
                .observe_tree(None)
                .map(|snap| resolve_or_error(&saved, &snap).is_err())
                .unwrap_or(true);
            if gone {
                return Ok(json!({"waited": true, "gone": true}));
            }
            if Instant::now() >= deadline {
                return Err(LunaError::timeout(
                    "wait timed out; the element is still present",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(json!({"waited": true, "timeout_ms": timeout_ms}))
}

pub(crate) fn window_op(ctx: &Context<'_>, args: &Args, op: &str) -> Result<Value, LunaError> {
    let id = args
        .positional(0)
        .ok_or_else(|| LunaError::invalid_args(format!("{op} needs a window id")))?;
    match op {
        "focus" => ctx.adapter.focus_window(id)?,
        "resize" => {
            let w = args
                .flag_int("width")
                .or_else(|| args.flag_int("w"))
                .unwrap_or(800);
            let h = args
                .flag_int("height")
                .or_else(|| args.flag_int("h"))
                .unwrap_or(600);
            ctx.adapter.resize_window(id, w, h)?;
        }
        "move" => {
            let (x, y) = xy(args)?;
            ctx.adapter.move_window(id, x, y)?;
        }
        "minimize" => ctx.adapter.minimize_window(id)?,
        "maximize" => ctx.adapter.maximize_window(id)?,
        "restore" => ctx.adapter.restore_window(id)?,
        _ => return Err(LunaError::invalid_args(format!("unknown window op '{op}'"))),
    }
    Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "window": id, "op": op}))
}
