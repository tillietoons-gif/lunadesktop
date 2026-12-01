//! Daemon server: one long-lived process holding sessions, held
//! input, subscriptions, the cursor overlay, and metrics.
//!
//! Transport is a local Unix socket at `<root>/daemon.sock` (Linux;
//! a named pipe on Windows and a Unix socket on macOS — the
//! transport there is a stub in this build, not faked). Every
//! request and response reuses the core JSON envelope. The CLI
//! delegates to the daemon when it is running; the stateless CLI
//! remains available beside it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use luna_desktop_core::PlatformAdapter;
use luna_desktop_core::dispatch::{self, Context};
use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_core::metrics::Metrics;
use luna_desktop_core::policy::InteractionPolicy;

use crate::state::{self, DaemonState, RecoveryReport};

/// The daemon server, generic over the platform adapter it drives.
pub struct DaemonServer<A: PlatformAdapter + Send + Sync + 'static> {
    /// Adapter (mock or platform) held for the daemon's lifetime.
    pub(crate) adapter: Arc<A>,
    /// State root.
    pub(crate) root: PathBuf,
    /// Headless / headed policy.
    pub(crate) policy: InteractionPolicy,
    /// Whether the mock adapter is in use.
    pub(crate) mock: bool,
    /// Mutable daemon state (persisted on every change).
    pub(crate) state: Arc<Mutex<DaemonState>>,
    /// Metrics counters.
    pub(crate) metrics: Arc<Mutex<Metrics>>,
    /// Set when a `daemon stop` request arrives.
    pub(crate) shutdown: Arc<AtomicBool>,
    /// Crash recovery report from this daemon's start, if any.
    pub(crate) last_recovery: Arc<Option<RecoveryReport>>,
}

impl<A: PlatformAdapter + Send + Sync + 'static> Clone for DaemonServer<A> {
    /// Clone shares the adapter, state, metrics, and shutdown flag
    /// (all `Arc`-wrapped); each connection thread gets a handle to
    /// the same server.
    fn clone(&self) -> Self {
        Self {
            adapter: Arc::clone(&self.adapter),
            root: self.root.clone(),
            policy: self.policy,
            mock: self.mock,
            state: Arc::clone(&self.state),
            metrics: Arc::clone(&self.metrics),
            shutdown: Arc::clone(&self.shutdown),
            last_recovery: Arc::clone(&self.last_recovery),
        }
    }
}

