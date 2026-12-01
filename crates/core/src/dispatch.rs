//! Command dispatch: every surface (CLI, MCP child process, FFI)
//! funnels through this one function, so behaviour cannot drift
//! between surfaces.
//!
//! Ref-action pipeline: strict resolve, preflight, dispatch, then a
//! postcondition readback poll every 50 ms up to 400 ms, reporting
//! `delivered_verified`, `delivered_unverified`, or `not_delivered`.
//! There is never an unconditional success flag.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::adapter::PlatformAdapter;
use crate::commands::{COMMANDS, HELD_INPUT_COMMANDS};
use crate::error::{Delivery, Envelope, ErrorCode, LunaError};
use crate::policy::{ApproverFn, InteractionPolicy, PolicyEngine};

/// Ref actions checked against input leases (N8): the 16
/// act-on-a-ref commands.
pub const REF_ACTION_COMMANDS: &[&str] = &[
    "click",
    "double-click",
    "triple-click",
    "right-click",
    "type",
    "set-value",
    "clear",
    "focus",
    "select",
    "toggle",
    "check",
    "uncheck",
    "expand",
    "collapse",
    "scroll",
    "scroll-to",
];

/// `Args` / `parse_args` live in `args.rs`; the re-export keeps
/// the `dispatch::Args` path other modules use.
pub use crate::args::{Args, parse_args};
/// Argument helpers live in `dispatch_cmds.rs`; the re-export
/// keeps the `dispatch::` paths other modules use.
pub(crate) use crate::dispatch_cmds::{read_stdin_value, secret_value, xy};
/// Host checks live in `host.rs`; `doctor` reads D-Bus state
/// through this path.
pub use crate::host::{dbus_state, host_permissions, host_status, remote_active};

/// Invocation context for one dispatch.
pub struct Context<'a> {
    /// Platform adapter for this invocation.
    pub adapter: &'a dyn PlatformAdapter,
    /// State root.
    pub root: PathBuf,
    /// Headless / headed policy.
    pub policy: InteractionPolicy,
    /// Selected session id, if any.
    pub session_id: Option<String>,
    /// Whether the mock adapter is in use (`LUNA_DESKTOP_MOCK=1`).
    pub mock: bool,
    /// Whether this dispatch runs inside the daemon (held input allowed).
    pub daemon_mode: bool,
    /// Policy engine (TOML file, approvals, audit log).
    pub engine: Arc<PolicyEngine>,
    /// Dry-run mode: report what would happen, without acting.
    pub dry_run: bool,
    /// Approval id supplied with this call (second call of an
    /// approval flow).
    pub approval_id: Option<String>,
    /// Interactive approver (the CLI prompt); `None` on MCP, the
    /// daemon, the task loop, and FFI.
    pub approver: Option<ApproverFn>,
    /// Named agent acting in this invocation (`--agent-id` /
    /// `LUNA_DESKTOP_AGENT_ID`). Used for input-lease checks; `None`
    /// means "no agent identity", which is never lease-checked.
    pub agent_id: Option<String>,
}

