//! `luna-desktop` CLI: all 61 commands, 11 global flags, JSON-only
//! output (exit 0 success, 1 structured error, 2 argument error).
//!
//! Adapter selection: `LUNA_DESKTOP_MOCK=1` uses the built-in
//! FixtureApp mock adapter; otherwise the platform adapter for this
//! host (Linux: AT-SPI over D-Bus, which is absent on this headless
//! VM, so observation fails closed with `PERM_DENIED`).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

mod daemon_cli;
mod lease_cli;
mod mcp;
mod mcp_v2;
mod phase6_cli;
mod relay_cli;
mod remote_cli;

use std::io::{IsTerminal, Write};

use luna_desktop_core::dispatch::{self, Context};
use luna_desktop_core::error::LunaError;
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;
use luna_desktop_core::state;

/// Global flags parsed from before the command name.
#[derive(Default, Debug)]
struct Globals {
    trace: bool,
    trace_strict: bool,
    session: Option<String>,
    agent_id: Option<String>,
    headed: bool,
    wait_for: Option<String>,
    wait_for_gone: Option<String>,
    wait_timeout: Option<String>,
    verbose: bool,
    debug: bool,
    screenshot: bool,
    dry_run: bool,
    approval_id: Option<String>,
}

/// Per-invocation run options, bundled so the run helpers stay
/// under clippy's argument limit.
#[derive(Clone)]
struct RunOptions {
    /// Headless / headed policy.
    policy: InteractionPolicy,
    /// Selected session id, if any.
    session_id: Option<String>,
    /// Whether the mock adapter is in use.
    mock: bool,
    /// Dry-run mode.
    dry_run: bool,
    /// Approval id supplied with this call, if any.
    approval_id: Option<String>,
    /// Named agent for this invocation, if any.
    agent_id: Option<String>,
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let code = real_main(&argv);
    std::process::exit(code);
}

