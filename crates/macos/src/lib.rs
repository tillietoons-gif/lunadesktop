//! macOS adapter (Phase 2, E2 parity).
//!
//! The real macOS adapter uses the Accessibility (AX) API with
//! batched attribute reads, native ScreenCaptureKit capture (see
//! `capture.rs` — never a `screencapture` shell-out), and retained
//! element tokens. No macOS live rig exists in this environment, so
//! this crate compiles on Linux behind `cfg` gates and fails closed
//! here. macOS behaviour is NOT faked and NOT verified live here.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod capture;

use luna_desktop_core::adapter::{ActionOps, InputOps, ObservationOps, SystemOps};
use luna_desktop_core::error::LunaError;

/// macOS adapter.
pub struct MacosAdapter;

impl MacosAdapter {
    /// Create the adapter.
    pub fn new() -> Self {
        Self
    }

    /// Status: not available on this host, with the honest
    /// capability report.
    pub fn status() -> serde_json::Value {
        serde_json::json!({
            "platform": "macos",
            "available": false,
            "detail": "macOS adapter is a fail-closed scaffold in this build; no macOS live rig exists in this environment.",
            "observation": "ax-api (batched attribute reads)",
            "retained_tokens": true,
            "capture": capture::capture_capabilities_json(),
            "permission_guide": capture::permission_guide(),
        })
    }
}

impl Default for MacosAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ObservationOps for MacosAdapter {}
impl ActionOps for MacosAdapter {}
impl InputOps for MacosAdapter {}
impl SystemOps for MacosAdapter {
    fn get_status(&self) -> Result<serde_json::Value, LunaError> {
        Ok(Self::status())
    }

    fn get_permissions(&self) -> Result<serde_json::Value, LunaError> {
        Ok(capture::permission_guide())
    }

    /// Screenshots go through the native ScreenCaptureKit path.
    fn screenshot(&self) -> Result<Vec<u8>, LunaError> {
        capture::native_capture(None)
    }

    /// Exact-window screenshots go through ScreenCaptureKit too.
    fn screenshot_window(&self, window_id: &str) -> Result<Vec<u8>, LunaError> {
        capture::native_capture(Some(window_id))
    }

    fn cursor_overlay_start(&self, _label: &str) -> Result<serde_json::Value, LunaError> {
        Err(LunaError::platform_not_supported(
            "cursor overlay is not available on this host (not macOS)",
        ))
    }

    fn cursor_overlay_stop(&self) -> Result<serde_json::Value, LunaError> {
        Err(LunaError::platform_not_supported(
            "cursor overlay is not available on this host (not macOS)",
        ))
    }
}
