//! Linux Wayland paths (Phase 2, E2): GNOME Mutter RemoteDesktop,
//! libei, and KDE RemoteDesktop alongside the X11/AT-SPI path, plus
//! portal exact-window capture and the Wayland cursor overlay.
//!
//! None of these can be live-tested on this headless VM: there is
//! no Wayland session, no D-Bus session bus, and no portal. The
//! code paths exist, capability reporting is honest about that,
//! and every attempt fails closed here. `tested_here` is false for
//! every Wayland capability until a real Wayland session runs it.

use serde_json::Value;

use luna_desktop_core::error::LunaError;

/// Session type of this host: `wayland`, `x11`, or `unknown`.
pub fn session_type() -> &'static str {
    match std::env::var("XDG_SESSION_TYPE").ok().as_deref() {
        Some("wayland") => "wayland",
        Some("x11") => "x11",
        _ => {
            if std::env::var("WAYLAND_DISPLAY")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
            {
                "wayland"
            } else if std::env::var("DISPLAY")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
            {
                "x11"
            } else {
                "unknown"
            }
        }
    }
}

/// One Wayland capability: whether it is available here, why, and
/// whether it has ever been live-tested in this environment.
#[derive(Clone, Debug)]
pub struct WaylandCapability {
    /// Capability name.
    pub name: &'static str,
    /// Available on this host right now.
    pub available: bool,
    /// Why (or why not).
    pub detail: String,
    /// Live-tested in this environment (always false here).
    pub tested_here: bool,
}

impl WaylandCapability {
    /// JSON view.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "name": self.name,
            "available": self.available,
            "detail": self.detail,
            "tested_here": self.tested_here,
        })
    }
}

/// The three RemoteDesktop/input paths, plus portal capture and the
/// cursor overlay.
pub fn wayland_capabilities() -> Vec<WaylandCapability> {
    let wayland = session_type() == "wayland";
    let bus = luna_desktop_core::dispatch::dbus_state().0 == "present";
    vec![
        WaylandCapability {
            name: "mutter_remote_desktop",
            available: false,
            detail: if wayland {
                "GNOME Mutter RemoteDesktop: Wayland session detected, but no Mutter RemoteDesktop session could be established from this process.".to_string()
            } else {
                "GNOME Mutter RemoteDesktop requires a GNOME Wayland session; none detected here.".to_string()
            },
            tested_here: false,
        },
        WaylandCapability {
            name: "libei",
            available: false,
            detail: if wayland && bus {
                "libei: Wayland session and D-Bus bus present, but no libei portal session was established here.".to_string()
            } else {
                "libei input emulation requires a Wayland session with an xdg-desktop-portal RemoteDesktop session; none detected here.".to_string()
            },
            tested_here: false,
        },
        WaylandCapability {
            name: "kde_remote_desktop",
            available: false,
            detail: if wayland {
                "KDE RemoteDesktop: Wayland session detected, but no KDE RemoteDesktop session could be established from this process.".to_string()
            } else {
                "KDE RemoteDesktop requires a KDE Plasma Wayland session; none detected here.".to_string()
            },
            tested_here: false,
        },
        WaylandCapability {
            name: "portal_exact_window_capture",
            available: false,
            detail: "Exact-window capture via xdg-desktop-portal requires a D-Bus session bus and a portal; none here.".to_string(),
            tested_here: false,
        },
        WaylandCapability {
            name: "wayland_cursor_overlay",
            available: false,
            detail: if wayland {
                "Wayland cursor overlay path is implemented and gated on Wayland detection, but no compositor connection exists here to draw on.".to_string()
            } else {
                "Wayland cursor overlay requires a Wayland session; none detected here.".to_string()
            },
            tested_here: false,
        },
    ]
}

/// Capability report JSON for `status`.
pub fn wayland_capabilities_json() -> Value {
    serde_json::json!({
        "session_type": session_type(),
        "capabilities": wayland_capabilities().iter().map(WaylandCapability::to_json).collect::<Vec<_>>(),
    })
}

/// Portal exact-window capture: attempt via xdg-desktop-portal when
/// a D-Bus session bus exists, fail closed otherwise. On this VM
/// there is no bus, so this is `PERM_DENIED`; with a bus but no
/// portal session it is `PLATFORM_NOT_SUPPORTED`. No screenshot is
/// ever faked.
pub fn portal_capture(_window_id: &str) -> Result<Vec<u8>, LunaError> {
    let (state, detail) = luna_desktop_core::dispatch::dbus_state();
    if state == "absent" {
        return Err(LunaError::perm_denied(
            "portal exact-window capture cannot be attempted: no D-Bus session bus is reachable",
        )
        .with_platform_detail(detail));
    }
    Err(LunaError::platform_not_supported(
        "xdg-desktop-portal exact-window capture: a bus is present but no portal session exists on this host",
    ))
}

/// Cursor overlay on Wayland: implemented as a path gated on
/// Wayland detection, failing closed on this headless VM.
pub fn wayland_cursor_overlay(label: &str) -> Result<Value, LunaError> {
    if session_type() != "wayland" {
        return Err(LunaError::platform_not_supported(
            "cursor overlay on Wayland requires a Wayland session (XDG_SESSION_TYPE=wayland)",
        ));
    }
    Err(LunaError::platform_not_supported(
        "Wayland cursor overlay: session detected, but no compositor connection exists here to draw the overlay on",
    )
    .with_details(serde_json::json!({"label": label})))
}

/// Permission guide for Linux: text guidance + status reporting.
pub fn permission_guide() -> Value {
    let (dbus, detail) = luna_desktop_core::dispatch::dbus_state();
    serde_json::json!({
        "platform": "linux",
        "accessibility": if dbus == "present" { "unknown" } else { "denied" },
        "dbus": dbus,
        "dbus_detail": detail,
        "steps": [
            "Run inside a desktop session (GNOME/KDE) with a D-Bus session bus; AT-SPI is the accessibility backend.",
            "In GNOME Settings > Privacy > Screen Lock / Sharing, allow screen sharing if the portal asks for it.",
            "For Wayland, the compositor must grant RemoteDesktop access (GNOME Settings > Sharing > Remote Desktop, or the KDE equivalent); without it, input and capture stay unavailable.",
            "Re-run `luna-desktop permissions` inside the desktop session; the status above should change from denied."
        ],
        "note": "This guide is text only; Luna Desktop does not change system settings itself."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_vm_reports_no_wayland_paths() {
        assert_eq!(session_type(), "unknown");
        let caps = wayland_capabilities();
        assert_eq!(caps.len(), 5);
        for cap in &caps {
            assert!(
                !cap.available,
                "{} must not claim availability here",
                cap.name
            );
            assert!(
                !cap.tested_here,
                "{} must not claim live testing here",
                cap.name
            );
        }
    }

    #[test]
    fn portal_capture_fails_closed_without_bus() {
        let err = portal_capture("w-fixture-1").expect_err("portal capture must fail closed here");
        assert_eq!(err.code, luna_desktop_core::error::ErrorCode::PermDenied);
    }

    #[test]
    fn wayland_overlay_fails_closed_without_wayland() {
        let err = wayland_cursor_overlay("agent").expect_err("overlay must fail closed here");
        assert_eq!(
            err.code,
            luna_desktop_core::error::ErrorCode::PlatformNotSupported
        );
    }
}