fn real_main(argv: &[String]) -> i32 {
    if argv.len() >= 2 && (argv[1] == "--version" || argv[1] == "-V") {
        println!("luna-desktop {}", luna_desktop_core::error::LUNA_VERSION);
        return 0;
    }
    if argv.len() >= 2 && (argv[1] == "--help" || argv[1] == "-h" || argv[1] == "help") {
        print!("{HELP}");
        return 0;
    }
    // Extract global flags that appear before the command name.
    let mut globals = Globals::default();
    let mut index = 1;
    while index < argv.len() {
        let arg = &argv[index];
        match arg.as_str() {
            "--trace" => globals.trace = true,
            "--trace-strict" => globals.trace_strict = true,
            "--headed" => globals.headed = true,
            "--dry-run" => globals.dry_run = true,
            "-v" | "--verbose" => globals.verbose = true,
            "--debug" => globals.debug = true,
            "--screenshot" => globals.screenshot = true,
            "--session" | "--agent-id" | "--wait-for" | "--wait-for-gone" | "--wait-timeout"
            | "--approval-id" => {
                if index + 1 >= argv.len() {
                    eprintln!("{arg} needs a value");
                    return 2;
                }
                let value = argv[index + 1].clone();
                match arg.as_str() {
                    "--session" => globals.session = Some(value),
                    "--agent-id" => globals.agent_id = Some(value),
                    "--wait-for" => globals.wait_for = Some(value),
                    "--wait-for-gone" => globals.wait_for_gone = Some(value),
                    "--wait-timeout" => globals.wait_timeout = Some(value),
                    "--approval-id" => globals.approval_id = Some(value),
                    _ => {}
                }
                index += 1;
            }
            _ => break,
        }
        index += 1;
    }
    if index >= argv.len() {
        eprint!("{HELP}");
        return 2;
    }
    let command = argv[index].clone();
    let mut raw: Vec<String> = argv[index + 1..].to_vec();
    // Global wait flags also apply to the `wait` command.
    if command == "wait" {
        if let Some(target) = &globals.wait_for {
            raw.push("--wait-for".to_string());
            raw.push(target.clone());
        }
        if let Some(target) = &globals.wait_for_gone {
            raw.push("--wait-for-gone".to_string());
            raw.push(target.clone());
        }
        if let Some(timeout) = &globals.wait_timeout {
            raw.push("--wait-timeout".to_string());
            raw.push(timeout.clone());
        }
    }
    if command == "mcp" {
        if raw.iter().any(|a| a == "--v2") {
            return mcp_v2::serve();
        }
        return mcp::serve();
    }
    if command == "mcp-v2" {
        return mcp_v2::serve();
    }
    let root = match state::ensure_state_root() {
        Ok(root) => root,
        Err(err) => {
            let envelope = luna_desktop_core::Envelope::err(&command, &err);
            println!("{}", envelope.to_json());
            return 1;
        }
    };
    let session_id = luna_desktop_core::session::select_session(
        globals.session.as_deref(),
        std::env::var("LUNA_DESKTOP_SESSION").ok().as_deref(),
    );
    let mock = std::env::var("LUNA_DESKTOP_MOCK")
        .map(|v| v == "1")
        .unwrap_or(false);
    let policy = if globals.headed {
        InteractionPolicy::headed()
    } else {
        InteractionPolicy::headless()
    };
    if command == "daemon" {
        return daemon_cli::daemon_command(&root, &raw);
    }
    if command == "remote" {
        return remote_cli::command(
            &root,
            &raw,
            session_id.clone(),
            globals
                .agent_id
                .clone()
                .or_else(|| std::env::var("LUNA_DESKTOP_AGENT_ID").ok()),
            globals.headed,
        );
    }
    if command == "relay" {
        return relay_cli::command(
            &root,
            &raw,
            policy,
            session_id.clone(),
            mock,
            globals.dry_run,
        );
    }
    if command == "lease" {
        return lease_cli::command(
            &root,
            &raw,
            globals
                .agent_id
                .clone()
                .or_else(|| std::env::var("LUNA_DESKTOP_AGENT_ID").ok()),
        );
    }
    if command == "task" {
        return daemon_cli::task_command(
            &root,
            &raw,
            policy,
            session_id.clone(),
            mock,
            globals.dry_run,
        );
    }
    if command == "record" {
        return phase6_cli::record_command(&root, &raw);
    }
    if command == "replay" {
        return phase6_cli::replay_command(
            &root,
            &raw,
            policy,
            session_id.clone(),
            mock,
            globals.dry_run,
        );
    }
    if command == "doctor" {
        return phase6_cli::doctor_command(&root, mock);
    }
    let options = RunOptions {
        policy,
        session_id: session_id.clone(),
        mock,
        dry_run: globals.dry_run,
        approval_id: globals.approval_id,
        agent_id: globals
            .agent_id
            .clone()
            .or_else(|| std::env::var("LUNA_DESKTOP_AGENT_ID").ok()),
    };
    if let Some(code) = maybe_delegate(&root, &command, &raw, &options) {
        return code;
    }
    let code = run_command(&root, &command, &raw, options);
    if globals.trace || globals.trace_strict {
        record_trace(&root, session_id.as_deref(), &command, code);
    }
    let _ = globals.verbose;
    let _ = globals.debug;
    let _ = globals.screenshot;
    code
}

