//! MCP v2 (Phase 5, E3): in-process server over stdio, alongside
//! the Phase 1 child-process server (`luna-desktop mcp`).
//!
//! Differences from v1:
//! - In-process: one adapter for the server's lifetime, no child
//!   process per call.
//! - Streaming progress: `notifications/progress` events while a
//!   call runs (token from `_meta.progressToken`, else the request
//!   id).
//! - Per-call timeout (`timeout_ms` argument, default 30,000 ms,
//!   clamped to 100–120,000 ms). A timeout cancels the *call* from
//!   the client's point of view; the underlying dispatch runs on a
//!   detached worker thread and cannot be killed mid-syscall, so it
//!   may still complete — that is recorded here, not hidden.
//! - Cancellation: a `notifications/cancelled` for an in-flight
//!   request id drops its response.
//! - Real sessions: `desktop_session_start` (and any call carrying
//!   a `session` argument) activates the session for later calls.
//! - Safe secrets: for `type` / `set-value` / `clipboard-set`,
//!   pass the value as `secret_value` (or `value: {"secret":
//!   "..."}`); the secret travels in memory only — never in a
//!   child argv, never in a trace, never in a log — and is scrubbed
//!   from the reply text as a second line of defence. The value
//!   redaction from Phase 3 applies on top.
//!
//! All 75 tool names are identical to v1; the new fields are
//! additive (`timeout_ms`, `session`, `secret_value`, `approval_id`,
//! `dry_run`).

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use luna_desktop_core::dispatch::{self, Context};
use luna_desktop_core::error::LunaError;
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;

/// Default per-call timeout, ms.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// Maximum per-call timeout, ms.
pub const MAX_TIMEOUT_MS: u64 = 120_000;
/// Progress tick while a call runs, ms.
const PROGRESS_TICK_MS: u64 = 200;

/// Server state shared by the main loop and the worker threads.
struct Server {
    root: std::path::PathBuf,
    adapter: Arc<dyn luna_desktop_core::PlatformAdapter + Send + Sync>,
    engine: Arc<luna_desktop_policy::PolicyEngine>,
    mock: bool,
    headed: bool,
    active_session: Mutex<Option<String>>,
    cancelled: Mutex<HashSet<String>>,
}

impl Server {
    /// Session for the next call: explicit argument > active MCP
    /// session > `LUNA_DESKTOP_SESSION` env.
    fn session_for(&self, arguments: &Value) -> Option<String> {
        arguments
            .get("session")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| self.active_session.lock().ok()?.clone())
            .or_else(|| std::env::var("LUNA_DESKTOP_SESSION").ok())
    }
}

