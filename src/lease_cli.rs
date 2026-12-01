//! `luna-desktop lease ...` — multi-agent input leases (N8).
//!
//! A special command (like `daemon` and `task`): it is not one of
//! the 61 desktop commands and has no MCP tool. Leases name a
//! window by title; two named agents cannot hold the same window,
//! and dispatch refuses a ref action from an agent that does not
//! hold the window's lease.
//!
//! - `lease acquire --window <title> --agent-id <id> [--ttl <secs>]`
//! - `lease release --window <title> --agent-id <id>`
//! - `lease list`
//! - `lease show --window <title>`

use luna_desktop_core::error::{Envelope, LunaError};
use serde_json::{Value, json};

/// Run a `lease` subcommand. Returns the process exit code.
pub fn command(root: &std::path::Path, raw: &[String], agent_id: Option<String>) -> i32 {
    let sub = raw.first().map(String::as_str).unwrap_or("list");
    let result = match sub {
        "acquire" => {
            let window = flag(raw, "window");
            let agent = flag(raw, "agent-id").or(agent_id.clone());
            let ttl = flag(raw, "ttl")
                .and_then(|v| v.parse().ok())
                .unwrap_or(luna_desktop_core::leases::DEFAULT_TTL_SECS);
            let session = flag(raw, "session");
            match (window, agent) {
                (Some(window), Some(agent)) => luna_desktop_core::leases::acquire(
                    root,
                    &window,
                    &agent,
                    session.as_deref(),
                    ttl,
                )
                .map(|lease| {
                    json!({"lease": lease.to_json(), "note": "Ref actions by another agent on this window are refused until the lease is released or expires."})
                }),
                _ => Err(LunaError::invalid_args(
                    "lease acquire needs --window <title> and --agent-id <id>",
                )),
            }
        }
        "release" => {
            let window = flag(raw, "window");
            let agent = flag(raw, "agent-id").or(agent_id.clone());
            match (window, agent) {
                (Some(window), Some(agent)) => {
                    luna_desktop_core::leases::release(root, &window, &agent)
                        .map(|()| json!({"released": true, "window": window}))
                }
                _ => Err(LunaError::invalid_args(
                    "lease release needs --window <title> and --agent-id <id>",
                )),
            }
        }
        "list" => Ok(json!({
            "leases": luna_desktop_core::leases::list_leases(root)
                .iter()
                .map(luna_desktop_core::leases::Lease::to_json)
                .collect::<Vec<_>>(),
        })),
        "show" => {
            let window = flag(raw, "window");
            match window {
                Some(window) => match luna_desktop_core::leases::holder_for(root, &window) {
                    Some(lease) => Ok(json!({"lease": lease.to_json()})),
                    None => Ok(json!({"lease": Value::Null, "window": window})),
                },
                None => Err(LunaError::invalid_args("lease show needs --window <title>")),
            }
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown lease subcommand '{other}' (acquire, release, list, show)"
        ))),
    };
    match result {
        Ok(data) => {
            println!("{}", Envelope::ok("lease", data).to_json());
            0
        }
        Err(err) => {
            let code = if err.code == luna_desktop_core::error::ErrorCode::InvalidArgs {
                2
            } else {
                1
            };
            println!("{}", Envelope::err("lease", &err).to_json());
            code
        }
    }
}

/// Value of a `--name value` flag in the raw args.
fn flag(raw: &[String], name: &str) -> Option<String> {
    let wanted = format!("--{name}");
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == wanted && i + 1 < raw.len() {
            return Some(raw[i + 1].clone());
        }
        if let Some(value) = raw[i].strip_prefix(&format!("{wanted}=")) {
            return Some(value.to_string());
        }
        i += 1;
    }
    None
}
