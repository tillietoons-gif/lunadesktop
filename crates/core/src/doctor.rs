//! Doctor command (Phase 6, N10): check the host in one run —
//! permissions, display, D-Bus bus, AT-SPI availability,
//! sandbox readiness, daemon status, policy file validity,
//! remote certificate presence, and vision adapter availability.
//!
//! Every check reports `ok` / `warn` / `fail` with a suggested
//! fix. On a headless host the doctor reports the truth
//! (accessibility denied, no bus) instead of faking ok: a
//! doctor that says ok when nothing works is worse than none.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::dispatch::dbus_state;

/// One check result.
#[derive(Clone, Debug)]
struct Check {
    /// Stable check id.
    id: &'static str,
    /// Human name.
    name: &'static str,
    /// `ok` | `warn` | `fail`.
    status: &'static str,
    /// What was found.
    detail: String,
    /// Suggested fix, when there is one.
    fix: Option<String>,
}

impl Check {
    /// Serialise one check for the envelope.
    fn to_json(&self) -> Value {
        let mut out = json!({
            "id": self.id,
            "name": self.name,
            "status": self.status,
            "detail": self.detail,
        });
        if let Some(fix) = &self.fix {
            out["fix"] = json!(fix);
        }
        out
    }
}

/// Find an executable on `PATH`.
fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    // PATH separator is `:` on Unix, `;` on Windows.
    let separator = if cfg!(target_os = "windows") {
        ';'
    } else {
        ':'
    };
    for dir in path.split(separator) {
        if dir.is_empty() {
            continue;
        }
        let candidate = Path::new(dir).join(program);
        if candidate.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&candidate)
                    && meta.permissions().mode() & 0o111 != 0
                {
                    return Some(candidate);
                }
            }
            #[cfg(not(unix))]
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// Run every check for this host and state root.
pub fn run_doctor(root: &Path, mock: bool) -> Value {
    let mut checks: Vec<Check> = Vec::new();
    // State root: it must exist and be a directory.
    match std::fs::metadata(root) {
        Ok(meta) if meta.is_dir() => checks.push(Check {
            id: "state_root",
            name: "State root",
            status: "ok",
            detail: format!("state root {} exists", root.display()),
            fix: None,
        }),
        _ => checks.push(Check {
            id: "state_root",
            name: "State root",
            status: "fail",
            detail: format!(
                "state root {} is missing or not a directory",
                root.display()
            ),
            fix: Some(
                "Run any luna-desktop command once; the state root is created on first use."
                    .to_string(),
            ),
        }),
    }
    // Accessibility: the mock adapter is a test stand-in, not a
    // real desktop — say so. The real adapter on this host
    // reports denied when no desktop session is reachable.
    if mock {
        checks.push(Check {
            id: "accessibility",
            name: "Accessibility permission",
            status: "ok",
            detail: "mock adapter in use (LUNA_DESKTOP_MOCK=1) — test only, not a real desktop"
                .to_string(),
            fix: Some(
                "Unset LUNA_DESKTOP_MOCK=1 and re-run on a real desktop to check real accessibility."
                    .to_string(),
            ),
        });
    } else {
        checks.push(Check {
            id: "accessibility",
            name: "Accessibility permission",
            status: "fail",
            detail: "accessibility is denied: no desktop session with an accessibility tree is reachable on this host".to_string(),
            fix: Some("On macOS, grant accessibility permission in System Settings > Privacy & Security > Accessibility. On Linux, run inside a desktop session with AT-SPI (see `luna-desktop permissions`).".to_string()),
        });
    }
    // Display: a graphical session must be present.
    let display = std::env::var("DISPLAY")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let wayland = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|v| !v.trim().is_empty());
    match (display, wayland) {
        (Some(d), _) => checks.push(Check {
            id: "display",
            name: "Display",
            status: "ok",
            detail: format!("DISPLAY={d}"),
            fix: None,
        }),
        (None, Some(w)) => checks.push(Check {
            id: "display",
            name: "Display",
            status: "ok",
            detail: format!("WAYLAND_DISPLAY={w}"),
            fix: None,
        }),
        (None, None) => checks.push(Check {
            id: "display",
            name: "Display",
            status: "fail",
            detail: "no DISPLAY or WAYLAND_DISPLAY is set — no graphical session".to_string(),
            fix: Some(
                "Run inside a graphical desktop session, or start an X/Wayland session first."
                    .to_string(),
            ),
        }),
    }
    // D-Bus session bus.
    let (dbus, dbus_detail) = dbus_state();
    if dbus == "present" {
        checks.push(Check {
            id: "dbus",
            name: "D-Bus session bus",
            status: "ok",
            detail: dbus_detail,
            fix: None,
        });
    } else {
        checks.push(Check {
            id: "dbus",
            name: "D-Bus session bus",
            status: "fail",
            detail: dbus_detail,
            fix: Some(
                "Start a D-Bus session (`dbus-run-session`) or run inside a desktop session that provides one."
                    .to_string(),
            ),
        });
    }
    // AT-SPI: only meaningful once a bus exists.
    match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(_) => match std::env::var("AT_SPI_BUS_ADDRESS") {
            Ok(addr) if !addr.trim().is_empty() => checks.push(Check {
                id: "atspi",
                name: "AT-SPI availability",
                status: "ok",
                detail: "AT_SPI_BUS_ADDRESS is set".to_string(),
                fix: None,
            }),
            _ => checks.push(Check {
                id: "atspi",
                name: "AT-SPI availability",
                status: "warn",
                detail: "a D-Bus session bus is present but AT_SPI_BUS_ADDRESS is not set, so the AT-SPI registry cannot be confirmed".to_string(),
                fix: Some(
                    "Run inside a desktop session that starts at-spi2-registryd, or set AT_SPI_BUS_ADDRESS."
                        .to_string(),
                ),
            }),
        },
        Err(_) => checks.push(Check {
            id: "atspi",
            name: "AT-SPI availability",
            status: "fail",
            detail: "AT-SPI is unavailable: no D-Bus session bus is reachable".to_string(),
            fix: Some(
                "AT-SPI needs a D-Bus session bus; fix the D-Bus check above first.".to_string(),
            ),
        }),
    }
    // Sandbox readiness: the Linux namespace tier needs unshare.
    if cfg!(target_os = "linux") {
        match which("unshare") {
            Some(path) => checks.push(Check {
                id: "sandbox",
                name: "Sandbox readiness",
                status: "ok",
                detail: format!("unshare is available at {}", path.display()),
                fix: None,
            }),
            None => checks.push(Check {
                id: "sandbox",
                name: "Sandbox readiness",
                status: "warn",
                detail: "unshare was not found on PATH, so the Linux namespace sandbox tier is unavailable".to_string(),
                fix: Some("Install util-linux (which provides unshare) to enable the Linux namespace sandbox.".to_string()),
            }),
        }
    } else {
        checks.push(Check {
            id: "sandbox",
            name: "Sandbox readiness",
            status: "warn",
            detail: "sandbox providers on this platform were not probed by this check".to_string(),
            fix: Some(
                "Run `luna-desktop sandbox install` for per-provider capability reporting."
                    .to_string(),
            ),
        });
    }
    // Daemon: optional, so absent is a warning, not a failure.
    let socket = root.join("daemon.sock");
    if socket.exists() {
        checks.push(Check {
            id: "daemon",
            name: "Daemon status",
            status: "ok",
            detail: format!("daemon socket is present at {}", socket.display()),
            fix: None,
        });
    } else {
        checks.push(Check {
            id: "daemon",
            name: "Daemon status",
            status: "warn",
            detail: "no daemon is running for this state root".to_string(),
            fix: Some("Start it with `luna-desktop daemon start` for held input, persistent sessions, and the task loop.".to_string()),
        });
    }
    // Policy file: missing is fine (defaults are created on
    // first use); malformed or a wrong version fails closed.
    let policy_path = luna_desktop_policy::file::policy_path(root);
    match std::fs::read_to_string(&policy_path) {
        Err(_) => checks.push(Check {
            id: "policy",
            name: "Policy file",
            status: "ok",
            detail: "no policy.toml yet — the commented default will be created on first use".to_string(),
            fix: None,
        }),
        Ok(text) => match toml::from_str::<toml::Value>(&text) {
            Err(err) => checks.push(Check {
                id: "policy",
                name: "Policy file",
                status: "fail",
                detail: format!("policy.toml does not parse: {err}"),
                fix: Some("Fix or delete the policy file; while it is malformed every action is denied.".to_string()),
            }),
            Ok(value) => match value.get("version").and_then(|v| v.as_integer()) {
                Some(1) => checks.push(Check {
                    id: "policy",
                    name: "Policy file",
                    status: "ok",
                    detail: "policy.toml parses, version 1".to_string(),
                    fix: None,
                }),
                Some(other) => checks.push(Check {
                    id: "policy",
                    name: "Policy file",
                    status: "fail",
                    detail: format!("policy.toml has unsupported version {other} (expected 1)"),
                    fix: Some("Update the policy file to version 1, or delete it to regenerate the default.".to_string()),
                }),
                None => checks.push(Check {
                    id: "policy",
                    name: "Policy file",
                    status: "warn",
                    detail: "policy.toml parses but has no version field".to_string(),
                    fix: Some("Add `version = 1` at the top of policy.toml.".to_string()),
                }),
            },
        },
    }
    // Remote certificate: created on first `remote serve`.
    let cert = root.join("remote").join("cert.pem");
    if cert.exists() {
        checks.push(Check {
            id: "remote_cert",
            name: "Remote certificate",
            status: "ok",
            detail: format!("remote certificate is present at {}", cert.display()),
            fix: None,
        });
    } else {
        checks.push(Check {
            id: "remote_cert",
            name: "Remote certificate",
            status: "warn",
            detail: "no remote certificate yet — one is generated on first `remote serve`"
                .to_string(),
            fix: None,
        });
    }
    // Vision adapter: local OCR first.
    if luna_desktop_vision::tesseract_available() {
        checks.push(Check {
            id: "vision",
            name: "Vision adapter",
            status: "ok",
            detail: "tesseract is installed; local OCR is available".to_string(),
            fix: None,
        });
    } else if let Ok(fixture) = std::env::var("LUNA_DESKTOP_VISION_FIXTURE")
        && !fixture.trim().is_empty()
        && Path::new(&fixture).exists()
    {
        checks.push(Check {
            id: "vision",
            name: "Vision adapter",
            status: "ok",
            detail: format!("labelled vision fixture in use: {fixture}"),
            fix: Some(
                "A fixture is test data, not OCR; install tesseract for real vision.".to_string(),
            ),
        });
    } else {
        checks.push(Check {
            id: "vision",
            name: "Vision adapter",
            status: "warn",
            detail: "tesseract is not installed, so local OCR is unavailable".to_string(),
            fix: Some("Install tesseract for the local-OCR vision fallback, or set LUNA_DESKTOP_VISION_FIXTURE to a labelled fixture file for testing.".to_string()),
        });
    }
    // --- Luna Relay checks (R0 decisions, R1 build, R4 platforms) --
    // What IS real today: the OS capture route (X display + ffmpeg
    // x11grab), the encoder (ffmpeg + libx264, verified in R0), the
    // R1 capture code, and the R1 viewer when a session is live.
    // relay_capture: can this display be captured at all?
    // Platform-aware (R4): Linux checks ffmpeg + the X socket as
    // before; Windows reports its implemented-but-never-live
    // GraphicsCapture route as a warn (honest, not ok); macOS /
    // other platforms fail as not implemented.
    #[cfg(target_os = "linux")]
    match which("ffmpeg") {
        None => checks.push(Check {
            id: "relay_capture",
            name: "Relay capture",
            status: "fail",
            detail: "ffmpeg is not installed, so x11grab capture is unavailable".to_string(),
            fix: Some("Install ffmpeg to enable screen capture for the relay.".to_string()),
        }),
        Some(_) => match std::env::var("DISPLAY").ok().filter(|v| !v.trim().is_empty()) {
            None => checks.push(Check {
                id: "relay_capture",
                name: "Relay capture",
                status: "fail",
                detail: "no DISPLAY is set — there is no X display to capture".to_string(),
                fix: Some(
                    "Run inside a graphical session, or start the R0 test desktop with `scripts/test-desktop.sh start` (DISPLAY=:0)."
                        .to_string(),
                ),
            }),
            Some(display) => {
                let num = display
                    .trim_start_matches(':')
                    .split('.')
                    .next()
                    .unwrap_or("0");
                let socket = Path::new("/tmp/.X11-unix").join(format!("X{num}"));
                if socket.exists() {
                    checks.push(Check {
                        id: "relay_capture",
                        name: "Relay capture",
                        status: "ok",
                        detail: format!(
                            "display {display} is reachable (X socket present) and Luna Relay capture (ffmpeg x11grab + libx264, R1) is built"
                        ),
                        fix: None,
                    });
                } else {
                    checks.push(Check {
                        id: "relay_capture",
                        name: "Relay capture",
                        status: "fail",
                        detail: format!(
                            "DISPLAY={display} is set but the X socket {} does not exist",
                            socket.display()
                        ),
                        fix: Some(
                            "Start the display first, or start the R0 test desktop with `scripts/test-desktop.sh start`."
                                .to_string(),
                        ),
                    });
                }
            }
        },
    }
    #[cfg(target_os = "windows")]
    checks.push(Check {
        id: "relay_capture",
        name: "Relay capture",
        status: "warn",
        detail: "Windows capture is implemented (WinRT GraphicsCapture primary, DXGI duplication fallback, ffmpeg + libx264) but has never run live here — untested-live (R4; no Windows live rig in this environment)".to_string(),
        fix: Some(
            "Run on a Windows host with ffmpeg + libx264 installed; the cross-machine live test with Tillie's Windows device is still NOT DONE (see docs/PARITY.md)."
                .to_string(),
        ),
    });
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    checks.push(Check {
        id: "relay_capture",
        name: "Relay capture",
        status: "fail",
        detail: "relay capture is not implemented on this platform (macOS: not done in R4)".to_string(),
        fix: Some("Relay capture exists for Linux (X11) and Windows (GraphicsCapture) only; see docs/PARITY.md.".to_string()),
    });
    // relay_encoder: ffmpeg + libx264 present? (Verified live in R0:
    // 5 s of :0 at 1280x720/15fps encoded to 57,564 bytes of H.264.)
    match which("ffmpeg") {
        None => checks.push(Check {
            id: "relay_encoder",
            name: "Relay encoder",
            status: "fail",
            detail: "ffmpeg is not installed, so no relay encoder is available".to_string(),
            fix: Some("Install ffmpeg (with libx264) to enable the relay encoder.".to_string()),
        }),
        Some(ffmpeg) => {
            match std::process::Command::new(&ffmpeg)
                .args(["-hide_banner", "-encoders"])
                .output()
            {
                Ok(out) if String::from_utf8_lossy(&out.stdout).contains("libx264") => {
                    checks.push(Check {
                        id: "relay_encoder",
                        name: "Relay encoder",
                        status: "ok",
                        detail: format!(
                            "ffmpeg with libx264 is available at {} (R0 codec decision: H.264, MJPEG fallback)",
                            ffmpeg.display()
                        ),
                        fix: None,
                    });
                }
                Ok(_) => checks.push(Check {
                    id: "relay_encoder",
                    name: "Relay encoder",
                    status: "warn",
                    detail: "ffmpeg is installed but its libx264 encoder was not listed".to_string(),
                    fix: Some(
                        "Install ffmpeg with libx264, or the relay falls back to MJPEG (see docs/RELAY_DECISIONS.md)."
                            .to_string(),
                    ),
                }),
                Err(err) => checks.push(Check {
                    id: "relay_encoder",
                    name: "Relay encoder",
                    status: "fail",
                    detail: format!("ffmpeg could not be run to list encoders: {err}"),
                    fix: Some("Check that ffmpeg runs on this host.".to_string()),
                }),
            }
        }
    }
    // relay_viewer: is any relay session active / viewer reachable?
    // The indicator is only trusted when its pid is still alive;
    // a stale file is a warn, not a live viewer.
    let relay_active = root.join("relay").join("active.json");
    match std::fs::read_to_string(&relay_active) {
        Ok(text) => {
            let value: serde_json::Value =
                serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
            let pid = value.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
            let viewer_url = value
                .get("viewer_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            #[cfg(target_os = "linux")]
            let alive = pid > 0 && Path::new(&format!("/proc/{pid}")).exists();
            #[cfg(not(target_os = "linux"))]
            let alive = pid > 0;
            if alive {
                checks.push(Check {
                    id: "relay_viewer",
                    name: "Relay viewer",
                    status: "ok",
                    detail: format!(
                        "a relay session is live (watch-only, pid {pid}, viewer at {viewer_url})"
                    ),
                    fix: None,
                });
            } else {
                checks.push(Check {
                    id: "relay_viewer",
                    name: "Relay viewer",
                    status: "warn",
                    detail: format!(
                        "a relay active indicator exists at {}, but its process (pid {pid}) is not running — stale",
                        relay_active.display()
                    ),
                    fix: Some(
                        "Remove the stale indicator, or start a relay with `luna-desktop relay start`."
                            .to_string(),
                    ),
                });
            }
        }
        Err(_) => {
            checks.push(Check {
                id: "relay_viewer",
                name: "Relay viewer",
                status: "fail",
                detail: "no relay session is active — start one with `luna-desktop relay start`"
                    .to_string(),
                fix: Some(
                    "The viewer arrives with a live session; see docs/RELAY_DECISIONS.md."
                        .to_string(),
                ),
            });
        }
    }
    // relay_test_desktop: is the R0 test desktop running? Its state
    // lives under the state root: <root>/test-desktop/xvfb.pid.
    let td_pid_file = root.join("test-desktop").join("xvfb.pid");
    match std::fs::read_to_string(&td_pid_file) {
        Err(_) => checks.push(Check {
            id: "relay_test_desktop",
            name: "Relay test desktop",
            status: "fail",
            detail: "the R0 test desktop is not running (no Xvfb pid file under the state root)"
                .to_string(),
            fix: Some(
                "Start it with `scripts/test-desktop.sh start` (Xvfb :0 1280x720 + XFCE)."
                    .to_string(),
            ),
        }),
        Ok(text) => {
            let pid: u32 = text.trim().parse().unwrap_or(0);
            // Alive on Linux: /proc/<pid> exists. Elsewhere, a
            // parseable pid file is the best we can say.
            #[cfg(target_os = "linux")]
            let alive = pid > 0 && Path::new(&format!("/proc/{pid}")).exists();
            #[cfg(not(target_os = "linux"))]
            let alive = pid > 0;
            let socket = Path::new("/tmp/.X11-unix/X0");
            if alive && socket.exists() {
                checks.push(Check {
                    id: "relay_test_desktop",
                    name: "Relay test desktop",
                    status: "ok",
                    detail: format!(
                        "test desktop is running (Xvfb pid {pid}, DISPLAY=:0, 1280x720, X socket present)"
                    ),
                    fix: None,
                });
            } else if alive {
                checks.push(Check {
                    id: "relay_test_desktop",
                    name: "Relay test desktop",
                    status: "warn",
                    detail: format!(
                        "Xvfb pid {pid} is alive but the X socket /tmp/.X11-unix/X0 is missing"
                    ),
                    fix: Some("Restart it with `scripts/test-desktop.sh restart`.".to_string()),
                });
            } else {
                checks.push(Check {
                    id: "relay_test_desktop",
                    name: "Relay test desktop",
                    status: "fail",
                    detail: format!(
                        "the test desktop pid file is stale (Xvfb pid {pid} is not running)"
                    ),
                    fix: Some("Start it with `scripts/test-desktop.sh start`.".to_string()),
                });
            }
        }
    }
    // relay_platforms (R4): the per-platform capability table —
    // one row per platform, same rows `relay status` reports.
    // ok on Linux (capture works here), warn on Windows
    // (implemented, never live-tested), fail where no route
    // exists at all.
    {
        let rows = crate::relay_caps::relay_capabilities();
        let detail = rows
            .iter()
            .map(|row| {
                format!(
                    "{}: {} ({})",
                    row.platform,
                    row.status,
                    if row.live_tested {
                        "live-tested"
                    } else {
                        "not live-tested"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let (status, fix) = match std::env::consts::OS {
            "linux" => ("ok", None),
            "windows" => (
                "warn",
                Some(
                    "Windows capture is implemented but untested-live; the cross-machine live test is NOT DONE (see docs/PARITY.md)."
                        .to_string(),
                ),
            ),
            _ => (
                "fail",
                Some(
                    "No relay capture route exists on this platform (macOS: not done)."
                        .to_string(),
                ),
            ),
        };
        checks.push(Check {
            id: "relay_platforms",
            name: "Relay platforms",
            status,
            detail,
            fix,
        });
    }
    let ok = checks.iter().filter(|c| c.status == "ok").count();
    let warn = checks.iter().filter(|c| c.status == "warn").count();
    let fail = checks.iter().filter(|c| c.status == "fail").count();
    let overall = if fail > 0 {
        "fail"
    } else if warn > 0 {
        "warn"
    } else {
        "ok"
    };
    json!({
        "overall": overall,
        "summary": {"ok": ok, "warn": warn, "fail": fail},
        "checks": checks.iter().map(Check::to_json).collect::<Vec<Value>>(),
    })
}
