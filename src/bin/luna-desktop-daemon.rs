//! `luna-desktop-daemon`: the long-lived daemon binary.
//!
//! On start it recovers from any previous daemon's state file
//! (crash recovery: held input released, in-flight actions
//! `unknown`, active session resumed from its manifest), refuses
//! to start if another daemon is alive, then serves requests on
//! the Unix socket at `<root>/daemon.sock` until `daemon stop`.
//! The daemon holds one adapter for its lifetime, so the mock
//! tree, sessions, held input, subscriptions, and metrics persist
//! across CLI invocations.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;
use luna_desktop_core::state;
use luna_desktop_daemon::server::DaemonServer;
use luna_desktop_daemon::state::{self as daemon_state, DaemonState};

fn main() {
    let code = real_main();
    std::process::exit(code);
}

fn real_main() -> i32 {
    let argv: Vec<String> = std::env::args().collect();
    let headed = argv.iter().any(|a| a == "--headed");
    let root = match state::ensure_state_root() {
        Ok(root) => root,
        Err(err) => {
            eprintln!(
                "{}",
                luna_desktop_core::Envelope::err("daemon", &err).to_json()
            );
            return 1;
        }
    };
    // Crash recovery first: a stale state file from a dead daemon.
    let recovery = match daemon_state::recover(&root) {
        Ok(report) => report,
        Err(err) => {
            eprintln!(
                "{}",
                luna_desktop_core::Envelope::err("daemon", &err).to_json()
            );
            return 1;
        }
    };
    if let Some(report) = &recovery {
        eprintln!(
            "daemon crash recovery: released {} keys, {} buttons, {} in-flight actions unknown, resumed session {:?}",
            report.released_keys.len(),
            report.released_buttons.len(),
            report.in_flight_unknown.len(),
            report.resumed_session
        );
    }
    if luna_desktop_daemon::client::daemon_running(&root) {
        let err = luna_desktop_core::error::LunaError::invalid_args(
            "a luna-desktop daemon is already running for this state root",
        );
        eprintln!(
            "{}",
            luna_desktop_core::Envelope::err("daemon", &err).to_json()
        );
        return 1;
    }
    let mock = std::env::var("LUNA_DESKTOP_MOCK")
        .map(|v| v == "1")
        .unwrap_or(false);
    let policy = if headed {
        InteractionPolicy::headed()
    } else {
        InteractionPolicy::headless()
    };
    let initial = DaemonState {
        pid: std::process::id(),
        started_at_ms: daemon_state::now_ms(),
        active_session: recovery.as_ref().and_then(|r| r.resumed_session.clone()),
        ..Default::default()
    };
    if let Err(err) = daemon_state::save_state(&root, &initial) {
        eprintln!(
            "{}",
            luna_desktop_core::Envelope::err("daemon", &err).to_json()
        );
        return 1;
    }
    if mock {
        let adapter = Arc::new(MockAdapter::new_with_root(&root));
        let server = DaemonServer::new(adapter, &root, policy, true, initial, recovery);
        return serve(server);
    }
    if cfg!(target_os = "macos") {
        let adapter = Arc::new(luna_desktop_macos::MacosAdapter::new());
        let server = DaemonServer::new(adapter, &root, policy, false, initial, recovery);
        return serve(server);
    }
    if cfg!(target_os = "windows") {
        let adapter = Arc::new(luna_desktop_windows::WindowsAdapter::new());
        let server = DaemonServer::new(adapter, &root, policy, false, initial, recovery);
        return serve(server);
    }
    let adapter = Arc::new(luna_desktop_linux::LinuxAdapter::new());
    let server = DaemonServer::new(adapter, &root, policy, false, initial, recovery);
    serve(server)
}

fn serve<A: luna_desktop_core::PlatformAdapter + Send + Sync + 'static>(
    server: DaemonServer<A>,
) -> i32 {
    match server.serve_unix() {
        Ok(()) => 0,
        Err(err) => {
            eprintln!(
                "{}",
                luna_desktop_core::Envelope::err("daemon", &err).to_json()
            );
            1
        }
    }
}
