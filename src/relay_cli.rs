//! `luna-desktop relay ...` — Luna Relay, R3 viewer control, R4 Windows + LAN.
//!
//! - `relay start [--port N] [--display :0] [--size WxH] [--fps N]
//!   [--window <id>] [--slow] [--public] [--record <name>]`: foreground WSS host on
//!   127.0.0.1 (loopback by default; `--public` binds the LAN for
//!   this session only — the viewer URL then carries the LAN IPv4,
//!   the bind is audited and shown on the host indicator, and
//!   there is still never a public tunnel) that streams the
//!   live desktop as H.264 fragmented MP4 over the same encrypted
//!   WebSocket Luna remote already uses, and serves the viewer page
//!   on the same port. Prints a one-time pairing code for the host.
//!   Writes `<root>/relay/active.json` and opens an on-screen
//!   indicator window on the real desktop (xmessage on Linux, a
//!   message box on Windows). Watch-only by default:
//!   clicking/typing needs a separate timed host grant (R3).
//!   Capture is platform-selected (R4): Linux x11grab, Windows
//!   GraphicsCapture / DXGI / GDI; macOS fails closed.
//!   `--record <name>` (R5) records the session's video + event
//!   timeline under `<root>/relay/recordings/<name>/`; off by
//!   default, host-enabled per session only.
//! - `relay link [--renew <token>]`: issue a watch link (default
//!   1 h expiry from policy.toml) or renew a live one.
//! - `relay grant --device <id> [--secs N] [--window <title>]`:
//!   host grant of viewer control (default 300 s from policy.toml).
//! - `relay revoke --device <id>`: revoke the grant (ends a live
//!   control session for that device at once).
//! - `relay grants`: list control grants + who holds control.
//! - `relay takeover`: host takes control back instantly.
//! - `relay pause` / `relay resume`: host-side freeze / resume.
//! - `relay stop`: host-side stop (kills the server, ffmpeg, and
//!   indicator pids; removes the active indicator).
//! - `relay status`: active / stale / absent indicator, plus pause
//!   state, control state, and adaptive-quality stats.
//! - `relay recordings [show <name>]`: list recorded sessions,
//!   or show one recording's manifest + per-segment ffprobe
//!   verification + event timeline.
//! - `relay replay <name> [--dry-run]`: replay a recording —
//!   verify its video decodes, then replay its linked action
//!   script through the same policy choke point as a live run,
//!   with each step lined up against the video timeline
//!   (picture + actions in sync).
//!
//! One capture runs per watching client; the viewer page is served
//! by Luna itself (loopback HTTP, or HTTPS with the same
//! self-signed cert as remote).

use std::sync::Arc;

use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_core::policy::InteractionPolicy;
use serde_json::Value;

use crate::phase6_cli;
use crate::remote_cli;

