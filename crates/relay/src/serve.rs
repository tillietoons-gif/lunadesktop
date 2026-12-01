//! Serve a relay session: validate the capture route, start the
//! encrypted WebSocket host (the same one `remote serve` uses),
//! write the active indicator, and show the host a visible
//! indicator window on the real desktop.
//!
//! Host control in R1: the indicator window has one button,
//! "Stop relay" — clicking it stops the whole relay. The host can
//! also always run `luna-desktop relay stop`, which kills the
//! server pid (and the ffmpeg and indicator pids recorded in the
//! active indicator). If the host closes the indicator window some
//! other way, the relay keeps running and the close is logged; the
//! active indicator file remains the source of truth, and `relay
//! stop` still works.

use std::process::{Command, Stdio};
use std::sync::Arc;

use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_remote::Handler;
use serde_json::{Value, json};

use crate::capture::{CaptureConfig, capture_ready, root_size, window_size};
use crate::control::{HostControl, audit_relay, issue_host_link, renew_host_link};
use crate::links::{ensure_pairing, link_expiry_secs};
use crate::platform::{indicator_text, relay_capabilities};
use crate::quality::read_stats;
use crate::session::{
    ActiveInfo, RelaySession, RelayState, epoch_secs, log_line, read_active, relay_dir,
    remove_active, write_active,
};
use crate::stream::RelayStream;
use crate::viewer::VIEWER_HTML;

/// Options for one relay session (from `relay start` flags).
#[derive(Clone, Debug)]
pub struct RelayOptions {
    pub port: u16,
    pub display: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub window_id: Option<u64>,
    /// Start already degraded (Reduced rung) — the `--slow` flag,
    /// for exercising adaptive quality without a real slow network.
    pub slow: bool,
    /// Bind 0.0.0.0 (LAN) instead of loopback — only when the host
    /// explicitly asked for it for this session (`--public`).
    /// Default is loopback-only; there is no public tunnel in R2.
    pub public: bool,
    /// Record this session's video + event timeline (R5, off by
    /// default — the host turns it on per session with
    /// `relay start --record <name>`). `None` means no recording.
    pub record: Option<String>,
}

impl Default for RelayOptions {
    fn default() -> Self {
        Self {
            port: 0,
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
            window_id: None,
            slow: false,
            public: false,
            record: None,
        }
    }
}

