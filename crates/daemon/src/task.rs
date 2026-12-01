//! Built-in task loop (Phase 2, N2 basic): run a goal-level step
//! list as observe-act-verify, with safe retry and mid-task
//! re-snapshot + re-resolve by identity on `STALE_REF`.
//!
//! Step kinds: `snapshot`, `action`, `verify`, `wait`. A step
//! retries only when its `retry` is `"safe"` (the default for
//! action/verify steps); anything else fails the step and stops the
//! task cleanly with the full trace. Callers can still drive the
//! same commands step by step outside the loop.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use luna_desktop_core::PlatformAdapter;
use luna_desktop_core::dispatch::{self, Context};
use luna_desktop_core::error::{Envelope, ErrorCode, LunaError};
use luna_desktop_core::policy::InteractionPolicy;
use luna_desktop_core::refs::{SavedRef, parse_ref};
use luna_desktop_core::state;

/// Task file types live in `task_types.rs`; the re-export keeps
/// the `task::TaskFile` / `task::TaskReport` paths callers use.
pub use crate::task_types::{StepReport, TaskFile, TaskReport, TaskRunOptions, TaskStep};
pub(crate) use crate::task_types::{code_from_str, first_mismatch};

/// Run a task file from disk.
pub fn run_task_file(
    adapter: &dyn PlatformAdapter,
    root: &Path,
    path: &Path,
    options: TaskRunOptions,
) -> Result<TaskReport, LunaError> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        LunaError::invalid_args(format!("cannot read task file {}: {e}", path.display()))
    })?;
    let file: TaskFile = serde_json::from_str(&text)
        .map_err(|e| LunaError::invalid_args(format!("task file is invalid JSON: {e}")))?;
    Ok(run_task(adapter, root, &file, options))
}

/// Run a parsed task.
pub fn run_task(
    adapter: &dyn PlatformAdapter,
    root: &Path,
    file: &TaskFile,
    options: TaskRunOptions,
) -> TaskReport {
    let mut runner = Runner {
        adapter,
        root: root.to_path_buf(),
        policy: options.policy,
        session_id: options.session_id,
        mock: options.mock,
        daemon_mode: options.daemon_mode,
        engine: options.engine,
        dry_run: options.dry_run || file.dry_run,
        last_snapshot_id: None,
    };
    let mut reports = Vec::new();
    for (index, step) in file.steps.iter().enumerate() {
        let report = runner.run_step(index, step);
        let ok = report.ok;
        let error = report.error.clone();
        reports.push(report);
        if !ok {
            return TaskReport {
                name: file.name.clone(),
                ok: false,
                steps: reports,
                stopped_at: Some(index),
                error,
            };
        }
    }
    TaskReport {
        name: file.name.clone(),
        ok: true,
        steps: reports,
        stopped_at: None,
        error: None,
    }
}

/// Task runner state.
struct Runner<'a> {
    adapter: &'a dyn PlatformAdapter,
    root: PathBuf,
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    daemon_mode: bool,
    engine: std::sync::Arc<luna_desktop_policy::PolicyEngine>,
    dry_run: bool,
    last_snapshot_id: Option<String>,
}

