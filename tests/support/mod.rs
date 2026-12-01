//! Shared helpers for the relay integration tests (R4).
//!
//! The R3 flag: three relay servers from cargo test runs were
//! found still running after tests (pids 20955, 21040, 21303).
//! `stop_server` only ran on the happy path — a test that ended
//! another way (a failed `expect`, an early return, a panic)
//! never reached it, and the server, its ffmpeg child, and its
//! indicator window were left behind. The fix is a Drop guard:
//! `RelayServerGuard` owns the server child and stops it when it
//! goes out of scope, whatever way the scope ends. Every live
//! relay test now starts its server through the guard.
//!
//! Included into each integration test crate with
//! `#[path = "support/mod.rs"] mod support;` — a file under
//! `tests/support/` is not itself a test target, so this module
//! is compiled once per test crate that includes it. Not every
//! including crate uses every helper, so dead code is allowed
//! here (each helper is used by at least one crate).
#![allow(dead_code)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Run one CLI command to completion; returns (envelope, code).
/// A private copy of each test file's `run` — the guard needs it
/// to run `relay stop` without borrowing the test's helper.
pub fn run_cli(home: &std::path::Path, args: &[&str]) -> (serde_json::Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.env_remove("DISPLAY");
    cmd.env_remove("WAYLAND_DISPLAY");
    cmd.args(args);
    let output = match cmd.output() {
        Ok(output) => output,
        Err(err) => {
            eprintln!("support: could not run luna-desktop {args:?}: {err}");
            return (serde_json::json!({}), -1);
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).unwrap_or(serde_json::json!({}));
    (value, output.status.code().unwrap_or(-1))
}

/// Pids recorded in a relay active indicator, if the file exists
/// and parses: (server, ffmpeg, indicator).
pub fn active_pids(home: &std::path::Path) -> Vec<u32> {
    let text = match std::fs::read_to_string(home.join("relay").join("active.json")) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    ["pid", "ffmpeg_pid", "indicator_pid"]
        .iter()
        .filter_map(|key| value.get(key).and_then(|v| v.as_u64()).map(|n| n as u32))
        .filter(|pid| *pid > 0)
        .collect()
}

/// Best-effort kill of one pid (Unix `kill`; the guard only runs
/// on Linux in this environment, and `relay stop` is the primary
/// path — this is the backstop for a server that ignored it).
fn kill_pid(pid: u32) {
    let _ = Command::new("kill").arg(pid.to_string()).output();
}

/// Is a pid alive? (`/proc/<pid>` on Linux.)
pub fn pid_alive(pid: u32) -> bool {
    pid > 0 && std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Is anything still listening on (host, port)?
pub fn port_open(host: &str, port: u16) -> bool {
    std::net::TcpStream::connect((host, port)).is_ok()
}

/// The IPv4 a listening socket on `port` is bound to, from
/// `/proc/net/tcp` (Linux): `0.0.0.0` for a `--public` relay,
/// `127.0.0.1` for a loopback-only one. A plain `connect` cannot
/// prove this in this environment — the egress gateway
/// intercepts non-loopback TCP (it accepts the connection and
/// answers with a policy error), so connecting to the LAN IP
/// "succeeds" even when nothing listens there. The bind address
/// in the kernel's socket table is the ground truth instead.
/// Returns `None` when no listening socket owns the port.
pub fn listening_addr(port: u16) -> Option<std::net::Ipv4Addr> {
    let text = std::fs::read_to_string("/proc/net/tcp").ok()?;
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 || fields[3] != "0A" {
            continue; // not LISTEN
        }
        let mut parts = fields[1].split(':');
        let ip_hex = parts.next().unwrap_or("");
        let port_hex = parts.next().unwrap_or("");
        let socket_port = u16::from_str_radix(port_hex, 16).ok()?;
        if socket_port != port {
            continue;
        }
        let ip_num = u32::from_str_radix(ip_hex, 16).ok()?;
        // /proc/net/tcp writes the address little-endian.
        let octets = ip_num.to_le_bytes();
        return Some(std::net::Ipv4Addr::new(
            octets[0], octets[1], octets[2], octets[3],
        ));
    }
    None
}

/// A relay server child that is reliably stopped when it goes
/// out of scope — on the happy path, on an early return, and on
/// a panic (Drop runs during unwinding). Stopping is: `relay
/// stop` first (clean: removes the indicator, audits, kills the
/// recorded ffmpeg + indicator pids), then a kill of the server
/// child if it is still alive after 5 s, then a kill of any
/// ffmpeg / indicator pids the active indicator still names.
/// Drop never panics; failures are reported on stderr so a
/// teardown problem is visible instead of silent.
pub struct RelayServerGuard {
    child: Option<Child>,
    home: PathBuf,
    port: u16,
    stopped: bool,
}

impl RelayServerGuard {
    /// Take ownership of a spawned relay server child.
    pub fn new(child: Child, home: PathBuf, port: u16) -> Self {
        Self {
            child: Some(child),
            home,
            port,
            stopped: false,
        }
    }

    /// The port the server bound.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Set the bound port once the server has written its active
    /// indicator (the port is 0 until then).
    pub fn set_port(&mut self, port: u16) {
        self.port = port;
    }

    /// The server child's pid, if it has not been reaped.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|child| child.id())
    }

    /// `true` when the server child has exited.
    pub fn exited(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(Some(_))),
            None => true,
        }
    }

    /// Wait up to `secs` for the server child to exit.
    pub fn wait_exited(&mut self, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if self.exited() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.exited()
    }

    /// Stop now (idempotent with Drop).
    pub fn stop(&mut self) {
        if !self.stopped {
            self.stop_inner();
            self.stopped = true;
        }
    }

    fn stop_inner(&mut self) {
        // Already stopped cleanly (e.g. the test itself ran
        // `relay stop` or the viewer stopped the relay): the
        // child is gone and no indicator names any pids.
        if self.exited() && active_pids(&self.home).is_empty() {
            return;
        }
        // Pids first: `relay stop` removes the indicator, so read
        // the ffmpeg / indicator pids before calling it.
        let pids = active_pids(&self.home);
        let (stopped, code) = run_cli(&self.home, &["relay", "stop"]);
        let stop_ok = code == 0
            && stopped
                .get("data")
                .and_then(|d| d.get("stopped"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        if !stop_ok {
            eprintln!("support: `relay stop` did not report stopped (code {code}): {stopped}");
        }
        // The server child should exit once the indicator is gone;
        // give it 5 s, then kill it.
        if !self.wait_exited(5) {
            if let Some(child) = self.child.as_mut() {
                eprintln!(
                    "support: relay server pid {} did not exit; killing it",
                    child.id()
                );
                let _ = child.kill();
            }
            let _ = self.wait_exited(5);
        }
        // Backstop: any ffmpeg / indicator pid still alive.
        for pid in pids {
            if pid_alive(pid) {
                eprintln!("support: leftover relay pid {pid} still alive; killing it");
                kill_pid(pid);
            }
        }
        std::thread::sleep(Duration::from_millis(200));
        if let Some(child) = self.child.as_mut() {
            let _ = child.try_wait();
        }
    }
}

impl Drop for RelayServerGuard {
    fn drop(&mut self) {
        if !self.stopped {
            self.stop_inner();
        }
    }
}