/// Serve a relay session in the foreground. Returns only on error
/// (or when the host stops it from the indicator window, which
/// exits the process with code 0 after removing the indicator).
///
/// Platform (R4): the capture route is selected by host — Linux
/// x11grab, Windows GraphicsCapture / DXGI / GDI — through
/// `capture_ready` + the stream's platform capture, so this
/// function is the same on both. On a platform with no capture
/// route (macOS) `capture_ready` fails closed before the server
/// binds, with a plain reason. The WSS host, pairing, links,
/// policy choke point and audit log are identical on every
/// platform that can capture.
pub fn serve_relay(
    root: &std::path::Path,
    opts: RelayOptions,
    handler: Arc<Handler>,
) -> Result<(), LunaError> {
    // R4: one platform check, before anything binds — encoder
    // present, display reachable (Linux), route exists at all.
    capture_ready(&CaptureConfig {
        display: opts.display.clone(),
        width: opts.width,
        height: opts.height,
        fps: opts.fps,
        window_id: opts.window_id,
        crf: 23,
    })?;
    // R4: LAN reach is real now — `--public` binds 0.0.0.0 (in
    // `serve_with_relay`) and the URLs below carry the LAN IPv4,
    // so a watcher on the same network can actually connect.
    // It stays host-approved per session (the flag), audited
    // (the session-start line below), and visible on the
    // indicator — and it is LAN only: no public tunnel is ever
    // created, and the default is still loopback-only.
    let lan_ip = if opts.public {
        luna_desktop_remote::lan_ipv4().map(|ip| ip.to_string())
    } else {
        None
    };
    if opts.public {
        match &lan_ip {
            Some(ip) => eprintln!(
                "relay: LAN-visible this session only at {ip} (host-approved --public). Watching still needs pairing and a live watch token. No public tunnel is created."
            ),
            None => eprintln!(
                "relay: --public was given but no LAN IPv4 could be found; the relay binds 0.0.0.0 but may not be reachable from another machine."
            ),
        }
    }
    let mut session = RelaySession::new();
    session.transition(RelayState::Starting)?;
    // R2 pairing: the host's code is generated before the server
    // binds, printed to the host (stderr — the stdout envelope is
    // machine-readable), and stored 0600. No watcher can watch
    // without pairing with this code first.
    let pairing = ensure_pairing(root)?;
    eprintln!(
        "relay pairing code: {} (give this to the watcher once; they pair, then get a watch link that expires after {} s)",
        pairing.code,
        link_expiry_secs(root)
    );
    audit_relay(
        root,
        "session-start",
        &format!(
            "display={} public={} lan_ip={}",
            opts.display,
            opts.public,
            lan_ip.clone().unwrap_or_default()
        ),
    );
    // Window/root size from xwininfo on Linux; on Windows there
    // is no xwininfo, so both return None and the configured
    // size is used — the GraphicsCapture item reports its real
    // size when the first watcher connects.
    let (width, height) = match opts.window_id {
        Some(id) => window_size(&opts.display, id).unwrap_or((opts.width, opts.height)),
        None => root_size(&opts.display).unwrap_or((opts.width, opts.height)),
    };
    let config = CaptureConfig {
        display: opts.display.clone(),
        width,
        height,
        fps: opts.fps,
        window_id: opts.window_id,
        crf: 23,
    };
    let root_buf = root.to_path_buf();
    let display = opts.display.clone();
    let factory_root = root.to_path_buf();
    let factory_config = config.clone();
    let factory_slow = opts.slow;
    // R5: recording is host-enabled per session and off by
    // default. The recorder is created here (before the server
    // binds, so a bad name fails fast) and shared with the
    // watcher streams; the first stream to start claims it.
    let shared_recorder: std::sync::Arc<std::sync::Mutex<Option<crate::record::RelayRecorder>>> =
        match &opts.record {
            Some(name) => {
                let meta = crate::record::RecordingMeta {
                    display: opts.display.clone(),
                    width,
                    height,
                    fps: opts.fps,
                };
                let recorder = crate::record::RelayRecorder::start(root, name, &meta)?;
                eprintln!(
                    "relay: recording this session to relay/recordings/{name}/ (host-enabled for this session only; recordings are off by default)"
                );
                audit_relay(root, "recording-start", &format!("name={name}"));
                std::sync::Arc::new(std::sync::Mutex::new(Some(recorder)))
            }
            None => std::sync::Arc::new(std::sync::Mutex::new(None)),
        };
    let factory_recorder = std::sync::Arc::clone(&shared_recorder);
    let factory = Arc::new(move || -> Box<dyn luna_desktop_remote::RelaySource> {
        match RelayStream::start_with_recorder(
            factory_config.clone(),
            &factory_root,
            factory_slow,
            std::sync::Arc::clone(&factory_recorder),
        ) {
            Ok(stream) => {
                // Record the ffmpeg pid so `relay stop` can kill it
                // explicitly (the server's own death would also end
                // it via SIGPIPE, but explicit is better).
                let _ = record_ffmpeg_pid(&factory_root, stream.capture_pid());
                Box::new(stream)
            }
            Err(err) => {
                log_line(
                    &factory_root,
                    &format!("relay capture failed to start for a watcher: {err}"),
                );
                Box::new(RelayStream::empty())
            }
        }
    });
    let ready_root = root.to_path_buf();
    let ready_display = display.clone();
    let ready_public = opts.public;
    let ready_lan_ip = lan_ip.clone();
    let ready_fps = opts.fps;
    let ready_recording = opts.record.clone();
    let on_ready = Box::new(move |port: u16| {
        // R4: when the session is LAN-visible the URLs carry the
        // LAN IPv4, so a watcher on the same network can actually
        // use them; loopback sessions keep 127.0.0.1.
        let host = ready_lan_ip
            .clone()
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let info = ActiveInfo {
            active: true,
            mode: "watch-only".to_string(),
            url: format!("wss://{host}:{port}"),
            viewer_url: format!("https://{host}:{port}/"),
            port,
            pid: std::process::id(),
            ffmpeg_pid: 0,
            indicator_pid: 0,
            display: ready_display.clone(),
            width,
            height,
            fps: ready_fps,
            codec: "h264".to_string(),
            framing: "fmp4".to_string(),
            started_at: epoch_secs(),
            note: "Luna Relay is LIVE (watch-only). Anyone who can reach this port and holds the host certificate can watch this desktop. Stop it with `luna-desktop relay stop`, or click \"Stop relay\" in the indicator window on the desktop.".to_string(),
            public: ready_public,
            lan_ip: ready_lan_ip.clone(),
            recording: ready_recording.clone(),
        };
        if write_active(&ready_root, &info).is_err() {
            return;
        }
        log_line(
            &ready_root,
            &format!(
                "relay started on wss://{host}:{port} ({width}x{height} @ {}fps, watch-only{})",
                ready_fps,
                if ready_public {
                    " LAN-visible this session"
                } else {
                    ""
                }
            ),
        );
        spawn_indicator(&ready_root, &ready_display, ready_public);
    });
    let result = luna_desktop_remote::serve_with_relay(
        &root_buf,
        opts.port,
        handler,
        factory,
        VIEWER_HTML,
        Some(on_ready),
        Some(HostControl::new(&root_buf)),
        opts.public,
    );
    // The server only returns on error; clean up the indicator
    // file either way (a kill leaves a stale file, which `relay
    // status` reports as stale).
    remove_active(&root_buf);
    audit_relay(&root_buf, "session-end", "relay server returned");
    let _ = session.transition(RelayState::Stopped);
    result
}