impl Runner<'_> {
    /// Dispatch one command through core dispatch. Every step goes
    /// through the same policy choke point as the CLI, MCP, and FFI.
    fn dispatch(&self, command: &str, raw: &[String]) -> (Envelope, i32) {
        let ctx = Context {
            adapter: self.adapter,
            root: self.root.clone(),
            policy: self.policy,
            session_id: self.session_id.clone(),
            mock: self.mock,
            daemon_mode: self.daemon_mode,
            engine: std::sync::Arc::clone(&self.engine),
            dry_run: self.dry_run,
            approval_id: None,
            approver: None,
            agent_id: None,
        };
        dispatch::dispatch(&ctx, command, raw)
    }

    /// Run one step.
    fn run_step(&mut self, index: usize, step: &TaskStep) -> StepReport {
        // R2 pause gate: a paused Luna freezes mid-task. Wait here,
        // before the step starts, instead of failing it or racing
        // ahead — a resume continues the same task where it stopped.
        // The core dispatch choke point also refuses new action
        // commands while paused, so a step cannot slip past this
        // wait through another path.
        luna_desktop_core::pause::wait_while_paused(&self.root);
        let started = Instant::now();
        let mut report = StepReport {
            index,
            kind: step.kind.clone(),
            command: step.command.clone(),
            ok: false,
            attempts: 0,
            recovered: false,
            result: None,
            error: None,
            latency_ms: 0,
        };
        match step.kind.as_str() {
            "snapshot" => {
                let mut raw = Vec::new();
                if let Some(app) = &step.app {
                    raw.push("--app".to_string());
                    raw.push(app.clone());
                }
                if step.vision {
                    raw.push("--vision".to_string());
                }
                report.attempts = 1;
                let (env, _) = self.dispatch("snapshot", &raw);
                if env.ok {
                    self.last_snapshot_id = env
                        .data
                        .as_ref()
                        .and_then(|d| d.get("snapshot_id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    report.ok = true;
                    report.result = env.data;
                } else {
                    report.error = env
                        .error
                        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null));
                }
            }
            "action" => {
                let outcome = self.run_action(step);
                report.attempts = outcome.0;
                report.recovered = outcome.2;
                match outcome.1 {
                    Ok(data) => {
                        report.ok = true;
                        report.result = Some(data);
                    }
                    Err(err) => {
                        report.error =
                            Some(serde_json::to_value(err.to_body()).unwrap_or(Value::Null))
                    }
                }
            }
            "verify" => {
                let outcome = self.run_verify(step);
                report.attempts = outcome.0;
                match outcome.1 {
                    Ok(data) => {
                        report.ok = true;
                        report.result = Some(data);
                    }
                    Err(err) => {
                        report.error =
                            Some(serde_json::to_value(err.to_body()).unwrap_or(Value::Null))
                    }
                }
            }
            "wait" => {
                let ms = step.ms.unwrap_or(0).min(30_000);
                // A recorded replay keeps the wait: the task loop
                // sleeps directly instead of dispatching `wait`.
                luna_desktop_core::record::record_wait(&self.root, ms);
                std::thread::sleep(Duration::from_millis(ms));
                report.attempts = 1;
                report.ok = true;
                report.result = Some(json!({"waited_ms": ms}));
            }
            other => {
                report.attempts = 0;
                report.error = Some(
                    serde_json::to_value(
                        LunaError::invalid_args(format!("unknown task step kind '{other}'"))
                            .to_body(),
                    )
                    .unwrap_or(Value::Null),
                );
            }
        }
        report.latency_ms = started.elapsed().as_millis() as u64;
        // R2 frame-to-snapshot sync: after a snapshot (or an action
        // against the latest snapshot) refresh the relay sync file,
        // so the viewer highlights the element Luna is working from.
        // Failures here never fail the step.
        if report.ok
            && matches!(step.kind.as_str(), "snapshot" | "action")
            && let Some(snapshot_id) = &self.last_snapshot_id
        {
            let _ = luna_desktop_relay::write_sync_for_snapshot(&self.root, snapshot_id);
        }
        report
    }

    /// Resolve a step's ref: `@last:e<N>` substitution, or an
    /// identity object resolved against a fresh snapshot.
    fn resolve_step_ref(&mut self, step: &TaskStep) -> Result<String, LunaError> {
        if let Some(identity) = &step.identity {
            return self.ref_for_identity(identity);
        }
        let raw = step
            .ref_
            .clone()
            .ok_or_else(|| LunaError::invalid_args("this step needs a ref"))?;
        if let Some(rest) = raw.strip_prefix("@last:") {
            let snap = self
                .last_snapshot_id
                .clone()
                .ok_or_else(|| LunaError::invalid_args("@last: used before any snapshot step"))?;
            return Ok(format!("@{snap}:{rest}"));
        }
        Ok(raw)
    }

    /// Find an element by identity (role/name/description) in a
    /// fresh snapshot and return its new ref. The identity may
    /// also name the app and window, which narrow the snapshot
    /// and the match (recorded scripts always carry them).
    fn ref_for_identity(&mut self, identity: &Value) -> Result<String, LunaError> {
        let mut raw = Vec::new();
        if let Some(app) = identity.get("app").and_then(|v| v.as_str())
            && !app.is_empty()
        {
            raw.push("--app".to_string());
            raw.push(app.to_string());
        }
        let (env, _) = self.dispatch("snapshot", &raw);
        if !env.ok {
            return Err(LunaError::closed(
                ErrorCode::ActionFailed,
                "could not snapshot to resolve an identity ref",
            ));
        }
        let snapshot_id = env
            .data
            .as_ref()
            .and_then(|d| d.get("snapshot_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.last_snapshot_id = Some(snapshot_id.clone());
        let map = state::load_refmap(&self.root, &snapshot_id)?;
        let role = identity.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let name = identity.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let description = identity
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let window = identity
            .get("window")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        for saved in &map.refs {
            if saved.role == role
                && (name.is_empty() || saved.name == name)
                && (description.is_empty() || saved.description == description)
                && (window.is_empty() || saved.window_title == window)
            {
                return Ok(saved.render());
            }
        }
        Err(LunaError::closed(
            ErrorCode::ElementNotFound,
            format!(
                "no element matches the identity (role='{role}', name='{name}', description='{description}')"
            ),
        ))
    }

    /// Re-snapshot and re-resolve a saved ref by identity, returning
    /// the fresh ref string. This is the mid-task recovery path.
    fn re_resolve(&mut self, saved: &SavedRef) -> Result<String, LunaError> {
        let (env, _) = self.dispatch("snapshot", &[]);
        if !env.ok {
            return Err(LunaError::timeout(
                "re-snapshot failed during stale-ref recovery",
            ));
        }
        let snapshot_id = env
            .data
            .as_ref()
            .and_then(|d| d.get("snapshot_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.last_snapshot_id = Some(snapshot_id.clone());
        let map = state::load_refmap(&self.root, &snapshot_id)?;
        for candidate in &map.refs {
            if candidate.identity.matches_identity(&saved.identity) {
                return Ok(candidate.render());
            }
        }
        Err(LunaError::closed(
            ErrorCode::StaleRef,
            "element is still absent after re-snapshot (saved_ref_absent)",
        ))
    }

    /// Load the saved ref behind a ref string, for re-resolution.
    fn load_saved(&self, ref_text: &str) -> Result<SavedRef, LunaError> {
        let parsed = parse_ref(ref_text)?;
        let map = state::load_refmap(&self.root, &parsed.snapshot_id)?;
        map.refs
            .into_iter()
            .find(|r| {
                r.number == parsed.number
                    && luna_desktop_core::observe::ref_kind_matches(r, parsed.kind)
            })
            .ok_or_else(|| {
                LunaError::closed(ErrorCode::ElementNotFound, "no such element in snapshot")
            })
    }

    /// Run an action step with safe retry and stale-ref recovery.
    /// Returns (attempts, result, recovered). Ref-less commands
    /// (`clipboard-set`, `clipboard-clear`, `press`) skip ref
    /// resolution; every other action step resolves its ref first.
    /// A `POLICY_DENIED` step fails fast — policy denials are never
    /// retried — and stops the task.
    fn run_action(&mut self, step: &TaskStep) -> (usize, Result<Value, LunaError>, bool) {
        let command = step.command.clone().unwrap_or_default();
        let deadline = Instant::now() + Duration::from_millis(step.timeout_ms.unwrap_or(5_000));
        let safe = step.retry == "safe";
        let mut attempts = 0;
        let mut recovered = false;
        let needs_ref = !matches!(
            command.as_str(),
            "clipboard-set" | "clipboard-clear" | "press"
        );
        let mut current_ref = if needs_ref {
            match self.resolve_step_ref(step) {
                Ok(r) => r,
                Err(e) => return (1, Err(e), false),
            }
        } else {
            String::new()
        };
        let saved = if needs_ref {
            self.load_saved(&current_ref).ok()
        } else {
            None
        };
        loop {
            attempts += 1;
            let mut raw = if needs_ref {
                vec![current_ref.clone()]
            } else {
                Vec::new()
            };
            if let Some(value) = &step.value
                && matches!(
                    command.as_str(),
                    "type" | "set-value" | "select" | "clipboard-set"
                )
            {
                raw.push("--value".to_string());
                raw.push(value.clone());
            }
            if command == "press" {
                raw = vec![step.value.clone().unwrap_or_default()];
            }
            // Per-step approval and dry-run ride the same flags the
            // CLI and MCP use, so the nested dispatch enforces the
            // same policy. A high-risk step without an approval id
            // is denied and stops the task.
            if let Some(id) = &step.approval_id {
                raw.push("--approval-id".to_string());
                raw.push(id.clone());
            }
            if step.dry_run == Some(true) {
                raw.push("--dry-run".to_string());
            }
            let (env, _) = self.dispatch(&command, &raw);
            if env.ok {
                return (attempts, Ok(env.data.unwrap_or(Value::Null)), recovered);
            }
            let err = env.error.map(|body| {
                let mut err = LunaError::new(
                    code_from_str(&body.code),
                    body.message,
                    luna_desktop_core::error::Disposition::not_delivered_unsafe(),
                );
                if let Some(details) = body.details {
                    err = err.with_details(details);
                }
                if let Some(suggestion) = body.suggestion {
                    err = err.with_suggestion(suggestion);
                }
                err
            });
            let err = match err {
                Some(e) => e,
                None => {
                    return (
                        attempts,
                        Err(LunaError::internal("action failed without an error body")),
                        recovered,
                    );
                }
            };
            if !safe || Instant::now() >= deadline {
                return (attempts, Err(err), recovered);
            }
            // Stale ref: re-snapshot + re-resolve by identity, then retry.
            if err.code == ErrorCode::StaleRef
                && let Some(saved) = &saved
                && let Ok(fresh) = self.re_resolve(saved)
            {
                current_ref = fresh;
                recovered = true;
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if err.code == ErrorCode::StaleRef || err.code == ErrorCode::Timeout {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            return (attempts, Err(err), recovered);
        }
    }

    /// Run a verify step: `get` the element and compare `expect`
    /// fields (value, checked, expanded, focused, visible, enabled,
    /// activated). Safe steps poll until the deadline.
    ///
    /// In dry-run mode nothing acted, so there is no postcondition
    /// to check: resolving the ref (proving the element still
    /// exists) is the check, and the step reports what it would
    /// verify instead of failing on a value that was never set.
    fn run_verify(&mut self, step: &TaskStep) -> (usize, Result<Value, LunaError>) {
        if self.dry_run {
            return match self.resolve_step_ref(step) {
                Ok(ref_text) => (
                    1,
                    Ok(json!({"dry_run": true, "ref": ref_text, "would_verify": step.expect})),
                ),
                Err(err) => (1, Err(err)),
            };
        }
        let deadline = Instant::now() + Duration::from_millis(step.timeout_ms.unwrap_or(5_000));
        let safe = step.retry == "safe";
        let mut attempts = 0;
        loop {
            attempts += 1;
            let ref_text = match self.resolve_step_ref(step) {
                Ok(r) => r,
                Err(e) => return (attempts, Err(e)),
            };
            let (env, _) = self.dispatch("get", &[ref_text]);
            if env.ok {
                let element = env
                    .data
                    .as_ref()
                    .and_then(|d| d.get("element"))
                    .cloned()
                    .unwrap_or(Value::Null);
                if let Some(expect) = &step.expect
                    && let Some(mismatch) = first_mismatch(&element, expect)
                {
                    if safe && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    return (
                        attempts,
                        Err(LunaError::closed(
                            ErrorCode::ActionFailed,
                            format!("verification failed: {mismatch}"),
                        )),
                    );
                }
                return (attempts, Ok(json!({"verified": true, "element": element})));
            }
            if safe && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            return (
                attempts,
                Err(LunaError::closed(
                    ErrorCode::ActionFailed,
                    "verification failed: element could not be read",
                )),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_desktop_core::mock::MockAdapter;
    use luna_desktop_core::policy::InteractionPolicy;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-task-pause-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    fn sample_task() -> TaskFile {
        serde_json::from_value(serde_json::json!({
            "name": "pause-test",
            "steps": [
                {"kind": "snapshot", "app": "FixtureApp"},
                {"kind": "action", "command": "click", "ref": "@last:e1"},
                {"kind": "verify", "ref": "@last:e1", "expect": {"activated": true}}
            ]
        }))
        .expect("sample task")
    }

    #[test]
    fn task_loop_halts_while_paused_and_resumes() {
        let root = tmp_root("halts");
        let adapter = MockAdapter::new_with_root(&root);
        let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root));
        let options = TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            engine,
            false,
        );
        let file = sample_task();
        // Pause before starting: no step may run while paused.
        luna_desktop_core::pause::set_paused(&root, true, "viewer:test");
        let probe = root.clone();
        let (tx, rx) = std::sync::mpsc::channel::<TaskReport>();
        let handle = std::thread::spawn(move || {
            let report = run_task(&adapter, &probe, &file, options);
            let _ = tx.send(report);
        });
        // The task must not finish while paused (it blocks before
        // step 0). 1 s is far longer than the unpaused run takes.
        std::thread::sleep(Duration::from_millis(1000));
        assert!(
            rx.try_recv().is_err(),
            "a paused task must not complete any step while paused"
        );
        // The mock tree must be untouched: Submit not activated.
        let tree = std::fs::read_to_string(root.join("mock-tree.json")).unwrap_or_default();
        assert!(
            !tree.contains("\"activated\": true"),
            "no action may have run while paused"
        );
        // Resume: the same task now runs to completion.
        luna_desktop_core::pause::set_paused(&root, false, "");
        let report = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("task must finish after resume");
        handle.join().expect("task thread");
        assert!(report.ok, "task must complete after resume: {report:?}");
        assert_eq!(report.steps.len(), 3);
        assert!(report.steps.iter().all(|s| s.ok));
        // The relay sync file was written from the snapshot step:
        // the viewer can highlight what the task worked on.
        let sync = luna_desktop_relay::current_sync(&root);
        assert!(
            sync.snapshot_id.is_some(),
            "the task must publish frame-to-snapshot sync"
        );
        assert_eq!(sync.name, "Submit");
        let _ = std::fs::remove_dir_all(&root);
    }
}