/// Serve MCP v2 over stdio until stdin closes.
pub fn serve() -> i32 {
    let root = match luna_desktop_core::state::ensure_state_root() {
        Ok(root) => root,
        Err(err) => {
            eprintln!("cannot open state root: {}", err.message);
            return 1;
        }
    };
    let mock = std::env::var("LUNA_DESKTOP_MOCK")
        .map(|v| v == "1")
        .unwrap_or(false);
    let headed = std::env::var("LUNA_DESKTOP_HEADED")
        .map(|v| v == "1")
        .unwrap_or(false);
    let adapter: Arc<dyn luna_desktop_core::PlatformAdapter + Send + Sync> = if mock {
        Arc::new(MockAdapter::new_with_root(&root))
    } else if cfg!(target_os = "macos") {
        Arc::new(luna_desktop_macos::MacosAdapter::new())
    } else if cfg!(target_os = "windows") {
        Arc::new(luna_desktop_windows::WindowsAdapter::new())
    } else {
        Arc::new(luna_desktop_linux::LinuxAdapter::new())
    };
    let engine = Arc::new(luna_desktop_policy::PolicyEngine::load(&root));
    let server = Arc::new(Server {
        root,
        adapter,
        engine,
        mock,
        headed,
        active_session: Mutex::new(None),
        cancelled: Mutex::new(HashSet::new()),
    });
    // A reader thread forwards stdin lines so the main loop can
    // wait on a worker and still see cancellations.
    let (line_tx, line_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = BufReader::new(stdin);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = line_tx.send(String::new());
                    return;
                }
                Ok(_) => {
                    if line_tx.send(line).is_err() {
                        return;
                    }
                }
            }
        }
    });
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    // Buffered requests that arrived while a call was in flight.
    let mut pending: Vec<String> = Vec::new();
    loop {
        let line = if let Some(line) = pending.first().cloned() {
            pending.remove(0);
            line
        } else {
            match line_rx.recv() {
                Ok(line) => line,
                Err(_) => return 0,
            }
        };
        if line.is_empty() {
            return 0; // stdin closed.
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.len() > 4 * 1024 * 1024 {
            write_response(
                &mut out,
                &json!({"jsonrpc": "2.0", "id": Value::Null, "error": {"code": -32700, "message": "message exceeds the 4 MiB cap"}}),
            );
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => {
                write_response(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": Value::Null, "error": {"code": -32700, "message": "parse error"}}),
                );
                continue;
            }
        };
        // Notifications have no id and get no response.
        let Some(id) = request.get("id").cloned() else {
            handle_notification(&server, &request);
            continue;
        };
        let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
        match method {
            "initialize" => write_response(
                &mut out,
                &json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "luna-desktop", "version": luna_desktop_core::error::LUNA_VERSION},
                    },
                }),
            ),
            "ping" => write_response(&mut out, &json!({"jsonrpc": "2.0", "id": id, "result": {}})),
            "tools/list" => write_response(
                &mut out,
                &json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools_list()}}),
            ),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or(Value::Null);
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                let token = params
                    .get("_meta")
                    .and_then(|m| m.get("progressToken"))
                    .cloned()
                    .unwrap_or_else(|| id.clone());
                let result = call_tool(
                    &server,
                    &mut out,
                    &line_rx,
                    &mut pending,
                    &id,
                    &token,
                    name,
                    &arguments,
                );
                if let Some(result) = result {
                    write_response(
                        &mut out,
                        &json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    );
                }
                // `None` means the call was cancelled: no response.
            }
            _ => write_response(
                &mut out,
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {method}")}}),
            ),
        }
    }
}

/// A notification from the client (no id, no response).
fn handle_notification(server: &Server, request: &Value) {
    if request.get("method").and_then(|v| v.as_str()) != Some("notifications/cancelled") {
        return;
    }
    if let Some(request_id) = request
        .get("params")
        .and_then(|p| p.get("requestId"))
        .map(|v| serde_json::to_string(v).unwrap_or_default())
        && let Ok(mut cancelled) = server.cancelled.lock()
    {
        cancelled.insert(request_id.to_string());
    }
}

/// Write one JSON-RPC message to stdout.
fn write_response(out: &mut impl Write, response: &Value) {
    let _ = writeln!(
        out,
        "{}",
        serde_json::to_string(response).unwrap_or_default()
    );
    let _ = out.flush();
}

/// Write one progress notification.
fn write_progress(out: &mut impl Write, token: &Value, progress: u64) {
    write_response(
        out,
        &json!({
            "jsonrpc": "2.0",
            "method": "notifications/progress",
            "params": {"progressToken": token, "progress": progress, "total": 100},
        }),
    );
}