/// Best-effort update of the ffmpeg pid in the active indicator.
fn record_ffmpeg_pid(root: &std::path::Path, pid: u32) -> Result<(), LunaError> {
    let mut info = match read_active(root) {
        Some(info) => info,
        None => return Ok(()),
    };
    if pid != 0 {
        info.ffmpeg_pid = pid;
        write_active(root, &info)?;
    }
    Ok(())
}

/// Spawn the on-screen host indicator and watch it (Linux):
/// an `xmessage` window on the real desktop. If the host clicks
/// "Stop relay" (exit code 101) the relay stops — indicator
/// removed, process exits 0. Any other exit (window closed
/// another way) is logged and the relay keeps running; the
/// active indicator file remains the source of truth.
///
/// Platform (R4): on Windows the indicator is a Win32 message
/// box (no Stop button in R4 — the host stops with `relay
/// stop`); on any other platform there is no on-screen
/// indicator and the log + active file are the host control.
fn spawn_indicator(root: &std::path::Path, display: &str, public: bool) {
    #[cfg(target_os = "windows")]
    {
        let _ = display;
        luna_desktop_windows::capture::show_host_indicator(&indicator_text(public));
        return;
    }
    #[cfg(not(target_os = "windows"))]
    {
        spawn_indicator_xmessage(root, display, public);
    }
}

