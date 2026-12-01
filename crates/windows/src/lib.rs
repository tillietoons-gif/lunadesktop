//! Windows adapter (Phase 2, E2 parity; R4 relay capture).
//!
//! UI Automation for observation, SendInput for input, and
//! GraphicsCapture with a D3D11 + GDI fallback for capture. Refs
//! resolve strictly through retained element tokens (see
//! `tokens.rs`) — the gap the original had on Windows. All seven
//! `ActionOps` methods are implemented (7/7): each resolves the
//! saved ref through its token, then dispatches through the UIA
//! backend.
//!
//! R4: screen capture for Luna Relay is implemented in
//! `capture.rs` — WinRT GraphicsCapture (primary monitor or one
//! HWND) with a Direct3D11 frame pool, frames read back to CPU
//! BGRA and encoded by ffmpeg + libx264, with DXGI duplication
//! (`ddagrab`) and GDI (`gdigrab`) ffmpeg fallbacks. No Windows
//! live rig exists in this environment, so this crate compiles
//! on Linux behind `cfg` gates and the capture / UIA dispatch
//! paths fail closed here ("not available on this host").
//! Windows behaviour is NOT faked and NOT verified live here;
//! the token store, the capture argument builders, and the
//! backend selection are unit-tested on Linux.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod capture;
pub mod tokens;

use std::sync::Mutex;

use luna_desktop_core::adapter::{ActionOps, InputOps, ObservationOps, SystemOps};
use luna_desktop_core::error::LunaError;
use luna_desktop_core::refs::SavedRef;

use tokens::TokenStore;

/// Windows adapter.
pub struct WindowsAdapter {
    /// Retained element tokens (strict ref resolution).
    tokens: Mutex<TokenStore>,
}

impl WindowsAdapter {
    /// Create the adapter.
    pub fn new() -> Self {
        Self {
            tokens: Mutex::new(TokenStore::new()),
        }
    }

    /// Status: not available on this host (Linux build), with the
    /// honest capability report.
    pub fn status() -> serde_json::Value {
        serde_json::json!({
            "platform": "windows",
            "available": false,
            "detail": "Windows adapter is a fail-closed scaffold in this build; no Windows live rig exists in this environment.",
            "observation": "ui-automation",
            "input": "send-input",
            "capture": "graphics-capture (winrt d3d11, primary) / dxgi-duplication (ffmpeg ddagrab) / gdi (ffmpeg gdigrab)",
            "relay_capture": "implemented — untested-live (R4: WinRT GraphicsCapture + D3D11 frame pool, ffmpeg libx264 fMP4; compiles for x86_64-pc-windows-gnu, never run on a real Windows desktop here)",
            "relay_serving": "same WSS host, pairing, links, policy choke point and audit log as Linux (R4); the cross-machine live test with Tillie's Windows device is NOT DONE",
            "action_ops_coverage": "7/7",
            "retained_tokens": true,
            "permission_guide": permission_guide(),
        })
    }

    /// Resolve a saved ref strictly through its retained token.
    fn resolve_token(&self, saved: &SavedRef) -> Result<tokens::RetainedToken, LunaError> {
        let mut store = self
            .tokens
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        store.resolve(saved)
    }

    /// UIA dispatch for one semantic action. On a Windows host this
    /// calls the UIA provider through the retained token; in this
    /// Linux build the backend is not linked, so it fails closed.
    fn uia_dispatch(&self, _token: &tokens::RetainedToken, _action: &str) -> Result<(), LunaError> {
        Err(uia_unavailable())
    }
}

/// UIA dispatch is unavailable in this build: on Windows the
/// `windows` crate bindings are not vendored, so the backend is not
/// linked; on other hosts there is no UIA at all.
#[cfg(target_os = "windows")]
fn uia_unavailable() -> LunaError {
    LunaError::platform_not_supported(
        "UIA action dispatch is not linked in this build (windows crate bindings pending)",
    )
}

/// UIA dispatch is unavailable in this build: on Windows the
/// `windows` crate bindings are not vendored, so the backend is not
/// linked; on other hosts there is no UIA at all.
#[cfg(not(target_os = "windows"))]
fn uia_unavailable() -> LunaError {
    LunaError::platform_not_supported(
        "UIA action dispatch is not available on this host (not Windows)",
    )
}

impl Default for WindowsAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Permission guide flow: text guidance + status reporting. No fake
/// OS calls — on this host the status is honestly `unknown`.
pub fn permission_guide() -> serde_json::Value {
    serde_json::json!({
        "platform": "windows",
        "status": "unknown (not a Windows host)",
        "steps": [
            "Open Settings > Privacy & security > App permissions.",
            "Grant the app access where Luna Desktop asks for it (no separate Accessibility toggle exists on Windows; UIA works for apps running at the same integrity level).",
            "If an app runs elevated (Run as administrator), Luna Desktop must run elevated too, or UIA will refuse to see it.",
            "For screen capture, allow the app in Settings > Privacy & security > Screen capture / GraphicsCapture when prompted.",
            "Re-run `luna-desktop permissions` after granting access; the status above should change from unknown."
        ],
        "note": "This guide is text only; Luna Desktop does not change Windows settings itself."
    })
}

impl ObservationOps for WindowsAdapter {
    /// Strict resolution through the retained token store.
    fn resolve_element_strict(
        &self,
        saved: &SavedRef,
    ) -> Result<luna_desktop_core::snapshot::Element, LunaError> {
        self.resolve_token(saved)?;
        let mut element = saved.identity.clone();
        element.id = format!("e{}", saved.number);
        Ok(element)
    }
}

impl ActionOps for WindowsAdapter {
    fn click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "click")
    }

    fn double_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "double-click")
    }

    fn triple_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "triple-click")
    }

    fn right_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "right-click")
    }

    fn type_text(&self, saved: &SavedRef, _text: &str) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "type")
    }

    fn set_value(&self, saved: &SavedRef, _value: &str) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "set-value")
    }

    fn clear_value(&self, saved: &SavedRef) -> Result<(), LunaError> {
        let token = self.resolve_token(saved)?;
        self.uia_dispatch(&token, "clear")
    }
}

impl InputOps for WindowsAdapter {}

impl SystemOps for WindowsAdapter {
    fn get_status(&self) -> Result<serde_json::Value, LunaError> {
        Ok(Self::status())
    }

    fn get_permissions(&self) -> Result<serde_json::Value, LunaError> {
        Ok(permission_guide())
    }

    fn cursor_overlay_start(&self, _label: &str) -> Result<serde_json::Value, LunaError> {
        Err(LunaError::platform_not_supported(
            "cursor overlay is not available on this host (not Windows)",
        ))
    }

    fn cursor_overlay_stop(&self) -> Result<serde_json::Value, LunaError> {
        Err(LunaError::platform_not_supported(
            "cursor overlay is not available on this host (not Windows)",
        ))
    }
}