fn run_command(root: &std::path::Path, command: &str, raw: &[String], options: RunOptions) -> i32 {
    let RunOptions {
        policy,
        session_id,
        mock,
        dry_run,
        approval_id,
        agent_id,
    } = options;
    let mock_adapter = MockAdapter::new_with_root(root);
    let linux_adapter = luna_desktop_linux::LinuxAdapter::new();
    let macos_adapter = luna_desktop_macos::MacosAdapter::new();
    let windows_adapter = luna_desktop_windows::WindowsAdapter::new();
    // Platform is chosen at compile time.
    let adapter: &dyn luna_desktop_core::PlatformAdapter = if mock {
        &mock_adapter
    } else if cfg!(target_os = "macos") {
        &macos_adapter
    } else if cfg!(target_os = "windows") {
        &windows_adapter
    } else {
        &linux_adapter
    };
    // The policy engine is loaded per invocation, so edits to
    // policy.toml apply at once. A read-only session overrides the
    // file. The interactive approver is only wired up when stdin is
    // a terminal — a piped or closed stdin can never be prompted,
    // so those calls get the pending-approval result instead.
    let read_only = session_id
        .as_deref()
        .and_then(|id| luna_desktop_core::session::load_session(root, id).ok())
        .map(|manifest| manifest.read_only)
        .unwrap_or(false);
    let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load_for(
        root,
        session_id.as_deref(),
        read_only,
    ));
    let approver = if std::io::stdin().is_terminal() {
        Some(prompt_approval as luna_desktop_policy::ApproverFn)
    } else {
        None
    };
    let ctx = Context {
        adapter,
        root: root.to_path_buf(),
        policy,
        session_id,
        mock,
        daemon_mode: false,
        engine,
        dry_run,
        approval_id,
        approver,
        agent_id,
    };
    let (envelope, code) = dispatch::dispatch(&ctx, command, raw);
    println!("{}", envelope.to_json());
    let _ = std::io::stdout().flush();
    code
}

/// Interactive approval prompt (stderr only; stdout stays JSON).
/// Reads one line from the terminal stdin. Approvals come only from
/// the user here — never from on-screen text.
fn prompt_approval(
    request: &luna_desktop_policy::ApprovalRequest,
) -> luna_desktop_policy::ApprovalDecision {
    use luna_desktop_policy::ApprovalDecision;
    eprintln!("{}", luna_desktop_core::policy::describe_approval(request));
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return ApprovalDecision::Deny;
    }
    match line.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" | "once" => ApprovalDecision::Once,
        "s" | "session" => ApprovalDecision::Session,
        "a" | "always" => ApprovalDecision::Always,
        _ => ApprovalDecision::Deny,
    }
}

/// Delegate one command to a running daemon, if delegation applies.
/// Returns `Some(exit code)` when the command was handled by the
/// daemon (or the daemon was explicitly requested and is absent);
/// `None` means "run statelessly".
/// `LUNA_DESKTOP_DAEMON=1` requires the daemon; `=0` disables
/// delegation; unset auto-detects the socket.
///
/// When the daemon answers with a pending approval and stdin is a
/// terminal, the user is prompted here and the request is re-sent
/// with the approval recorded — the daemon itself never prompts.
fn maybe_delegate(
    root: &std::path::Path,
    command: &str,
    raw: &[String],
    options: &RunOptions,
) -> Option<i32> {
    let session_id = &options.session_id;
    let headed = options.policy.headed;
    let mock = options.mock;
    let dry_run = options.dry_run;
    let approval_id = options.approval_id.as_deref();
    let mode = std::env::var("LUNA_DESKTOP_DAEMON").unwrap_or_default();
    if mode == "0" {
        return None;
    }
    let running = luna_desktop_daemon::client::daemon_running(root);
    if mode == "1" && !running {
        let err = LunaError::action_not_supported(
            "LUNA_DESKTOP_DAEMON=1 but no daemon is running for this state root",
        )
        .with_suggestion("Start it with `luna-desktop daemon start`.");
        println!(
            "{}",
            luna_desktop_core::Envelope::err(command, &err).to_json()
        );
        return Some(1);
    }
    if !running {
        return None;
    }
    let mut req = serde_json::json!({
        "command": command,
        "args": raw,
        "session": session_id,
        "headed": headed,
        "mock": mock,
        "dry_run": dry_run,
        "agent_id": options.agent_id,
    });
    if let Some(id) = approval_id {
        req["approval_id"] = serde_json::json!(id);
    }
    match luna_desktop_daemon::client::send_request(root, &req) {
        Ok(envelope) => {
            let code = envelope_code(&envelope);
            // Pending approval from the daemon: prompt on the
            // terminal and re-send with the approval, if the user
            // agrees. Non-interactive callers keep the pending
            // result as-is.
            if !envelope.ok
                && std::io::stdin().is_terminal()
                && let Some(pending_id) = pending_approval_id(&envelope)
                && let Some(resent) = prompt_and_resend(
                    root,
                    &req,
                    command,
                    session_id,
                    &pending_id,
                    pending_approval_app(&envelope),
                )
            {
                println!("{}", resent.to_json());
                return Some(envelope_code(&resent));
            }
            println!("{}", envelope.to_json());
            Some(code)
        }
        Err(_) => None,
    }
}