/// Dispatch one command. Returns the envelope and the process exit
/// code (0 success, 1 structured error, 2 argument / parse error).
///
/// Every command goes through the policy choke point
/// ([`crate::policy::authorize`]) before it runs, and its outcome
/// is written to the audit log. There are no side doors: CLI, MCP,
/// FFI, daemon, batch, and the task loop all arrive here.
pub fn dispatch(ctx: &Context<'_>, command: &str, raw: &[String]) -> (Envelope, i32) {
    if !COMMANDS.contains(&command) {
        let err = LunaError::invalid_args(format!("unknown command '{command}'"))
            .with_suggestion("Run `luna-desktop --help` for the command list.");
        return (Envelope::err(command, &err), 2);
    }
    let args = parse_args(raw);
    // `--redact` must name a real mode; anything else is an argument error.
    if let Some(mode) = args.flag("redact")
        && !matches!(mode, "off" | "standard" | "strict")
    {
        let err = LunaError::invalid_args(format!(
            "--redact must be off, standard, or strict (got '{mode}')"
        ));
        return (Envelope::err(command, &err), 2);
    }
    // Effective context: `--dry-run` and `--approval-id` may arrive
    // as per-command flags (CLI, MCP, batch) as well as globals.
    let eff = Context {
        adapter: ctx.adapter,
        root: ctx.root.clone(),
        policy: ctx.policy,
        session_id: ctx.session_id.clone(),
        mock: ctx.mock,
        daemon_mode: ctx.daemon_mode,
        engine: Arc::clone(&ctx.engine),
        dry_run: ctx.dry_run || args.has("dry-run"),
        approval_id: ctx
            .approval_id
            .clone()
            .or_else(|| args.flag("approval-id").map(str::to_string)),
        approver: ctx.approver,
        agent_id: ctx.agent_id.clone(),
    };
    let req = crate::policy::build_request(&eff, command, &args);
    // R2 pause gate: while Luna is paused (relay viewer or host),
    // new action commands are refused at this choke point — the
    // same point policy already enforces. Observations keep working
    // so the viewer can still see the desktop. The daemon task loop
    // waits instead of failing (pause::wait_while_paused), so a
    // paused task resumes where it stopped.
    // R3: the viewer holding control is exempt — it paused Luna by
    // taking control, and its own actions must run while Luna
    // waits. Every other agent, including Luna, is still refused.
    let holder_exempt = eff.agent_id.as_deref().is_some_and(|agent| {
        crate::pause::control_holder_agent(&eff.root).as_deref() == Some(agent)
    });
    if crate::pause::command_halts_when_paused(command)
        && crate::pause::is_paused(&eff.root)
        && !holder_exempt
    {
        let state = crate::pause::read_pause(&eff.root);
        let err = LunaError::closed(
            ErrorCode::ActionFailed,
            format!(
                "Luna is paused{}; resume from the relay viewer or with `luna-desktop relay resume` before acting",
                if state.by.is_empty() {
                    String::new()
                } else {
                    format!(" (paused by {})", state.by)
                }
            ),
        );
        let envelope = Envelope::err(command, &err);
        crate::policy::audit_outcome(&eff, &req, &envelope);
        return (envelope, 1);
    }
    let (envelope, code) = match crate::policy::authorize(&eff, &req) {
        Ok(()) => {
            // Input-lease check (N8): a ref action against a window
            // leased by another named agent is refused here, after
            // policy and before the action runs.
            let lease_error = if REF_ACTION_COMMANDS.contains(&command) {
                let window = crate::policy::saved_ref_for(&eff, &args)
                    .map(|saved| saved.window_title)
                    .filter(|title| !title.is_empty());
                crate::leases::check_action(&eff.root, eff.agent_id.as_deref(), window.as_deref())
                    .err()
            } else {
                None
            };
            if let Some(err) = lease_error {
                let envelope = Envelope::err(command, &err);
                crate::policy::audit_outcome(&eff, &req, &envelope);
                return (envelope, 1);
            }
            let (envelope, code) = match run(&eff, command, &args) {
                Ok(data) => (
                    Envelope::ok(command, post_process(&eff, command, &args, data)),
                    0,
                ),
                Err(err) => {
                    let exit = if err.code == ErrorCode::InvalidArgs {
                        2
                    } else {
                        1
                    };
                    (Envelope::err(command, &err), exit)
                }
            };
            crate::policy::audit_outcome(&eff, &req, &envelope);
            (envelope, code)
        }
        Err(err) => {
            let envelope = Envelope::err(command, &err);
            crate::policy::audit_outcome(&eff, &req, &envelope);
            (envelope, 1)
        }
    };
    // Recorder hook (Phase 6, N4): a successful command appends
    // one step to the active recording, if any. Recording never
    // fails the action it observes.
    if envelope.ok
        && let Some(data) = &envelope.data
    {
        crate::record::maybe_record(&eff, command, &args, data);
    }
    (envelope, code)
}

/// Post-process a successful result: redact observation output
/// (snapshot / find / get / is) under the active redaction mode,
/// and mark dry-run results.
fn post_process(ctx: &Context<'_>, command: &str, args: &Args, mut data: Value) -> Value {
    if matches!(command, "snapshot" | "find" | "get" | "is") {
        let mode = args
            .flag("redact")
            .map(luna_desktop_policy::redact::RedactionMode::parse)
            .unwrap_or_else(|| ctx.engine.redaction_mode());
        data = luna_desktop_policy::redact::redact_json(&data, mode);
    }
    if ctx.dry_run
        && let Value::Object(map) = &mut data
    {
        map.insert("dry_run".to_string(), Value::Bool(true));
    }
    data
}

