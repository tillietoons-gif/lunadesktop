//! Phase 6 CLI commands: `record start|stop|list|show`,
//! `replay <script> [--dry-run]`, and `doctor`.
//!
//! These are special commands like `task` / `daemon` / `lease` /
//! `remote` — not part of the 61 desktop commands, so they never
//! reach the 61-command dispatcher and never change the MCP tool
//! count. `replay` runs its script through the built-in task
//! loop, which dispatches every step through the same policy
//! choke point as the CLI, MCP, and FFI.

use std::path::Path;

use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;

/// `luna-desktop record start|stop|list|show`.
pub fn record_command(root: &Path, raw: &[String]) -> i32 {
    let sub = raw.first().map(String::as_str).unwrap_or("list");
    let flag = |name: &str| -> Option<String> {
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == format!("--{name}") && i + 1 < raw.len() {
                return Some(raw[i + 1].clone());
            }
            if let Some(value) = raw[i].strip_prefix(&format!("--{name}=")) {
                return Some(value.to_string());
            }
            i += 1;
        }
        None
    };
    match sub {
        "start" => {
            let name = flag("name")
                .or_else(|| raw.get(1).cloned())
                .unwrap_or_else(|| {
                    let millis = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    format!("rec-{millis}")
                });
            match luna_desktop_core::record::start_recording(root, &name, flag("app").as_deref()) {
                Ok(data) => {
                    println!("{}", Envelope::ok("record", data).to_json());
                    0
                }
                Err(err) => {
                    println!("{}", Envelope::err("record", &err).to_json());
                    err_code(&err)
                }
            }
        }
        "stop" => match luna_desktop_core::record::stop_recording(root) {
            Ok(data) => {
                println!("{}", Envelope::ok("record", data).to_json());
                0
            }
            Err(err) => {
                println!("{}", Envelope::err("record", &err).to_json());
                err_code(&err)
            }
        },
        "list" => {
            let recordings = luna_desktop_core::record::list_recordings(root);
            println!(
                "{}",
                Envelope::ok(
                    "record",
                    serde_json::json!({"recordings": recordings, "active": luna_desktop_core::record::is_recording(root)})
                )
                .to_json()
            );
            0
        }
        "show" => {
            let name = match raw.get(1) {
                Some(name) => name.clone(),
                None => {
                    let err = LunaError::invalid_args("record show needs a recording name");
                    println!("{}", Envelope::err("record", &err).to_json());
                    return 2;
                }
            };
            match luna_desktop_core::record::read_script(root, &name) {
                Ok(script) => {
                    println!(
                        "{}",
                        Envelope::ok(
                            "record",
                            serde_json::json!({"recording": name, "script": script})
                        )
                        .to_json()
                    );
                    0
                }
                Err(err) => {
                    println!("{}", Envelope::err("record", &err).to_json());
                    err_code(&err)
                }
            }
        }
        other => {
            let err = LunaError::invalid_args(format!(
                "unknown record subcommand '{other}' (start, stop, list, show)"
            ));
            println!("{}", Envelope::err("record", &err).to_json());
            2
        }
    }
}

