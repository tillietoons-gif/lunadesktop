//! MCP server over stdio: 75 `desktop_*` tools, derived from the
//! command tree (56 top-level + 19 leaves). Phase 1 uses the
//! child-process model: each call spawns this same binary as a child
//! process. Max 8 concurrent calls (sequential here, which is within
//! the limit), 4 MiB messages. Screenshots are also returned as MCP
//! image blocks. `sandbox exec` output is passed through verbatim.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Serve MCP over stdio until stdin closes. Returns a process exit code.
pub fn serve() -> i32 {
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return 0,
            Ok(_) => {}
            Err(_) => return 0,
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.len() > 4 * 1024 * 1024 {
            let response = json!({
                "jsonrpc": "2.0", "id": Value::Null,
                "error": {"code": -32700, "message": "message exceeds the 4 MiB cap"},
            });
            let _ = writeln!(
                out,
                "{}",
                serde_json::to_string(&response).unwrap_or_default()
            );
            let _ = out.flush();
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => {
                let response = json!({
                    "jsonrpc": "2.0", "id": Value::Null,
                    "error": {"code": -32700, "message": "parse error"},
                });
                let _ = writeln!(
                    out,
                    "{}",
                    serde_json::to_string(&response).unwrap_or_default()
                );
                let _ = out.flush();
                continue;
            }
        };
        // Notifications have no id and get no response.
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "luna-desktop", "version": luna_desktop_core::error::LUNA_VERSION},
                },
            }),
            "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            "tools/list" => json!({
                "jsonrpc": "2.0", "id": id,
                "result": {"tools": tools_list()},
            }),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or(Value::Null);
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                json!({"jsonrpc": "2.0", "id": id, "result": call_tool(name, &arguments)})
            }
            _ => json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("method not found: {method}")},
            }),
        };
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string(&response).unwrap_or_default()
        );
        let _ = out.flush();
    }
}

/// The 75 tools, with a generic object schema per tool.
fn tools_list() -> Vec<Value> {
    luna_desktop_core::commands::mcp_tool_names()
        .iter()
        .map(|name| {
            json!({
                "name": name,
                "description": format!("Luna Desktop command {name} (see `luna-desktop skills get desktop`)."),
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": true,
                },
            })
        })
        .collect()
}

/// Map an MCP tool name back to a CLI command plus arguments.
fn tool_to_command(name: &str) -> Option<(String, Vec<String>)> {
    let stripped = name.strip_prefix("desktop_")?;
    for group in ["cursor-overlay", "session", "sandbox", "skills", "trace"] {
        let prefix = format!("{}_", group.replace('-', "_"));
        if let Some(rest) = stripped.strip_prefix(&prefix) {
            return Some((group.to_string(), vec![rest.replace('_', "-")]));
        }
    }
    Some((stripped.replace('_', "-"), Vec::new()))
}

/// Convert MCP arguments (an object) into CLI arguments.
/// Argument names use underscores in MCP (`approval_id`,
/// `dry_run`) and dashes on the CLI (`--approval-id`, `--dry-run`).
/// Positional values are emitted before flags: the argument parser
/// treats `--flag value` as a pair, so a boolean flag like
/// `--dry-run` must never sit directly before a positional.
fn arguments_to_cli(command: &str, leaf: &[String], arguments: &Value) -> Vec<String> {
    let mut cli: Vec<String> = Vec::new();
    cli.extend(leaf.iter().cloned());
    let Some(obj) = arguments.as_object() else {
        return cli;
    };
    let mut flags: Vec<String> = Vec::new();
    for (key, value) in obj {
        let flag = format!("--{}", key.replace('_', "-"));
        match value {
            Value::String(text) => {
                let positional = key == "ref"
                    || key == "target"
                    || (key == "value" && command == "type")
                    || (key == "text" && (command == "type" || command == "set-value"));
                if positional {
                    cli.push(text.clone());
                } else {
                    flags.push(flag);
                    flags.push(text.clone());
                }
            }
            Value::Bool(true) => flags.push(flag),
            Value::Bool(false) => {}
            Value::Number(number) => {
                flags.push(flag);
                flags.push(number.to_string());
            }
            _ => {}
        }
    }
    cli.extend(flags);
    cli
}

/// Call one tool via the child-process model and return the MCP result.
fn call_tool(name: &str, arguments: &Value) -> Value {
    let Some((command, leaf)) = tool_to_command(name) else {
        return json!({"content": [{"type": "text", "text": format!("unknown tool: {name}")}], "isError": true});
    };
    let cli_args = arguments_to_cli(&command, &leaf, arguments);
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("luna-desktop"));
    let output = Command::new(exe)
        .arg(&command)
        .args(&cli_args)
        .stdin(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(err) => {
            return json!({"content": [{"type": "text", "text": format!("failed to spawn luna-desktop: {err}")}], "isError": true});
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let envelope: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
        json!({"version": "1.0", "ok": false, "command": command, "error": {"code": "INTERNAL", "message": "child produced no JSON envelope", "disposition": {"delivery": "unknown", "retry": "unknown"}}})
    });
    let is_error = envelope.get("ok").and_then(|v| v.as_bool()) == Some(false);
    let mut content: Vec<Value> = vec![json!({"type": "text", "text": stdout.trim()})];
    if command == "screenshot"
        && !is_error
        && let Some(image) = envelope
            .get("data")
            .and_then(|d| d.get("image_base64"))
            .and_then(|v| v.as_str())
    {
        content.push(json!({"type": "image", "data": image, "mimeType": "image/png"}));
    }
    json!({"content": content, "isError": is_error})
}
