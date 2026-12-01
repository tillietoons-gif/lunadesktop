//! Dry-run reports: what an action would do, without acting.
//! The adapter is only ever read (ref resolution), never written.

use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::dispatch_cmds::{required_app, secret_value, xy};
use crate::error::LunaError;

/// Dry-run report for one action command: what would be observed,
/// targeted, and changed — without acting. The adapter is only ever
/// read (ref resolution), never written.
pub(crate) fn dry_run_action(
    ctx: &Context<'_>,
    command: &str,
    args: &Args,
) -> Result<Value, LunaError> {
    let (target, would_change) = match command {
        "click" | "double-click" | "triple-click" | "right-click" | "type" | "set-value"
        | "clear" | "focus" | "select" | "toggle" | "check" | "uncheck" | "expand" | "collapse"
        | "hover" | "drag" | "scroll" | "scroll-to" => {
            let (saved, element) = crate::observe::resolve_ref(ctx, args)?;
            let target = json!({
                "ref": saved.render(),
                "role": saved.role,
                "name": saved.name,
                "app": if saved.app.is_empty() { saved.window_title.clone() } else { saved.app.clone() },
                "window": saved.window_title,
                "source": saved.source,
                "confidence": saved.confidence,
            });
            let mut change = match command {
                "click" | "double-click" | "triple-click" | "right-click" => {
                    format!("would {command} '{}' ({})", saved.name, saved.role)
                }
                "type" | "set-value" => {
                    let len = secret_value(args).map(|v| v.chars().count()).unwrap_or(0);
                    format!(
                        "would set the text of '{}' ({} characters, value redacted)",
                        saved.name, len
                    )
                }
                "clear" => format!("would clear the text of '{}'", saved.name),
                "select" => format!("would select a value in '{}'", saved.name),
                "focus" => format!("would focus '{}'", saved.name),
                "toggle" => format!("would toggle '{}'", saved.name),
                "check" => format!("would check '{}'", saved.name),
                "uncheck" => format!("would uncheck '{}'", saved.name),
                "expand" => format!("would expand '{}'", saved.name),
                "collapse" => format!("would collapse '{}'", saved.name),
                "hover" => format!("would hover '{}'", saved.name),
                "drag" => format!("would drag '{}'", saved.name),
                "scroll" | "scroll-to" => format!("would scroll to '{}'", saved.name),
                _ => format!("would act on '{}'", saved.name),
            };
            if !element.enabled || !element.visible {
                change.push_str(" (element is not actionable right now)");
            }
            (target, change)
        }
        "press" => {
            let key = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("press needs a key"))?;
            (json!({"key": key}), format!("would press key '{key}'"))
        }
        "key-down" | "key-up" => {
            let key = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("this command needs a key"))?;
            (
                json!({"key": key}),
                format!(
                    "would hold key '{key}' ({})",
                    if command == "key-down" { "down" } else { "up" }
                ),
            )
        }
        "mouse-down" | "mouse-up" => {
            let button = args.positional(0).unwrap_or("left");
            (
                json!({"button": button}),
                format!(
                    "would hold mouse button '{button}' ({})",
                    if command == "mouse-down" {
                        "down"
                    } else {
                        "up"
                    }
                ),
            )
        }
        "mouse-move" | "mouse-click" | "mouse-wheel" => {
            let (x, y) = xy(args).unwrap_or((0, 0));
            (
                json!({"x": x, "y": y}),
                format!("would move the cursor to ({x}, {y})"),
            )
        }
        "launch" | "close-app" => {
            let app = required_app(args)?;
            (
                json!({"app": app}),
                format!(
                    "would {} app '{app}'",
                    if command == "launch" {
                        "launch"
                    } else {
                        "close"
                    }
                ),
            )
        }
        "focus-window" | "resize-window" | "move-window" | "minimize" | "maximize" | "restore" => {
            let id = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("this command needs a window id"))?;
            (
                json!({"window": id}),
                format!("would {command} window '{id}'"),
            )
        }
        "open-system-surface" => {
            let surface = args
                .positional(0)
                .or_else(|| args.flag("surface"))
                .ok_or_else(|| {
                    LunaError::invalid_args("open-system-surface needs a surface name")
                })?;
            (
                json!({"surface": surface}),
                format!("would open system surface '{surface}'"),
            )
        }
        "clipboard-set" => {
            let len = secret_value(args).map(|v| v.chars().count()).unwrap_or(0);
            (
                json!({"chars": len}),
                format!("would write {len} characters to the clipboard (value redacted)"),
            )
        }
        "clipboard-clear" => (json!({}), "would clear the clipboard".to_string()),
        "dismiss-notification" | "notification-action" => {
            let id = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("this command needs a notification id"))?;
            (
                json!({"id": id}),
                format!("would {command} notification '{id}'"),
            )
        }
        "dismiss-all-notifications" => (json!({}), "would dismiss all notifications".to_string()),
        "sandbox" => {
            let sub = args.positional(0).unwrap_or("list");
            let id = args.positional(1).unwrap_or("");
            (
                json!({"sandbox": id, "subcommand": sub}),
                format!("would run sandbox {sub} (id '{id}') without acting"),
            )
        }
        "cursor-overlay" => {
            let sub = args.positional(0).unwrap_or("start");
            (
                json!({"subcommand": sub}),
                format!("would run cursor-overlay {sub} without acting"),
            )
        }
        _ => (json!({}), format!("would run {command} without acting")),
    };
    Ok(json!({
        "dry_run": true,
        "command": command,
        "target": target,
        "would_change": would_change,
    }))
}