impl<A: PlatformAdapter + Send + Sync + 'static> DaemonServer<A> {
    /// Create a server. `initial` is the fresh state for this run
    /// (crash recovery already applied by the caller).
    pub fn new(
        adapter: Arc<A>,
        root: &Path,
        policy: InteractionPolicy,
        mock: bool,
        initial: DaemonState,
        last_recovery: Option<RecoveryReport>,
    ) -> Self {
        Self {
            adapter,
            root: root.to_path_buf(),
            policy,
            mock,
            state: Arc::new(Mutex::new(initial)),
            metrics: Arc::new(Mutex::new(Metrics::default())),
            shutdown: Arc::new(AtomicBool::new(false)),
            last_recovery: Arc::new(last_recovery),
        }
    }

    /// Whether a shutdown was requested.
    pub fn shutdown_requested(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    /// Persist the current state (best effort).
    pub(crate) fn persist(&self) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let _ = state::save_state(&self.root, &state);
    }

    /// Persist the metrics summary (best effort).
    pub(crate) fn persist_metrics(&self) {
        let metrics = self
            .metrics
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _ = metrics.save(&self.root);
    }

    /// Release every held key/button through the adapter (best
    /// effort) and clear the held set.
    pub fn release_held(&self) -> (Vec<String>, Vec<String>) {
        let (keys, buttons) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state.held.release_all()
        };
        for key in &keys {
            let _ = self.adapter.key_up(key);
        }
        for button in &buttons {
            let _ = self.adapter.mouse_up(button);
        }
        self.persist();
        (keys, buttons)
    }

    /// Status JSON for `daemon status`.
    pub fn status_json(&self) -> Value {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let metrics = self
            .metrics
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut out = json!({
            "running": true,
            "pid": state.pid,
            "socket": self.root.join("daemon.sock").to_string_lossy(),
            "active_session": state.active_session,
            "held": state.held.to_json(),
            "subscriptions": state.subscriptions,
            "cursor_overlay": state.cursor_overlay,
            "metrics": metrics.summary(),
        });
        if let Some(recovery) = self.last_recovery.as_ref() {
            out["last_recovery"] = serde_json::to_value(recovery).unwrap_or(Value::Null);
        }
        out
    }

    /// Handle one request object and return its envelope.
    pub fn handle_request(&self, req: &Value) -> Envelope {
        let command = req
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if command.is_empty() {
            return Envelope::err(
                "daemon",
                &LunaError::invalid_args("daemon request needs a command"),
            );
        }
        if let Some(mock) = req.get("mock").and_then(|v| v.as_bool())
            && mock != self.mock
        {
            return Envelope::err(
                &command,
                &LunaError::invalid_args(
                    "daemon mock mode mismatch: the daemon was started with a different LUNA_DESKTOP_MOCK value",
                ),
            );
        }
        let started = Instant::now();
        let envelope = self.dispatch_request(req, &command);
        let latency_ms = started.elapsed().as_millis() as u64;
        self.record_metrics(req, &envelope, latency_ms);
        // Shared redacted event stream (N8): every daemon dispatch
        // is visible to the other agents, with no argument values.
        let agent_id = req.get("agent_id").and_then(|v| v.as_str());
        luna_desktop_core::events::record_event(&self.root, agent_id, &command, &envelope);
        envelope
    }

    /// Dispatch a request (daemon-specific commands first).
    fn dispatch_request(&self, req: &Value, command: &str) -> Envelope {
        let args: Vec<String> = req
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        match command {
            "daemon" => return self.handle_daemon_command(&args),
            "task" => return self.handle_task_command(req, &args),
            _ => {}
        }
        let headed = req.get("headed").and_then(|v| v.as_bool()).unwrap_or(false);
        let policy = if headed {
            InteractionPolicy::headed()
        } else {
            self.policy
        };
        let session_id = req
            .get("session")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| {
                self.state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .active_session
                    .clone()
            });
        // The policy engine is loaded fresh for every request, so
        // edits to policy.toml and new approvals apply at once. The
        // daemon never prompts: a high-risk call without an approval
        // gets the pending-approval result.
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
        let approval_id = req
            .get("approval_id")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let agent_id = req
            .get("agent_id")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // Mark the command in flight (crash recovery reports it).
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state.in_flight.push(command.to_string());
            drop(state);
            self.persist();
        }
        let ctx = Context {
            adapter: self.adapter.as_ref(),
            root: self.root.clone(),
            policy,
            session_id,
            mock: self.mock,
            daemon_mode: true,
            engine,
            dry_run,
            approval_id,
            approver: None,
            agent_id,
        };
        let (envelope, _code) = dispatch::dispatch(&ctx, command, &args);
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            state.in_flight.retain(|c| c != command);
            drop(state);
            self.persist();
        }
        self.post_dispatch(command, &args, &envelope);
        envelope
    }

    /// Serve requests on the Unix socket until `daemon stop`.
    /// Non-Unix hosts: the transport is a stub (named pipe on
    /// Windows, Unix socket on macOS) and this returns
    /// `PLATFORM_NOT_SUPPORTED` instead of faking a daemon.
    #[cfg(unix)]
    pub fn serve_unix(&self) -> Result<(), LunaError> {
        use std::os::unix::net::UnixListener;

        let socket_path = crate::client::socket_path(&self.root);
        if socket_path.exists() {
            let _ = std::fs::remove_file(&socket_path);
        }
        let listener = UnixListener::bind(&socket_path).map_err(|e| {
            LunaError::perm_denied(format!(
                "cannot bind daemon socket {}: {e}",
                socket_path.display()
            ))
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|e| LunaError::internal(format!("cannot set socket nonblocking: {e}")))?;
        let pid_file = state::pid_path(&self.root);
        let _ = std::fs::create_dir_all(state::daemon_dir(&self.root));
        let _ = std::fs::write(&pid_file, std::process::id().to_string());
        while !self.shutdown_requested() {
            match listener.accept() {
                Ok((stream, _)) => {
                    let server = self.clone();
                    std::thread::spawn(move || {
                        crate::server_conn::serve_connection(server, stream)
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    return Err(LunaError::internal(format!("daemon accept failed: {e}")));
                }
            }
        }
        let _ = std::fs::remove_file(&socket_path);
        let _ = std::fs::remove_file(&pid_file);
        Ok(())
    }

    /// Non-Unix transport stub.
    #[cfg(not(unix))]
    pub fn serve_unix(&self) -> Result<(), LunaError> {
        Err(LunaError::platform_not_supported(
            "the daemon socket transport is a stub on this host (Unix socket on Linux/macOS, named pipe on Windows)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_desktop_core::mock::MockAdapter;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-daemon-server-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn server_for(root: &Path) -> DaemonServer<MockAdapter> {
        let adapter = Arc::new(MockAdapter::new_with_root(root));
        let initial = DaemonState {
            pid: std::process::id(),
            started_at_ms: state::now_ms(),
            ..Default::default()
        };
        DaemonServer::new(
            adapter,
            root,
            InteractionPolicy::headless(),
            true,
            initial,
            None,
        )
    }

    #[test]
    fn held_input_via_daemon() {
        let root = tmp_root("held");
        let server = server_for(&root);
        let req = json!({"command": "key-down", "args": ["shift"], "mock": true});
        let env = server.handle_request(&req);
        assert!(env.ok, "key-down failed: {}", env.to_json());
        let held = server
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .held
            .clone();
        assert!(held.keys.contains("shift"));
        let env =
            server.handle_request(&json!({"command": "key-up", "args": ["shift"], "mock": true}));
        assert!(env.ok);
        let held = server
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .held
            .clone();
        assert!(!held.keys.contains("shift"));
        let env = server
            .handle_request(&json!({"command": "mouse-down", "args": ["left"], "mock": true}));
        assert!(env.ok);
        let held = server
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .held
            .clone();
        assert!(held.buttons.contains("left"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_start_activates_for_daemon_callers() {
        let root = tmp_root("session");
        let server = server_for(&root);
        let env = server.handle_request(&json!({"command": "session", "args": ["start", "--id", "run-activation-1"], "mock": true}));
        assert!(env.ok, "session start failed: {}", env.to_json());
        let active = server
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_session
            .clone();
        assert_eq!(active, Some("run-activation-1".to_string()));
        let status = server.status_json();
        assert_eq!(
            status.get("active_session").and_then(|v| v.as_str()),
            Some("run-activation-1")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn metrics_record_actions_and_stale_refs() {
        let root = tmp_root("metrics");
        let server = server_for(&root);
        let _ = server.handle_request(&json!({"command": "status", "mock": true}));
        let env = server
            .handle_request(&json!({"command": "click", "args": ["@snope:e1"], "mock": true}));
        assert!(!env.ok);
        let summary = server.status_json();
        let per_app = summary
            .get("metrics")
            .and_then(|m| m.get("per_app"))
            .and_then(|p| p.get("FixtureApp"))
            .expect("per-app metrics");
        assert_eq!(per_app.get("actions").and_then(|v| v.as_u64()), Some(2));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn daemon_high_risk_needs_approval() {
        // The daemon is a full surface: a high-risk call without an
        // approval is POLICY_DENIED, and the same call with the
        // pending approval id proceeds.
        let root = tmp_root("policy");
        let server = server_for(&root);
        let env = server.handle_request(
            &json!({"command": "clipboard-set", "args": ["--value", "x"], "mock": true}),
        );
        assert!(
            !env.ok,
            "unapproved clipboard-set must fail: {}",
            env.to_json()
        );
        let error = env.error.as_ref().expect("error body");
        assert_eq!(error.code, "POLICY_DENIED");
        let approval_id = error
            .details
            .as_ref()
            .and_then(|d| d.get("approval_id"))
            .and_then(|v| v.as_str())
            .expect("pending approval id")
            .to_string();
        let env = server.handle_request(&json!({"command": "clipboard-set", "args": ["--value", "x", "--approval-id", approval_id], "mock": true}));
        assert!(env.ok, "approved call failed: {}", env.to_json());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn daemon_denied_app_is_policy_denied() {
        let root = tmp_root("deny-app");
        luna_desktop_policy::write_private(
            &luna_desktop_policy::file::policy_path(&root),
            b"version = 1\n[deny]\napps = [\"FixtureApp\"]\n",
        )
        .expect("write policy");
        let server = server_for(&root);
        let env = server.handle_request(
            &json!({"command": "snapshot", "args": ["--app", "FixtureApp"], "mock": true}),
        );
        assert!(!env.ok);
        assert_eq!(
            env.error.as_ref().map(|e| e.code.as_str()),
            Some("POLICY_DENIED")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
