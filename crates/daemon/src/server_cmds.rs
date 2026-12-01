//! Daemon command handlers: the `daemon` / `task` subcommands,
//! post-dispatch bookkeeping (held input, session activation,
//! cursor overlay), and metrics recording.

use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use luna_desktop_core::error::{Envelope, LunaError};

use crate::server::DaemonServer;
use crate::server_conn::flag_value;

impl<A: luna_desktop_core::PlatformAdapter + Send + Sync + 'static> DaemonServer<A> {
    /// `daemon` subcommands: status, stop, metrics, subscribe.
    pub(crate) fn handle_daemon_command(&self, args: &[String]) -> Envelope {
        match args.first().map(String::as_str) {
            Some("status") => Envelope::ok("daemon", self.status_json()),
            Some("stop") => {
                self.release_held();
                self.shutdown.store(true, Ordering::SeqCst);
                Envelope::ok("daemon", json!({"stopped": true}))
            }
            Some("metrics") => {
                let metrics = self
                    .metrics
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                Envelope::ok("daemon", metrics.summary())
            }
            Some("subscribe") => {
                let filter = args.get(1).cloned().unwrap_or_default();
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if !filter.is_empty() && !state.subscriptions.contains(&filter) {
                    state.subscriptions.push(filter);
                }
                let subscriptions = state.subscriptions.clone();
                drop(state);
                self.persist();
                Envelope::ok("daemon", json!({"subscriptions": subscriptions}))
            }
            Some("events") => {
                // Shared redacted event stream (N8): newest first
                // is not used; events are oldest-first, capped.
                let limit = flag_value(args, "--limit")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(100usize);
                let events = luna_desktop_core::events::read_events(&self.root, limit);
                Envelope::ok(
                    "daemon",
                    json!({"events": events, "count": events.len(), "limit": limit}),
                )
            }
            Some(other) => Envelope::err(
                "daemon",
                &LunaError::invalid_args(format!(
                    "unknown daemon subcommand '{other}' (status, stop, metrics, subscribe, events)"
                )),
            ),
            None => Envelope::err(
                "daemon",
                &LunaError::invalid_args(
                    "daemon needs a subcommand (status, stop, metrics, subscribe, events)",
                ),
            ),
        }
    }

    /// `task run --steps <file>`: run the task loop in-process with
    /// the daemon's persistent adapter.
    pub(crate) fn handle_task_command(&self, req: &Value, args: &[String]) -> Envelope {
        if args.first().map(String::as_str) != Some("run") {
            return Envelope::err(
                "task",
                &LunaError::invalid_args("task needs `run --steps <file>`"),
            );
        }
        let mut path: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--steps" && i + 1 < args.len() {
                path = Some(args[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
        }
        let Some(path) = path else {
            return Envelope::err(
                "task",
                &LunaError::invalid_args("task run needs --steps <file>"),
            );
        };
        let session_id = {
            self.state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .active_session
                .clone()
        };
        let read_only = session_id
            .as_deref()
            .and_then(|id| luna_desktop_core::session::load_session(&self.root, id).ok())
            .map(|manifest| manifest.read_only)
            .unwrap_or(false);
        let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load_for(
            &self.root,
            session_id.as_deref(),
            read_only,
        ));
        let dry_run = req
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        match crate::task::run_task_file(
            self.adapter.as_ref(),
            &self.root,
            Path::new(&path),
            crate::task::TaskRunOptions::new(
                self.policy,
                session_id,
                self.mock,
                true,
                engine,
                dry_run,
            ),
        ) {
            Ok(report) => {
                // Meter every task step, so `trace show` reflects
                // what the loop actually verified (E7).
                self.record_task_metrics(&report);
                let ok = report.ok;
                let mut data = serde_json::to_value(&report).unwrap_or(Value::Null);
                data["daemon"] = json!(true);
                if ok {
                    Envelope::ok("task", data)
                } else {
                    Envelope::err(
                        "task",
                        &LunaError::closed(
                            luna_desktop_core::error::ErrorCode::ActionFailed,
                            "task stopped on an unrecoverable step",
                        )
                        .with_details(data),
                    )
                }
            }
            Err(err) => Envelope::err("task", &err),
        }
    }

    /// Post-dispatch bookkeeping: held input, session activation,
    /// cursor overlay state.
    pub(crate) fn post_dispatch(&self, command: &str, args: &[String], envelope: &Envelope) {
        if !envelope.ok {
            return;
        }
        match command {
            "key-down" => {
                if let Some(key) = args.first() {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.held.key_down(key);
                    drop(state);
                    self.persist();
                }
            }
            "key-up" => {
                if let Some(key) = args.first() {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.held.key_up(key);
                    drop(state);
                    self.persist();
                }
            }
            "mouse-down" => {
                let button = args.first().map(String::as_str).unwrap_or("left");
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                state.held.mouse_down(button);
                drop(state);
                self.persist();
            }
            "mouse-up" => {
                let button = args.first().map(String::as_str).unwrap_or("left");
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                state.held.mouse_up(button);
                drop(state);
                self.persist();
            }
            "session" => {
                if args.first().map(String::as_str) == Some("start")
                    && let Some(id) = envelope
                        .data
                        .as_ref()
                        .and_then(|d| d.get("session"))
                        .and_then(|s| s.get("id"))
                        .and_then(|v| v.as_str())
                {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.active_session = Some(id.to_string());
                    drop(state);
                    self.persist();
                }
                if args.first().map(String::as_str) == Some("end")
                    && let Some(id) = args.get(1)
                {
                    let active = {
                        self.state
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .active_session
                            .clone()
                    };
                    if active.as_deref() == Some(id.as_str()) {
                        self.release_held();
                        let mut state = self
                            .state
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        state.active_session = None;
                        drop(state);
                        self.persist();
                    }
                }
            }
            "cursor-overlay" => {
                if args.first().map(String::as_str) == Some("start") {
                    let label = flag_value(args, "label").unwrap_or_else(|| "agent".to_string());
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.cursor_overlay = Some(label);
                    drop(state);
                    self.persist();
                }
                if args.first().map(String::as_str) == Some("stop") {
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.cursor_overlay = None;
                    drop(state);
                    self.persist();
                }
            }
            _ => {}
        }
    }

    /// Record one request in the metrics counters.
    pub(crate) fn record_metrics(&self, req: &Value, envelope: &Envelope, latency_ms: u64) {
        let app = req
            .get("app")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if self.mock {
                    "FixtureApp".to_string()
                } else {
                    "unknown".to_string()
                }
            });
        let delivery = envelope
            .data
            .as_ref()
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let error_code = envelope.error.as_ref().map(|e| e.code.clone());
        let mut metrics = self
            .metrics
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        metrics.record(&app, latency_ms, delivery.as_deref(), error_code.as_deref());
        // Vision metrics (E7, Phase 4): a vision action reports
        // `source: vision` and a confidence in its data; a
        // low-confidence refusal reports reason `low_confidence`
        // in the error details.
        let is_vision = envelope
            .data
            .as_ref()
            .and_then(|d| d.get("source"))
            .and_then(|v| v.as_str())
            == Some("vision")
            || envelope
                .error
                .as_ref()
                .and_then(|e| e.details.as_ref())
                .and_then(|d| d.get("reason"))
                .and_then(|v| v.as_str())
                == Some("low_confidence");
        if is_vision {
            let confidence = envelope
                .data
                .as_ref()
                .and_then(|d| d.get("confidence"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let refused = envelope
                .error
                .as_ref()
                .and_then(|e| e.details.as_ref())
                .and_then(|d| d.get("reason"))
                .and_then(|v| v.as_str())
                == Some("low_confidence");
            metrics.record_vision(
                &app,
                confidence,
                delivery.as_deref() == Some("delivered_verified"),
                refused,
            );
        }
        drop(metrics);
        self.persist_metrics();
    }

    /// Record every step of a task run in the metrics counters, so
    /// `trace show` reflects what the loop verified (E7).
    pub(crate) fn record_task_metrics(&self, report: &crate::task::TaskReport) {
        let app = if self.mock { "FixtureApp" } else { "unknown" };
        let mut metrics = self
            .metrics
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for step in &report.steps {
            let delivery = step
                .result
                .as_ref()
                .and_then(|r| r.get("delivery"))
                .and_then(|v| v.as_str());
            let error_code = step
                .error
                .as_ref()
                .and_then(|e| e.get("code"))
                .and_then(|v| v.as_str());
            metrics.record(app, step.latency_ms, delivery, error_code);
        }
        drop(metrics);
        self.persist_metrics();
    }
}