fn run(ctx: &Context<'_>, command: &str, args: &Args) -> Result<Value, LunaError> {
    if HELD_INPUT_COMMANDS.contains(&command) {
        if !ctx.daemon_mode {
            return Err(LunaError::action_not_supported(format!(
                "{command} is unavailable in stateless mode (held input needs the daemon, Phase 2)"
            ))
            .with_suggestion("Start the daemon (`luna-desktop daemon start`) and re-run, or use `press`, `mouse-click`, or `drag` instead."));
        }
        return crate::dispatch_cmds::cmd_held(ctx, command, args);
    }
    if !ctx.policy.allows(command) && !ctx.mock {
        return Err(
            LunaError::action_not_supported(format!("{command} requires --headed"))
                .with_suggestion("Re-run with --headed, or use a semantic action instead."),
        );
    }
    // Dry-run: medium and high commands report what would happen
    // without acting. Low (observe / meta) commands run normally —
    // they change nothing — and are marked dry_run in the envelope.
    if ctx.dry_run
        && luna_desktop_policy::tiers::is_action_command(&crate::policy::effective_command(
            command, args,
        ))
    {
        return crate::dryrun::dry_run_action(ctx, command, args);
    }
    match command {
        "snapshot" => crate::observe::cmd_snapshot(ctx, args),
        "find" => crate::observe::cmd_find(ctx, args),
        "get" => crate::observe::cmd_get(ctx, args),
        "is" => crate::observe::cmd_is(ctx, args),
        "screenshot" => crate::observe::cmd_screenshot(ctx, args),
        "list-surfaces" => crate::dispatch_cmds::list_json(ctx.adapter.list_surfaces(), "surfaces"),
        "list-apps" => crate::dispatch_cmds::list_json(ctx.adapter.list_apps(), "apps"),
        "list-windows" => {
            let windows = ctx.adapter.list_windows()?;
            Ok(json!({"windows": windows, "count": crate::dispatch_cmds::windows_len(&windows)}))
        }
        "list-displays" => crate::dispatch_cmds::list_json(ctx.adapter.list_displays(), "displays"),
        "list-notifications" => {
            crate::dispatch_cmds::list_json(ctx.adapter.list_notifications(), "notifications")
        }
        "status" => Ok(crate::host::host_status(ctx)),
        "permissions" => Ok(crate::host::host_permissions()),
        "version" => Ok(json!({
            "name": "luna-desktop",
            "version": crate::error::LUNA_VERSION,
            "envelope_version": crate::error::ENVELOPE_VERSION,
            "abi_major": crate::error::ABI_MAJOR,
        })),
        "skills" => crate::groups::cmd_skills(ctx, args),
        "session" => crate::groups::cmd_session(ctx, args),
        "trace" => crate::groups::cmd_trace(ctx, args),
        "cursor-overlay" => crate::groups::cmd_cursor_overlay(ctx, args),
        "sandbox" => crate::groups_sandbox::cmd_sandbox(ctx, args),
        "batch" => crate::groups::cmd_batch(ctx, args),
        "clipboard-get" => Ok(json!({"text": ctx.adapter.clipboard_get()?})),
        "clipboard-set" => {
            let text = crate::dispatch_cmds::secret_value(args)?;
            ctx.adapter.clipboard_set(&text)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str()}))
        }
        "clipboard-clear" => {
            ctx.adapter.clipboard_clear()?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str()}))
        }
        "launch" => crate::dispatch_cmds::cmd_launch(ctx, args),
        "close-app" => {
            let app = crate::dispatch_cmds::required_app(args)?;
            ctx.adapter.close_app(&app)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "app": app}))
        }
        "focus-window" => crate::dispatch_cmds::window_op(ctx, args, "focus"),
        "resize-window" => crate::dispatch_cmds::window_op(ctx, args, "resize"),
        "move-window" => crate::dispatch_cmds::window_op(ctx, args, "move"),
        "minimize" => crate::dispatch_cmds::window_op(ctx, args, "minimize"),
        "maximize" => crate::dispatch_cmds::window_op(ctx, args, "maximize"),
        "restore" => crate::dispatch_cmds::window_op(ctx, args, "restore"),
        "open-system-surface" => {
            let surface = args
                .positional(0)
                .or_else(|| args.flag("surface"))
                .ok_or_else(|| {
                    LunaError::invalid_args("open-system-surface needs a surface name")
                })?;
            ctx.adapter.open_system_surface(surface)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "surface": surface}))
        }
        "dismiss-notification" => crate::dispatch_cmds::cmd_dismiss(ctx, args, false),
        "dismiss-all-notifications" => {
            ctx.adapter.dismiss_all_notifications()?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str()}))
        }
        "notification-action" => {
            let id = args.positional(0).ok_or_else(|| {
                LunaError::invalid_args("notification-action needs a notification id")
            })?;
            let action = args
                .positional(1)
                .or_else(|| args.flag("action"))
                .unwrap_or("default");
            ctx.adapter.notification_action(id, action)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "id": id}))
        }
        "wait" => crate::dispatch_cmds::cmd_wait(ctx, args),
        "press" => {
            let key = args
                .positional(0)
                .ok_or_else(|| LunaError::invalid_args("press needs a key"))?;
            ctx.adapter.press_key(key)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "key": key}))
        }
        "mouse-move" => {
            let (x, y) = crate::dispatch_cmds::xy(args)?;
            ctx.adapter.mouse_move(x, y)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "x": x, "y": y}))
        }
        "mouse-click" => {
            let (x, y) = crate::dispatch_cmds::xy(args)?;
            let button = args.flag("button").unwrap_or("left");
            ctx.adapter.mouse_click(x, y, button)?;
            Ok(
                json!({"delivery": Delivery::DeliveredUnverified.as_str(), "x": x, "y": y, "button": button}),
            )
        }
        "mouse-wheel" => {
            let dx = args.flag_int("dx").unwrap_or(0);
            let dy = args.flag_int("dy").unwrap_or(0);
            ctx.adapter.mouse_wheel(dx, dy)?;
            Ok(json!({"delivery": Delivery::DeliveredUnverified.as_str(), "dx": dx, "dy": dy}))
        }
        "hover" | "drag" | "scroll" | "scroll-to" => {
            crate::pipeline::cmd_ref_physical(ctx, command, args)
        }
        _ => crate::pipeline::cmd_ref_action(ctx, command, args),
    }
}
