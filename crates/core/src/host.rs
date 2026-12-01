//! Real-host status and permissions: what this host can actually
//! do, reported honestly (denied / no bus on a headless VM).

use serde_json::{Value, json};

use crate::dispatch::Context;

/// Real-host status: this VM is headless, so accessibility is denied
/// and there is no D-Bus session bus. This is live behaviour, not the
/// mock adapter.
pub fn host_status(ctx: &Context<'_>) -> Value {
    let (dbus, detail) = dbus_state();
    let daemon_socket = ctx.root.join("daemon.sock");
    // Tree health (N9): report the apps/regions whose trees are
    // broken or empty, with the likely cause and the vision
    // fallback suggestion. On this headless VM the real adapter
    // cannot read a tree, so the health entry says so honestly.
    let tree_health = match ctx.adapter.observe_tree(None) {
        Ok(snapshot) => crate::smart::tree_health(&snapshot),
        Err(err) => json!([{
            "app": "*",
            "window": null,
            "status": "no_tree",
            "cause": err.message,
            "suggestion": "No desktop is reachable here; on a real desktop use `snapshot --vision` when an app has no accessibility tree.",
        }]),
    };
    json!({
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "version": crate::error::LUNA_VERSION,
        "accessibility": "denied",
        "dbus": dbus,
        "dbus_detail": detail,
        "supported_surfaces": [],
        "state_root": ctx.root.to_string_lossy(),
        "mock": ctx.mock,
        "headed": ctx.policy.headed,
        "daemon_running": daemon_socket.exists(),
        "daemon_socket": daemon_socket.to_string_lossy(),
        "remote_active": remote_active(&ctx.root),
        "tree_health": tree_health,
        "vision": {
            "tesseract": if luna_desktop_vision::tesseract_available() { "present" } else { "absent" },
            "fixture": std::env::var("LUNA_DESKTOP_VISION_FIXTURE").unwrap_or_default(),
            "min_confidence": luna_desktop_vision::VisionConfig::from_env().min_confidence,
            "headed_threshold": luna_desktop_vision::HEADED_CONFIDENCE_THRESHOLD,
            "note": "Local OCR first; the default path never uploads a screenshot. Set LUNA_DESKTOP_VISION_FIXTURE to a labelled fixture file for testing without tesseract.",
        },
    })
}

/// Whether a remote-control session is active for this state root
/// (Phase 5): a live `remote/active.json` whose pid still exists.
pub fn remote_active(root: &std::path::Path) -> bool {
    let path = root.join("remote").join("active.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return false,
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return false,
    };
    let pid = value.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Real-host permissions.
pub fn host_permissions() -> Value {
    json!({
        "platform": std::env::consts::OS,
        "accessibility": "denied",
        "screen_recording": "unknown",
        "input_monitoring": "unknown",
        "detail": "No D-Bus session bus is reachable, so accessibility permission cannot be probed on this host.",
    })
}

/// D-Bus session bus reachability on this host.
pub fn dbus_state() -> (&'static str, String) {
    match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(addr) if !addr.trim().is_empty() => {
            ("present", format!("DBUS_SESSION_BUS_ADDRESS={addr}"))
        }
        _ => match std::env::var("XDG_RUNTIME_DIR") {
            Ok(dir) => {
                let socket = std::path::Path::new(&dir).join("bus");
                if socket.exists() {
                    (
                        "present",
                        format!("session bus socket at {}", socket.display()),
                    )
                } else {
                    ("absent", "No D-Bus session bus is reachable".to_string())
                }
            }
            Err(_) => ("absent", "No D-Bus session bus is reachable".to_string()),
        },
    }
}