/// `luna-desktop replay <script|name> [--dry-run]`.
///
/// The script may be a path to a JSON file or the bare name of a
/// finished recording under `<state root>/recordings/`. Replay
/// runs statelessly through the task loop: every step goes
/// through the same policy choke point and the same ref-action
/// pipeline as a live command, and the report gives pass/fail
/// per step. A replay in progress is never recorded itself.
#[allow(clippy::too_many_arguments)]
pub fn replay_command(
    root: &Path,
    raw: &[String],
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> i32 {
    let dry_run = dry_run || raw.iter().any(|a| a == "--dry-run");
    let target = match raw.iter().find(|a| !a.starts_with('-')) {
        Some(target) => target.clone(),
        None => {
            let err = LunaError::invalid_args("replay needs a script file or recording name");
            println!("{}", Envelope::err("replay", &err).to_json());
            return 2;
        }
    };
    // A bare name resolves to a finished recording; anything
    // else is a path (relative to the working directory).
    let path = if !target.contains('/') && !target.ends_with(".json") {
        match luna_desktop_core::record::script_path(root, &target) {
            Ok(path) => path,
            Err(err) => {
                println!("{}", Envelope::err("replay", &err).to_json());
                return 2;
            }
        }
    } else {
        std::fs::canonicalize(&target).unwrap_or_else(|_| std::path::PathBuf::from(&target))
    };
    if !path.exists() {
        let err = LunaError::invalid_args(format!(
            "no replay script at {} (see `record list`)",
            path.display()
        ));
        println!("{}", Envelope::err("replay", &err).to_json());
        return 2;
    }
    // Guard: the task loop's own dispatches must not be recorded.
    let outcome = replay_script_report(root, &path, policy, session_id, mock, dry_run);
    match outcome {
        Ok((report, ok)) => {
            let data = serde_json::json!({
                "script": path.to_string_lossy(),
                "dry_run": dry_run,
                "report": report,
            });
            if ok {
                println!("{}", Envelope::ok("replay", data).to_json());
                0
            } else {
                let err = LunaError::closed(
                    luna_desktop_core::error::ErrorCode::ActionFailed,
                    "replay stopped on a failing step",
                )
                .with_details(data);
                println!("{}", Envelope::err("replay", &err).to_json());
                1
            }
        }
        Err(err) => {
            println!("{}", Envelope::err("replay", &err).to_json());
            err_code(&err)
        }
    }
}

/// Run a replay script file through the task loop and return
/// `(report, ok)`. Shared by `replay` and by `relay replay` (R5),
/// which runs the same report and adds the recorded video + sync
/// table around it. The replay guard is held for the run, so a
/// replay in progress is never recorded itself.
#[allow(clippy::too_many_arguments)]
pub fn replay_script_report(
    root: &Path,
    path: &Path,
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> Result<(serde_json::Value, bool), LunaError> {
    let _ = luna_desktop_core::record::create_replay_guard(root);
    let outcome = replay_local(root, path, policy, session_id, mock, dry_run);
    luna_desktop_core::record::remove_replay_guard(root);
    outcome
}

/// Run the script file through the task loop, statelessly.
fn replay_local(
    root: &Path,
    path: &Path,
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> Result<(serde_json::Value, bool), LunaError> {
    let mock_adapter = MockAdapter::new_with_root(root);
    let linux_adapter = luna_desktop_linux::LinuxAdapter::new();
    let macos_adapter = luna_desktop_macos::MacosAdapter::new();
    let windows_adapter = luna_desktop_windows::WindowsAdapter::new();
    let adapter: &dyn luna_desktop_core::PlatformAdapter = if mock {
        &mock_adapter
    } else if cfg!(target_os = "macos") {
        &macos_adapter
    } else if cfg!(target_os = "windows") {
        &windows_adapter
    } else {
        &linux_adapter
    };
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
    let report = luna_desktop_daemon::task::run_task_file(
        adapter,
        root,
        path,
        luna_desktop_daemon::task::TaskRunOptions::new(
            policy, session_id, mock, false, engine, dry_run,
        ),
    )?;
    let ok = report.ok;
    let value = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
    Ok((value, ok))
}

/// `luna-desktop doctor`: host checks, each ok/warn/fail with a fix.
pub fn doctor_command(root: &Path, mock: bool) -> i32 {
    let data = luna_desktop_core::doctor::run_doctor(root, mock);
    println!("{}", Envelope::ok("doctor", data).to_json());
    0
}

/// Exit code for a structured error: 2 for argument errors, else 1.
fn err_code(err: &LunaError) -> i32 {
    if err.code == luna_desktop_core::error::ErrorCode::InvalidArgs {
        2
    } else {
        1
    }
}