/// Exit code for a daemon envelope.
fn envelope_code(envelope: &luna_desktop_core::Envelope) -> i32 {
    if envelope.ok {
        0
    } else if envelope.error.as_ref().map(|e| e.code.as_str()) == Some("INVALID_ARGS") {
        2
    } else {
        1
    }
}

/// Pending approval id in a POLICY_DENIED envelope, if any.
fn pending_approval_id(envelope: &luna_desktop_core::Envelope) -> Option<String> {
    let error = envelope.error.as_ref()?;
    if error.code != "POLICY_DENIED" {
        return None;
    }
    let details = error.details.as_ref()?;
    if details.get("approval_required").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    details
        .get("approval_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// App named in a POLICY_DENIED envelope's details, if any.
fn pending_approval_app(envelope: &luna_desktop_core::Envelope) -> String {
    envelope
        .error
        .as_ref()
        .and_then(|e| e.details.as_ref())
        .and_then(|d| d.get("app"))
        .and_then(|v| v.as_str())
        .unwrap_or("*")
        .to_string()
}

/// Prompt the user for a pending daemon approval and, on approval,
/// re-send the request. Returns the re-sent envelope, or `None`
/// when the user denied (the caller then prints the original).
fn prompt_and_resend(
    root: &std::path::Path,
    req: &serde_json::Value,
    command: &str,
    session_id: &Option<String>,
    pending_id: &str,
    app: String,
) -> Option<luna_desktop_core::Envelope> {
    use luna_desktop_policy::ApprovalDecision;
    let request = luna_desktop_policy::ApprovalRequest {
        id: pending_id.to_string(),
        app,
        command: command.to_string(),
        tier: luna_desktop_policy::RiskTier::High,
        description: format!("high-risk action {command} needs approval"),
    };
    match prompt_approval(&request) {
        ApprovalDecision::Deny => None,
        ApprovalDecision::Once => {
            let mut resent = req.clone();
            resent["approval_id"] = serde_json::json!(pending_id);
            luna_desktop_daemon::client::send_request(root, &resent).ok()
        }
        ApprovalDecision::Session => {
            let engine =
                luna_desktop_policy::PolicyEngine::load_for(root, session_id.as_deref(), false);
            engine.grant_session("*", command);
            luna_desktop_daemon::client::send_request(root, req).ok()
        }
        ApprovalDecision::Always => {
            let engine =
                luna_desktop_policy::PolicyEngine::load_for(root, session_id.as_deref(), false);
            if engine.grant_always("*", command).is_err() {
                return None;
            }
            luna_desktop_daemon::client::send_request(root, req).ok()
        }
    }
}

fn record_trace(root: &std::path::Path, session_id: Option<&str>, command: &str, code: i32) {
    let mut writer = match luna_desktop_core::trace::TraceWriter::open(root, session_id) {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let event = serde_json::json!({
        "kind": "command",
        "command": command,
        "exit_code": code,
        "pid": std::process::id(),
    });
    let _ = writer.append(&event);
}

const HELP: &str = "luna-desktop 1.1.0 — computer use for AI agents\n\
\n\
Usage: luna-desktop [global flags] <command> [args]\n\
\n\
Global flags (13): --trace --trace-strict --session <id> --agent-id <id>\n\
  --headed --wait-for <ref> --wait-for-gone <ref> --wait-timeout <ms>\n\
  -v/--verbose --debug --screenshot --dry-run --approval-id <id>\n\
\n\
Commands (61): snapshot find get is screenshot list-surfaces\n\
  click double-click triple-click right-click type set-value clear focus\n\
  select toggle check uncheck expand collapse scroll scroll-to\n\
  press hover drag mouse-move mouse-click mouse-wheel\n\
  key-down key-up mouse-down mouse-up (refuse in stateless mode)\n\
  launch close-app list-apps list-windows list-displays focus-window\n\
  resize-window move-window minimize maximize restore open-system-surface\n\
  list-notifications dismiss-notification dismiss-all-notifications\n\
  notification-action clipboard-get clipboard-set clipboard-clear\n\
  wait session trace cursor-overlay sandbox\n\
  status permissions version batch skills mcp\n\
  daemon start|stop|status|events|metrics|subscribe\n\
  task run --steps <file>\n\
  record start|stop|list|show   replay <script> [--dry-run]   doctor\n\
  skills generate --app <App> [--version <v>]\n\
  remote serve|connect|stop|status   lease acquire|release|list|show\n\
  relay start|stop|status|link|pause|resume   (Luna Relay R2: watch-only live screen over WSS, pairing + expiring links, pause/stop)\n  relay grant|revoke|grants|takeover        (Luna Relay R3: timed host control grants, hand-back, host take-over)\n\
  mcp --v2 (in-process MCP v2: streaming, timeouts, sessions, secrets)\n\
\n\
Every command prints one JSON envelope. Exit 0 success, 1 structured\n\
error, 2 argument error. Set LUNA_DESKTOP_MOCK=1 to use the built-in\n\
FixtureApp mock adapter. Set LUNA_DESKTOP_DAEMON=1 to require the\n\
daemon (unset auto-detects its socket; =0 disables delegation).\n\
State lives under ~/.luna-desktop (or $LUNA_DESKTOP_HOME).\n\
Policy lives in <state root>/policy.toml (or $LUNA_DESKTOP_POLICY).\n\
High-risk actions (clipboard-set, open-system-surface, sandbox exec)\n\
need approval: run once to get a pending approval id, then re-run\n\
with --approval-id <id>; on a terminal you are prompted instead.\n\
--dry-run reports what an action would do without acting.\n\
\n\
Vision (Phase 4): snapshot --vision and find --vision ground the\n\
screen with local OCR first (tesseract when installed) or with the\n\
labelled fixture adapter when LUNA_DESKTOP_VISION_FIXTURE names a\n\
file. Vision refs look like @s8f3k2p9:v1, carry source \"vision\" and\n\
a confidence score, and refuse below --min-confidence (default 0.7);\n\
confidence below 0.9 needs --headed. snapshot --since <id> returns\n\
only what changed since that snapshot; --depth / --region / --role\n\
limit a snapshot (reported complete: false when truncated).\n\
\n\
Phase 5: `mcp --v2` serves the same 75 tools in-process, with\n\
streaming progress, per-call timeout_ms, real sessions, and secret\n\
values (secret_value) that are never logged or traced. `remote\n\
serve` hosts an encrypted WebSocket (WSS) on 127.0.0.1 with a\n\
self-signed cert under <state root>/remote/; `remote connect\n\
<wss://127.0.0.1:port> <command>` drives it (trust the host cert\n\
with --trust-cert). `sandbox install|create|start|exec|reset|rm`\n\
runs the Linux namespace tier where available. `lease acquire\n\
--window <title> --agent-id <id>` gives one named agent exclusive\n\
input on a window. Python and TypeScript SDKs live in sdks/.\n\
\n\
Phase 6: `record start` records a session into an editable JSON\n\
script under <state root>/recordings/ (actions by stable\n\
identity, waits, assertions); `replay <script>` replays it as a\n\
test with pass/fail per step, through the same policy choke\n\
point as every other surface — replay a script against a\n\
changed UI and it fails honestly on the changed step.\n\
`replay --dry-run` reports what would happen without acting.\n\
`skills generate --app <App>` learns a per-app skill from a\n\
snapshot, stored versioned under <state root>/skills/<app>/.\n\
`doctor` checks permissions, display, D-Bus, AT-SPI, sandbox,\n\
daemon, policy, remote cert, and vision in one run.\n";

#[allow(dead_code)]
fn unused(_err: LunaError) {}