/// Linux indicator: xmessage with a Stop button.
#[cfg(not(target_os = "windows"))]
fn spawn_indicator_xmessage(root: &std::path::Path, display: &str, public: bool) {
    let text = indicator_text(public);
    let child = Command::new("xmessage")
        .env("DISPLAY", display)
        .args([
            "-buttons",
            "Stop relay:101",
            "-center",
            "-bg",
            "#7f1d1d",
            "-fg",
            "white",
            "-timeout",
            "0",
            text.as_str(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => {
            log_line(
                root,
                &format!(
                    "could not open the on-screen relay indicator (xmessage): {err}; the active indicator file is still the host control"
                ),
            );
            return;
        }
    };
    let pid = child.id();
    if let Some(mut info) = read_active(root) {
        info.indicator_pid = pid;
        let _ = write_active(root, &info);
    }
    let watch_root = root.to_path_buf();
    std::thread::spawn(move || {
        let status = child.wait();
        match status {
            Ok(status) if status.code() == Some(101) => {
                log_line(
                    &watch_root,
                    "host stopped the relay from the on-screen indicator",
                );
                remove_active(&watch_root);
                std::process::exit(0);
            }
            Ok(status) => {
                log_line(
                    &watch_root,
                    &format!(
                        "on-screen relay indicator closed (status {status}); relay still live — stop with `luna-desktop relay stop`"
                    ),
                );
            }
            Err(err) => {
                log_line(
                    &watch_root,
                    &format!("on-screen relay indicator wait failed: {err}"),
                );
            }
        }
    });
}

/// Stop a running relay from the host: kill the server pid (and
/// the recorded ffmpeg / indicator pids), remove the indicator.
/// Returns the envelope data for the CLI to print.
pub fn stop_relay(root: &std::path::Path) -> (Value, i32) {
    let info = match read_active(root) {
        Some(info) => info,
        None => {
            return (
                json!({"active": false, "stopped": false, "note": "no relay session is running for this state root"}),
                0,
            );
        }
    };
    let mut killed: Vec<u32> = Vec::new();
    for pid in [info.pid, info.ffmpeg_pid, info.indicator_pid] {
        if pid > 0 && pid != std::process::id() {
            // `kill` is Unix; Windows uses taskkill.
            #[cfg(target_os = "windows")]
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .output();
            #[cfg(not(target_os = "windows"))]
            let _ = Command::new("kill").arg(pid.to_string()).output();
            killed.push(pid);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    remove_active(root);
    log_line(root, "relay stopped from the host");
    audit_relay(root, "session-end", "stopped from the host (`relay stop`)");
    (
        json!({
            "active": false,
            "stopped": true,
            "pid": info.pid,
            "killed": killed,
            "url": info.url,
            "viewer_url": info.viewer_url,
        }),
        0,
    )
}

/// Report relay status: active (live pid), stale (indicator but
/// dead pid), or absent. Includes the pause state, the live
/// control session (R3: who holds control and until when), and
/// the last adaptive-quality stats when a session is live.
/// R4 also reports the per-platform capability table (so the
/// host can see, on any platform, what captures and what does
/// not) and, for a live session, whether it is LAN-visible.
pub fn status_relay(root: &std::path::Path) -> Value {
    let capabilities = serde_json::to_value(relay_capabilities()).unwrap_or(Value::Null);
    let platform = luna_desktop_core::relay_caps::current_platform_capability();
    match read_active(root) {
        None => {
            json!({ "active": false, "note": "no relay session is running for this state root", "control": control_status(root), "platform": platform.platform, "capabilities": capabilities })
        }
        Some(info) => {
            if crate::session::session_alive(&info) {
                let mut data = json!({
                    "active": true,
                    "mode": info.mode,
                    "url": info.url,
                    "viewer_url": info.viewer_url,
                    "port": info.port,
                    "pid": info.pid,
                    "display": info.display,
                    "size": format!("{}x{}", info.width, info.height),
                    "fps": info.fps,
                    "codec": info.codec,
                    "framing": info.framing,
                    "started_at": info.started_at,
                    "paused": luna_desktop_core::pause::is_paused(root),
                    "link_expiry_secs": link_expiry_secs(root),
                    "control": control_status(root),
                    "public": info.public,
                    "lan_ip": info.lan_ip,
                    "platform": platform.platform,
                    "capabilities": capabilities,
                });
                if let Some(stats) = read_stats(root) {
                    data["quality"] = serde_json::to_value(stats).unwrap_or(Value::Null);
                }
                data["recording"] = match &info.recording {
                    Some(name) => Value::String(name.clone()),
                    None => Value::Null,
                };
                if let Some(sync) = crate::sync::read_sync(root) {
                    data["snapshot_id"] =
                        sync.snapshot_id.map(Value::String).unwrap_or(Value::Null);
                    data["sync_stale"] = Value::Bool(sync.stale);
                }
                data
            } else {
                json!({
                    "active": false,
                    "stale": true,
                    "pid": info.pid,
                    "note": "a relay active indicator exists but its process is not running (stale — the server was killed without stopping cleanly)",
                })
            }
        }
    }
}

/// Host pause (`relay pause`): freeze Luna mid-task. Returns the
/// envelope data for the CLI to print.
pub fn pause_relay(root: &std::path::Path) -> Value {
    match read_active(root) {
        Some(info) if crate::session::session_alive(&info) => {
            luna_desktop_core::pause::set_paused(root, true, "host");
            audit_relay(root, "pause", "by=host");
            json!({"active": true, "paused": true, "note": "Luna is paused; resume with `luna-desktop relay resume`"})
        }
        _ => json!({"active": false, "paused": false, "note": "no relay session is live to pause"}),
    }
}

/// Host resume (`relay resume`).
pub fn resume_relay(root: &std::path::Path) -> Value {
    match read_active(root) {
        Some(info) if crate::session::session_alive(&info) => {
            luna_desktop_core::pause::set_paused(root, false, "");
            audit_relay(root, "resume", "by=host");
            json!({"active": true, "paused": false, "note": "Luna resumed"})
        }
        _ => {
            json!({"active": false, "paused": false, "note": "no relay session is live to resume"})
        }
    }
}

/// Host watch link (`relay link`): issue a token and return the
/// viewer URL carrying it. Refuses when no session is live.
pub fn link_relay(root: &std::path::Path) -> Result<Value, LunaError> {
    let info = match read_active(root) {
        Some(info) if crate::session::session_alive(&info) => info,
        _ => {
            return Err(LunaError::invalid_args(
                "no relay session is live — start one with `luna-desktop relay start` first",
            ));
        }
    };
    let (token, expires_at) = issue_host_link(root)?;
    // R4: the plain-HTTP viewer URL must use the same host as
    // the session URL — the LAN IPv4 for a --public session, not
    // a hard-coded 127.0.0.1 the watcher cannot reach.
    let viewer_url_plain = info.viewer_url.replacen("https://", "http://", 1);
    Ok(json!({
        "active": true,
        "viewer_url": format!("{}?token={token}", info.viewer_url),
        "viewer_url_plain": format!("{viewer_url_plain}?token={token}"),
        "expires_at": expires_at,
        "link_expiry_secs": link_expiry_secs(root),
        "note": "Watch-only link: the holder can look, pause, and stop — never click or type. It dies at expires_at; renew it while the session is live with `relay link --renew <token>`.",
    }))
}

/// Host link renewal (`relay link --renew <token>`).
pub fn renew_link_relay(root: &std::path::Path, token: &str) -> Result<Value, LunaError> {
    match renew_host_link(root, token) {
        Ok(expires_at) => Ok(json!({
            "renewed": true,
            "expires_at": expires_at,
            "link_expiry_secs": link_expiry_secs(root),
        })),
        Err(reason) => Err(LunaError::invalid_args(reason)),
    }
}

/// Current viewer-control state for `relay status` (R3): who
/// holds control and until when, or that nobody does. An expired
/// session is released by the read itself (see
/// `handover::current_control`), so status never reports a dead
/// holder as live.
pub fn control_status(root: &std::path::Path) -> Value {
    match crate::handover::current_control(root) {
        Some(session) => json!({
            "held": true,
            "holder_device": session.holder_device,
            "agent_id": session.agent_id,
            "window": session.window,
            "taken_at": session.taken_at,
            "expires_at": session.expires_at,
        }),
        None => json!({ "held": false }),
    }
}

/// Host control grant (`relay grant --device <id> [--secs N]
/// [--window <title>]`, R3). The grant is separate from the watch
/// link: watching never carries control.
pub fn grant_relay(
    root: &std::path::Path,
    device: &str,
    secs: u64,
    window: Option<&str>,
) -> Result<Value, LunaError> {
    match crate::control::grant_host_control(root, device, secs, window) {
        Ok(grant) => Ok(json!({
            "granted": true,
            "grant_id": grant.id,
            "device_id": grant.device_id,
            "window": grant.window,
            "granted_at": grant.granted_at,
            "expires_at": grant.expires_at,
            "note": "Control is timed and revocable: the viewer takes it with relay.control-take, and it ends on hand-back, host take-over, revocation, or expiry.",
        })),
        Err(reason) => Err(LunaError::invalid_args(reason)),
    }
}

/// Host control revocation (`relay revoke --device <id>`, R3):
/// revokes the grant and ends a live session for that device.
pub fn revoke_relay(root: &std::path::Path, device: &str) -> Value {
    let revoked = crate::control::revoke_host_control(root, device);
    json!({
        "revoked": !revoked.is_empty(),
        "device_id": device,
        "grants_revoked": revoked.len(),
    })
}

/// List control grants (`relay grants`, R3), with live/expired/
/// revoked state per grant.
pub fn grants_relay(root: &std::path::Path) -> Value {
    let now = crate::session::epoch_secs();
    let grants: Vec<Value> = crate::grants::list_grants(root)
        .into_iter()
        .map(|grant| {
            let live = grant.live(now);
            json!({
                "grant_id": grant.id,
                "device_id": grant.device_id,
                "window": grant.window,
                "granted_at": grant.granted_at,
                "expires_at": grant.expires_at,
                "revoked": grant.revoked,
                "live": live,
            })
        })
        .collect();
    json!({ "grants": grants, "count": grants.len(), "control": control_status(root) })
}

/// Host take-over (`relay takeover`, R3): take control back
/// instantly, whoever holds it.
pub fn takeover_relay(root: &std::path::Path) -> Value {
    match crate::control::takeover_host_control(root) {
        Some(session) => json!({
            "taken_over": true,
            "previous_holder_device": session.holder_device,
            "held_from": session.taken_at,
            "window": session.window,
            "note": "Control is back with the host; Luna resumes from where it stopped.",
        }),
        None => json!({ "taken_over": false, "note": "no viewer holds control to take over" }),
    }
}

/// Build a `relay` envelope for the CLI (shared with `relay_cli`).
pub fn ok_envelope(data: Value) -> Envelope {
    Envelope::ok("relay", data)
}

/// The relay log path (for the CLI to point at).
pub fn log_path(root: &std::path::Path) -> std::path::PathBuf {
    relay_dir(root).join("relay.log")
}