/// Run a `relay` subcommand. Returns the process exit code.
#[allow(clippy::too_many_arguments)]
pub fn command(
    root: &std::path::Path,
    raw: &[String],
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> i32 {
    let sub = raw.first().map(String::as_str).unwrap_or("status");
    match sub {
        "start" => start(root, &raw[1..]),
        "stop" => stop(root),
        "status" => status(root),
        "link" => link(root, &raw[1..]),
        "grant" => grant(root, &raw[1..]),
        "revoke" => revoke(root, &raw[1..]),
        "grants" => grants(root),
        "takeover" => takeover(root),
        "pause" => pause(root),
        "resume" => resume(root),
        "recordings" => recordings(root, &raw[1..]),
        "replay" => replay(root, &raw[1..], policy, session_id, mock, dry_run),
        other => {
            let err = LunaError::invalid_args(format!(
                "unknown relay subcommand '{other}' (start, stop, status, link, grant, revoke, grants, takeover, pause, resume, recordings, replay)"
            ));
            println!("{}", Envelope::err("relay", &err).to_json());
            2
        }
    }
}

/// `relay start [--port N] [--display :0] [--size WxH] [--fps N]
/// [--window <id>]`: foreground relay host.
fn start(root: &std::path::Path, raw: &[String]) -> i32 {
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
    let mut opts = luna_desktop_relay::RelayOptions::default();
    if let Some(port) = flag("port") {
        match port.parse::<u16>() {
            Ok(value) => opts.port = value,
            Err(_) => {
                println!(
                    "{}",
                    Envelope::err("relay", &LunaError::invalid_args("--port needs a number"))
                        .to_json()
                );
                return 2;
            }
        }
    }
    if let Some(display) = flag("display") {
        opts.display = display;
    } else if let Ok(display) = std::env::var("DISPLAY")
        && !display.trim().is_empty()
    {
        opts.display = display;
    }
    if let Some(size) = flag("size") {
        let mut parts = size.split('x');
        match (parts.next(), parts.next()) {
            (Some(w), Some(h)) => match (w.parse::<u32>(), h.parse::<u32>()) {
                (Ok(w), Ok(h)) if w > 0 && h > 0 => {
                    opts.width = w;
                    opts.height = h;
                }
                _ => {
                    println!(
                        "{}",
                        Envelope::err(
                            "relay",
                            &LunaError::invalid_args("--size needs WxH, e.g. --size 1280x720")
                        )
                        .to_json()
                    );
                    return 2;
                }
            },
            _ => {
                println!(
                    "{}",
                    Envelope::err(
                        "relay",
                        &LunaError::invalid_args("--size needs WxH, e.g. --size 1280x720")
                    )
                    .to_json()
                );
                return 2;
            }
        }
    }
    if let Some(fps) = flag("fps") {
        match fps.parse::<u32>() {
            Ok(value) if (1..=60).contains(&value) => opts.fps = value,
            _ => {
                println!(
                    "{}",
                    Envelope::err("relay", &LunaError::invalid_args("--fps needs 1..60")).to_json()
                );
                return 2;
            }
        }
    }
    if let Some(window) = flag("window") {
        let cleaned = window.trim_start_matches("0x");
        match u64::from_str_radix(cleaned, 16).or_else(|_| window.parse::<u64>()) {
            Ok(id) => opts.window_id = Some(id),
            Err(_) => {
                println!(
                    "{}",
                    Envelope::err(
                        "relay",
                        &LunaError::invalid_args(
                            "--window needs an X window id (decimal or 0x hex)"
                        )
                    )
                    .to_json()
                );
                return 2;
            }
        }
    }
    if raw.iter().any(|a| a == "--slow")
        || std::env::var("LUNA_RELAY_FORCE_SLOW").is_ok_and(|v| v == "1")
    {
        opts.slow = true;
    }
    if raw.iter().any(|a| a == "--public") {
        opts.public = true;
    }
    if let Some(name) = flag("record") {
        if !luna_desktop_relay::record::valid_name(&name) {
            println!(
                "{}",
                Envelope::err(
                    "relay",
                    &LunaError::invalid_args(
                        "relay --record needs a name of 1-64 letters, digits, '-' or '_'"
                    )
                )
                .to_json()
            );
            return 2;
        }
        opts.record = Some(name);
    }
    let root = root.to_path_buf();
    let handler_root = root.clone();
    let handler = Arc::new(move |request: &Value| -> Envelope {
        remote_cli::remote_dispatch(&handler_root, request)
    });
    match luna_desktop_relay::serve_relay(&root, opts, handler) {
        Ok(()) => 0,
        Err(err) => {
            println!("{}", Envelope::err("relay", &err).to_json());
            1
        }
    }
}

/// `relay stop`: host-side stop.
fn stop(root: &std::path::Path) -> i32 {
    let (data, code) = luna_desktop_relay::serve::stop_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    code
}

/// `relay link [--renew <token>]`: issue a watch link, or renew a
/// live one. The issued URL carries the token; the token itself is
/// printed once, by the host, for the host to hand on.
fn link(root: &std::path::Path, raw: &[String]) -> i32 {
    let mut renew: Option<String> = None;
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == "--renew" && i + 1 < raw.len() {
            renew = Some(raw[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    match renew {
        Some(token) => match luna_desktop_relay::serve::renew_link_relay(root, &token) {
            Ok(data) => {
                println!("{}", Envelope::ok("relay", data).to_json());
                0
            }
            Err(err) => {
                println!("{}", Envelope::err("relay", &err).to_json());
                1
            }
        },
        None => match luna_desktop_relay::serve::link_relay(root) {
            Ok(data) => {
                println!("{}", Envelope::ok("relay", data).to_json());
                0
            }
            Err(err) => {
                println!("{}", Envelope::err("relay", &err).to_json());
                1
            }
        },
    }
}

/// `relay pause`: host-side freeze.
fn pause(root: &std::path::Path) -> i32 {
    let data = luna_desktop_relay::serve::pause_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay grant --device <id> [--secs N] [--window <title>]`:
/// host grant of timed viewer control, separate from the watch link.
fn grant(root: &std::path::Path, raw: &[String]) -> i32 {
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
    let Some(device) = flag("device") else {
        let err = LunaError::invalid_args("relay grant needs --device <id> (the paired device id)");
        println!("{}", Envelope::err("relay", &err).to_json());
        return 2;
    };
    let secs = flag("secs")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let window = flag("window");
    match luna_desktop_relay::serve::grant_relay(root, &device, secs, window.as_deref()) {
        Ok(data) => {
            println!("{}", Envelope::ok("relay", data).to_json());
            0
        }
        Err(err) => {
            println!("{}", Envelope::err("relay", &err).to_json());
            1
        }
    }
}

/// `relay revoke --device <id>`: revoke the grant (ends a live
/// control session for that device at once).
fn revoke(root: &std::path::Path, raw: &[String]) -> i32 {
    let device = raw
        .iter()
        .skip_while(|a| *a != "--device")
        .nth(1)
        .cloned()
        .or_else(|| raw.iter().find(|a| !a.starts_with("--")).cloned());
    let Some(device) = device else {
        let err = LunaError::invalid_args("relay revoke needs --device <id>");
        println!("{}", Envelope::err("relay", &err).to_json());
        return 2;
    };
    let data = luna_desktop_relay::serve::revoke_relay(root, &device);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay grants`: list control grants + who holds control.
fn grants(root: &std::path::Path) -> i32 {
    let data = luna_desktop_relay::serve::grants_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay takeover`: host takes control back instantly.
fn takeover(root: &std::path::Path) -> i32 {
    let data = luna_desktop_relay::serve::takeover_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay resume`: host-side resume.
fn resume(root: &std::path::Path) -> i32 {
    let data = luna_desktop_relay::serve::resume_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay status`: active / stale / absent.
fn status(root: &std::path::Path) -> i32 {
    let data = luna_desktop_relay::serve::status_relay(root);
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay recordings` / `relay recordings show <name>` (R5):
/// list recorded sessions, or show one recording's manifest +
/// per-segment ffprobe verification + event timeline summary.
fn recordings(root: &std::path::Path, raw: &[String]) -> i32 {
    let mut args = raw.iter().filter(|a| !a.starts_with('-'));
    match args.next().map(String::as_str) {
        Some("show") => {
            let Some(name) = args.next() else {
                let err = LunaError::invalid_args("relay recordings show needs a recording name");
                println!("{}", Envelope::err("relay", &err).to_json());
                return 2;
            };
            show_recording(root, name)
        }
        Some(other) => {
            let err = LunaError::invalid_args(format!(
                "unknown relay recordings subcommand '{other}' (show)"
            ));
            println!("{}", Envelope::err("relay", &err).to_json());
            2
        }
        None => {
            let data = serde_json::json!({
                "recordings": luna_desktop_relay::record::list_recordings(root),
            });
            println!("{}", Envelope::ok("relay", data).to_json());
            0
        }
    }
}

/// Show one recording: manifest, per-segment ffprobe probes,
/// and the event timeline (counts + span).
fn show_recording(root: &std::path::Path, name: &str) -> i32 {
    let Some(manifest) = luna_desktop_relay::record::read_manifest(root, name) else {
        let err = LunaError::invalid_args(format!(
            "no relay recording named '{name}' (see `relay recordings`)"
        ));
        println!("{}", Envelope::err("relay", &err).to_json());
        return 1;
    };
    let probes: Vec<Value> = manifest
        .segments
        .iter()
        .map(|segment| {
            let probe = luna_desktop_relay::record::probe_video(
                &luna_desktop_relay::record::recording_dir(root, name).join(&segment.file),
            );
            serde_json::to_value(probe).unwrap_or(Value::Null)
        })
        .collect();
    let events = luna_desktop_relay::record::read_events(root, name);
    let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for event in &events {
        if let Some(kind) = event.get("kind").and_then(|k| k.as_str()) {
            *kinds.entry(kind.to_string()).or_insert(0) += 1;
        }
    }
    let data = serde_json::json!({
        "recording": name,
        "manifest": serde_json::to_value(&manifest).unwrap_or(Value::Null),
        "video": probes,
        "video_verified": !probes.is_empty() && probes.iter().all(|p| p.get("verified").and_then(|v| v.as_bool()).unwrap_or(false)),
        "events": {
            "count": events.len(),
            "kinds": kinds,
            "first_t_ms": events.first().and_then(|e| e.get("t_ms")).cloned().unwrap_or(Value::Null),
            "last_t_ms": events.last().and_then(|e| e.get("t_ms")).cloned().unwrap_or(Value::Null),
        },
    });
    println!("{}", Envelope::ok("relay", data).to_json());
    0
}

/// `relay replay <name> [--dry-run]` (R5): replay a recording.
///
/// The video is verified first (every segment must decode as
/// h264 via ffprobe). Then the linked action script — the Phase 6
/// recording that was active while the session ran — is replayed
/// through the same task loop and the same policy choke point as
/// a live run (see `phase6_cli::replay_script_report`), so a
/// denied app or a missing approval stops the replay exactly as
/// it would stop a live run. Each script step is lined up against
/// the video timeline from its `recorded_at_ms`: the sync table
/// shows, per step, the video offset and the snapshot/ref Luna
/// was working from at that moment — picture + actions in sync.
/// A recording with no linked action script replays video-only
/// (verification + timeline, no actions to run).
#[allow(clippy::too_many_arguments)]
fn replay(
    root: &std::path::Path,
    raw: &[String],
    policy: InteractionPolicy,
    session_id: Option<String>,
    mock: bool,
    dry_run: bool,
) -> i32 {
    let dry_run = dry_run || raw.iter().any(|a| a == "--dry-run");
    let Some(name) = raw.iter().find(|a| !a.starts_with('-')).cloned() else {
        let err = LunaError::invalid_args("relay replay needs a recording name");
        println!("{}", Envelope::err("relay", &err).to_json());
        return 2;
    };
    let Some(manifest) = luna_desktop_relay::record::read_manifest(root, &name) else {
        let err = LunaError::invalid_args(format!(
            "no relay recording named '{name}' (see `relay recordings`)"
        ));
        println!("{}", Envelope::err("relay", &err).to_json());
        return 1;
    };
    let probes: Vec<Value> = manifest
        .segments
        .iter()
        .map(|segment| {
            let probe = luna_desktop_relay::record::probe_video(
                &luna_desktop_relay::record::recording_dir(root, &name).join(&segment.file),
            );
            serde_json::to_value(probe).unwrap_or(Value::Null)
        })
        .collect();
    let video_verified = !probes.is_empty()
        && probes
            .iter()
            .all(|p| p.get("verified").and_then(|v| v.as_bool()).unwrap_or(false));
    let total_duration_secs: f64 = probes
        .iter()
        .filter_map(|p| p.get("duration_secs").and_then(|v| v.as_f64()))
        .sum();
    // The sync table: for each recorded action step, the video
    // offset (from `recorded_at_ms`, the same epoch-ms clock as
    // the recording timeline) and the sync event for the picture
    // Luna was seeing around when the action ran. The sync thread
    // samples once a second, so a snapshot written at step time
    // is picked up at the next tick, up to a second later: the
    // sync used is the latest sample at most 1.5 s after the
    // step (one tick + scheduling margin). A sample from before
    // any snapshot honestly reports snapshot_id null. Steps from
    // scripts recorded before R5 carry no timestamp and get a
    // null offset.
    let events = luna_desktop_relay::record::read_events(root, &name);
    let syncs: Vec<&Value> = events
        .iter()
        .filter(|e| e.get("kind").and_then(|k| k.as_str()) == Some("sync"))
        .collect();
    let mut sync_table: Vec<Value> = Vec::new();
    let mut report: Option<Value> = None;
    let mut replay_ok = true;
    if let Some(script_name) = manifest.action_script.clone() {
        match luna_desktop_core::record::script_path(root, &script_name) {
            Ok(path) if path.exists() => {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let doc: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if let Some(steps) = doc.get("steps").and_then(|s| s.as_array()) {
                    for step in steps {
                        let at_ms = step.get("recorded_at_ms").and_then(|v| v.as_u64());
                        let offset_ms = at_ms.map(|t| t.saturating_sub(manifest.started_at_ms));
                        let nearest = at_ms.and_then(|at| {
                            syncs
                                .iter()
                                .filter(|e| {
                                    e.get("t_ms").and_then(|v| v.as_u64()).unwrap_or(0)
                                        <= at.saturating_add(1500)
                                })
                                .max_by_key(|e| e.get("t_ms").and_then(|v| v.as_u64()).unwrap_or(0))
                        });
                        sync_table.push(serde_json::json!({
                            "kind": step.get("kind").cloned().unwrap_or(Value::Null),
                            "command": step.get("command").cloned().unwrap_or(Value::Null),
                            "video_offset_ms": offset_ms.map(Value::from).unwrap_or(Value::Null),
                            "snapshot_id": nearest.and_then(|e| e.get("event").and_then(|v| v.get("snapshot_id")).cloned()).unwrap_or(Value::Null),
                            "ref": nearest.and_then(|e| e.get("event").and_then(|v| v.get("ref")).cloned()).unwrap_or(Value::Null),
                            "name": nearest.and_then(|e| e.get("event").and_then(|v| v.get("name")).cloned()).unwrap_or(Value::Null),
                        }));
                    }
                }
                match phase6_cli::replay_script_report(
                    root, &path, policy, session_id, mock, dry_run,
                ) {
                    Ok((value, ok)) => {
                        report = Some(value);
                        replay_ok = ok;
                    }
                    Err(err) => {
                        println!("{}", Envelope::err("relay", &err).to_json());
                        return 1;
                    }
                }
            }
            _ => {
                sync_table.push(serde_json::json!({
                    "note": format!("linked action script '{script_name}' is missing; video-only replay"),
                }));
            }
        }
    }
    let data = serde_json::json!({
        "recording": name,
        "video_verified": video_verified,
        "video": probes,
        "video_duration_secs": total_duration_secs,
        "action_script": manifest.action_script,
        "sync_table": sync_table,
        "report": report,
        "dry_run": dry_run,
        "note": "Video + actions share one wall-clock timeline: each step's video_offset_ms is when that action happened in the recording. Masks are viewer overlays, not burned into the video.",
    });
    if video_verified && replay_ok {
        println!("{}", Envelope::ok("relay", data).to_json());
        0
    } else {
        let err = LunaError::closed(
            luna_desktop_core::error::ErrorCode::ActionFailed,
            if !video_verified {
                "relay replay: the recorded video did not verify"
            } else {
                "relay replay stopped on a failing step"
            },
        )
        .with_details(data);
        println!("{}", Envelope::err("relay", &err).to_json());
        1
    }
}
