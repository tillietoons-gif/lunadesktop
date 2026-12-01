//! Linux adapter: AT-SPI over D-Bus (direct D-Bus, no libatspi),
//! with the Phase 2 Wayland paths (GNOME Mutter RemoteDesktop,
//! libei, KDE RemoteDesktop, portal exact-window capture, Wayland
//! cursor overlay) alongside it.
//!
//! Phase 1: a real attempt path that checks for a D-Bus session bus
//! and returns `PERM_DENIED` ("No D-Bus session bus is reachable")
//! when none is reachable. On this headless VM there is no bus, so
//! that IS the correct live behaviour here. AT-SPI tree reads land in
//! Phase 2.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod wayland;

use luna_desktop_core::adapter::{ActionOps, InputOps, ObservationOps, SystemOps};
use luna_desktop_core::error::LunaError;
use luna_desktop_core::refs::SavedRef;
use luna_desktop_core::snapshot::Snapshot;

/// Linux adapter (AT-SPI over D-Bus).
pub struct LinuxAdapter;

impl LinuxAdapter {
    /// Create the adapter.
    pub fn new() -> Self {
        Self
    }

    /// The error for a D-Bus / AT-SPI attempt on this host: no bus
    /// reachable means PERM_DENIED (the normal case on a headless VM);
    /// a bus without an AT-SPI client is PLATFORM_NOT_SUPPORTED.
    pub fn bus_error(&self) -> LunaError {
        let (state, detail) = luna_desktop_core::dispatch::dbus_state();
        if state == "absent" {
            return LunaError::perm_denied(detail)
                .with_suggestion("Run inside a desktop session with a D-Bus session bus, or set LUNA_DESKTOP_MOCK=1 to test against the mock adapter.");
        }
        LunaError::platform_not_supported(
            "AT-SPI tree access is not implemented in Phase 1 (bus present, no AT-SPI client yet)",
        )
    }
}

impl Default for LinuxAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ObservationOps for LinuxAdapter {
    fn observe_tree(&self, _app: Option<&str>) -> Result<Snapshot, LunaError> {
        Err(self.bus_error())
    }

    fn list_windows(&self) -> Result<Vec<luna_desktop_core::snapshot::Window>, LunaError> {
        Err(self.bus_error())
    }

    fn list_apps(&self) -> Result<Vec<serde_json::Value>, LunaError> {
        Err(self.bus_error())
    }

    fn resolve_element_strict(
        &self,
        _saved: &SavedRef,
    ) -> Result<luna_desktop_core::snapshot::Element, LunaError> {
        Err(self.bus_error())
    }
}

impl ActionOps for LinuxAdapter {}
impl InputOps for LinuxAdapter {}
impl SystemOps for LinuxAdapter {
    fn get_status(&self) -> Result<serde_json::Value, LunaError> {
        let (dbus, detail) = luna_desktop_core::dispatch::dbus_state();
        Ok(serde_json::json!({
            "platform": "linux",
            "accessibility": "denied",
            "dbus": dbus,
            "dbus_detail": detail,
            "supported_surfaces": [],
            "wayland": wayland::wayland_capabilities_json(),
        }))
    }

    fn get_permissions(&self) -> Result<serde_json::Value, LunaError> {
        Ok(wayland::permission_guide())
    }

    fn launch_app(&self, _app: &str, _args: &[String]) -> Result<serde_json::Value, LunaError> {
        Err(self.bus_error())
    }

    /// Exact-window capture goes through the xdg-desktop-portal
    /// path (fails closed on this VM: no D-Bus bus).
    fn screenshot_window(&self, window_id: &str) -> Result<Vec<u8>, LunaError> {
        wayland::portal_capture(window_id)
    }

    /// Cursor overlay: Wayland path when in a Wayland session,
    /// otherwise fail closed.
    fn cursor_overlay_start(&self, label: &str) -> Result<serde_json::Value, LunaError> {
        wayland::wayland_cursor_overlay(label)
    }

    fn cursor_overlay_stop(&self) -> Result<serde_json::Value, LunaError> {
        if wayland::session_type() != "wayland" {
            return Err(LunaError::platform_not_supported(
                "cursor overlay is not available on this host (no Wayland session)",
            ));
        }
        Ok(serde_json::json!({"enabled": false}))
    }
}