/// The 75 tools, with schemas that include the v2 fields.
fn tools_list() -> Vec<Value> {
    luna_desktop_core::commands::mcp_tool_names()
        .iter()
        .map(|name| {
            json!({
                "name": name,
                "description": format!("Luna Desktop command {name} (MCP v2, in-process; see `luna-desktop skills get desktop`)."),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "timeout_ms": {"type": "integer", "description": "Per-call timeout in ms (default 30000, max 120000)."},
                        "session": {"type": "string", "description": "Session id; activates the session for later calls."},
                        "approval_id": {"type": "string", "description": "Approval id for a high-risk action."},
                        "dry_run": {"type": "boolean", "description": "Report what would happen without acting."},
                        "secret_value": {"type": "string", "description": "Secret value for type/set-value/clipboard-set; never logged or traced."},
                    },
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

/// A secret value extracted from the arguments, if the call
/// carries one. `secret_value`, `value: {"secret": ...}`, or
/// `secret: true` with a string `value`.
fn extract_secret(arguments: &Value) -> Option<String> {
    if let Some(secret) = arguments.get("secret_value").and_then(|v| v.as_str()) {
        return Some(secret.to_string());
    }
    if let Some(secret) = arguments
        .get("value")
        .and_then(|v| v.get("secret"))
        .and_then(|v| v.as_str())
    {
        return Some(secret.to_string());
    }
    if arguments.get("secret").and_then(|v| v.as_bool()) == Some(true) {
        return arguments
            .get("value")
            .and_then(|v| v.as_str())
            .map(str::to_string);
    }
    None
}

/// Convert MCP arguments into CLI arguments, with the secret (if
/// any) as the `--value` flag. Control fields (`timeout_ms`,
/// `session`, `secret_value`, `secret`) never reach the CLI. The
/// secret travels in memory only — MCP v2 is in-process, so it
/// never appears in a child-process argv.
fn arguments_to_cli(
    command: &str,
    leaf: &[String],
    arguments: &Value,
    secret: Option<&str>,
) -> Vec<String> {
    let mut cli: Vec<String> = Vec::new();
    cli.extend(leaf.iter().cloned());
    let Some(obj) = arguments.as_object() else {
        if let Some(secret) = secret {
            cli.push("--value".to_string());
            cli.push(secret.to_string());
        }
        return cli;
    };
    let mut flags: Vec<String> = Vec::new();
    for (key, value) in obj {
        if matches!(
            key.as_str(),
            "timeout_ms" | "session" | "secret_value" | "secret"
        ) {
            continue;
        }
        if secret.is_some() && key == "value" {
            continue;
        }
        let flag = format!("--{}", key.replace('_', "-"));
        match value {
            Value::String(text) => {
                // `type` / `set-value` values travel as `--value`:
                // the pipeline reads the value from the flag (or
                // stdin), and positional 0 is the ref.
                if (key == "value" || key == "text") && matches!(command, "type" | "set-value") {
                    flags.push("--value".to_string());
                    flags.push(text.clone());
                } else if key == "ref" || key == "target" {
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
    if let Some(secret) = secret {
        flags.push("--value".to_string());
        flags.push(secret.to_string());
    }
    cli.extend(flags);
    cli
}

/// Run one tool call in-process on a worker thread, streaming
/// progress while it runs. Returns `None` when the call was
/// cancelled (no response is sent).
#[allow(clippy::too_many_arguments)]
fn call_tool(
    server: &Arc<Server>,
    out: &mut impl Write,
    line_rx: &mpsc::Receiver<String>,
    pending: &mut Vec<String>,
    id: &Value,
    token: &Value,
    name: &str,
    arguments: &Value,
) -> Option<Value> {
    let Some((command, leaf)) = tool_to_command(name) else {
        return Some(
            json!({"content": [{"type": "text", "text": format!("unknown tool: {name}")}], "isError": true}),
        );
    };
    let timeout_ms = arguments
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(100, MAX_TIMEOUT_MS);
    let session_id = server.session_for(arguments);
    let secret = extract_secret(arguments);
    let secret_command = matches!(command.as_str(), "type" | "set-value" | "clipboard-set");
    let is_secret = secret.is_some() && secret_command;
    let cli_args = arguments_to_cli(&command, &leaf, arguments, secret.as_deref());
    let id_key = serde_json::to_string(id).unwrap_or_default();
    let (result_tx, result_rx) = mpsc::channel::<(luna_desktop_core::Envelope, i32)>();
    let server_worker = Arc::clone(server);
    let command_worker = command.clone();
    let cli_worker = cli_args.clone();
    let session_worker = session_id.clone();
    std::thread::spawn(move || {
        let ctx = Context {
            adapter: server_worker.adapter.as_ref(),
            root: server_worker.root.clone(),
            policy: if server_worker.headed {
                InteractionPolicy::headed()
            } else {
                InteractionPolicy::headless()
            },
            session_id: session_worker,
            mock: server_worker.mock,
            daemon_mode: true,
            engine: Arc::clone(&server_worker.engine),
            dry_run: false,
            approval_id: None,
            approver: None,
            agent_id: None,
        };
        let outcome = dispatch::dispatch(&ctx, &command_worker, &cli_worker);
        let _ = result_tx.send(outcome);
    });
    write_progress(out, token, 0);
    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);
    let mut progress = 0u64;
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            // Timeout: the worker keeps running detached; the call
            // is cancelled from the client's point of view.
            let err = LunaError::timeout(format!(
                "MCP v2 call '{name}' exceeded the per-call timeout of {timeout_ms} ms (the underlying action may still complete in the background)"
            ));
            let envelope = luna_desktop_core::Envelope::err(&command, &err);
            record_trace(server, &command, &session_id, &envelope, is_secret);
            return Some(mcp_result(&command, &envelope, None));
        }
        // Drain any lines that arrived while waiting: a
        // cancellation for this call, or a later request to
        // buffer.
        while let Ok(line) = line_rx.try_recv() {
            if line.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value.get("id").is_none()
            {
                let notification = value;
                handle_notification(server, &notification);
            } else {
                pending.push(line);
            }
        }
        if server
            .cancelled
            .lock()
            .map(|cancelled| cancelled.contains(&id_key))
            .unwrap_or(false)
        {
            return None;
        }
        match result_rx.recv_timeout(Duration::from_millis(
            PROGRESS_TICK_MS.min(remaining.as_millis() as u64),
        )) {
            Ok((envelope, _code)) => {
                write_progress(out, token, 100);
                // A session start activates the session for later
                // calls (real MCP-level sessions).
                if command == "session"
                    && leaf.first().map(String::as_str) == Some("start")
                    && let Some(started_id) = envelope
                        .data
                        .as_ref()
                        .and_then(|d| d.get("session"))
                        .and_then(|s| s.get("id"))
                        .and_then(|v| v.as_str())
                    && let Ok(mut active) = server.active_session.lock()
                {
                    *active = Some(started_id.to_string());
                }
                // An explicit `session` argument also activates.
                if let Some(arg_session) = arguments.get("session").and_then(|v| v.as_str())
                    && let Ok(mut active) = server.active_session.lock()
                {
                    *active = Some(arg_session.to_string());
                }
                record_trace(server, &command, &session_id, &envelope, is_secret);
                let scrub = if is_secret { secret.clone() } else { None };
                return Some(mcp_result(&command, &envelope, scrub.as_deref()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                progress = (progress + 10).min(90);
                write_progress(out, token, progress);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let err = LunaError::internal("MCP v2 worker ended without a result");
                let envelope = luna_desktop_core::Envelope::err(&command, &err);
                return Some(mcp_result(&command, &envelope, None));
            }
        }
    }
}

/// Build the MCP result for an envelope. When `scrub` is set, the
/// secret is replaced in the reply text before it is sent.
fn mcp_result(command: &str, envelope: &luna_desktop_core::Envelope, scrub: Option<&str>) -> Value {
    let mut text = envelope.to_json();
    if let Some(secret) = scrub
        && !secret.is_empty()
    {
        text = text.replace(secret, "[REDACTED]");
    }
    let is_error = !envelope.ok;
    let mut content: Vec<Value> = vec![json!({"type": "text", "text": text})];
    if command == "screenshot"
        && !is_error
        && let Some(image) = envelope
            .data
            .as_ref()
            .and_then(|d| d.get("image_base64"))
            .and_then(|v| v.as_str())
    {
        content.push(json!({"type": "image", "data": image, "mimeType": "image/png"}));
    }
    json!({"content": content, "isError": is_error})
}

/// Trace one MCP v2 call. Argument values are never written; for a
/// secret call, nothing but the command and outcome is recorded.
fn record_trace(
    server: &Server,
    command: &str,
    session_id: &Option<String>,
    envelope: &luna_desktop_core::Envelope,
    is_secret: bool,
) {
    let mut writer =
        match luna_desktop_core::trace::TraceWriter::open(&server.root, session_id.as_deref()) {
            Ok(writer) => writer,
            Err(_) => return,
        };
    let event = json!({
        "kind": "mcp-v2",
        "command": command,
        "ok": envelope.ok,
        "secret": is_secret,
        "pid": std::process::id(),
    });
    let _ = writer.append(&event);
}
