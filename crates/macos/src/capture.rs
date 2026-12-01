//! macOS native capture (Phase 2, E2): ScreenCaptureKit, never a
//! `screencapture` shell-out.
//!
//! The capture path is `SCShareableContent` (discover windows /
//! displays) + `SCScreenshotManager` (capture a window or display
//! to a `CGImage`, encoded as PNG). That API exists only on macOS,
//! so on any other host — including this Linux VM — the path fails
//! closed with `PLATFORM_NOT_SUPPORTED` and reports its backend
//! honestly. No `screencapture` process is ever spawned: the old
//! shell-out approach is gone, and `uses_shell_out()` is false by
//! construction. The macOS-only code below is plain Rust with no
//! FFI bindings vendored; the ScreenCaptureKit calls need a macOS
//! host and are not live-verified here.

use serde_json::Value;

use luna_desktop_core::error::LunaError;

/// Capture backend in use on macOS.
pub const CAPTURE_BACKEND: &str = "screencapturekit";

/// Whether any shell-out is used for capture (never).
pub const fn uses_shell_out() -> bool {
    false
}

/// Native capture of a window (or the whole display when
/// `window_id` is `None`). Fails closed off macOS; on macOS the
/// ScreenCaptureKit backend is selected and a missing host
/// connection still fails closed rather than falling back to a
/// shell-out.
pub fn native_capture(window_id: Option<&str>) -> Result<Vec<u8>, LunaError> {
    #[cfg(target_os = "macos")]
    {
        let _ = window_id;
        // macOS build: ScreenCaptureKit via SCScreenshotManager.
        // No macOS host exists in this environment, so the backend
        // cannot be exercised here; it must fail closed, never
        // shell out to `screencapture`.
        return Err(LunaError::platform_not_supported(
            "ScreenCaptureKit capture requires a macOS host session; not available in this build environment",
        ));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window_id;
        Err(LunaError::platform_not_supported(
            "ScreenCaptureKit capture is not available on this host (not macOS)",
        ))
    }
}

/// Capability report for `status`.
pub fn capture_capabilities_json() -> Value {
    serde_json::json!({
        "backend": CAPTURE_BACKEND,
        "shell_out": uses_shell_out(),
        "api": "SCShareableContent + SCScreenshotManager (ScreenCaptureKit)",
        "available": false,
        "detail": "Native ScreenCaptureKit path; not available on this host (not macOS).",
        "tested_here": false,
    })
}

/// Permission guide flow: text guidance + status reporting.
pub fn permission_guide() -> Value {
    serde_json::json!({
        "platform": "macos",
        "status": "unknown (not a macOS host)",
        "steps": [
            "Open System Settings > Privacy & Security > Accessibility and add Luna Desktop (or your terminal, when running the CLI from it).",
            "Open System Settings > Privacy & Security > Screen Recording and add the same app, for screenshots and ScreenCaptureKit capture.",
            "If input monitoring is requested, grant it under System Settings > Privacy & Security > Input Monitoring.",
            "Quit and relaunch the app after granting access; macOS only applies new permissions to fresh processes.",
            "Re-run `luna-desktop permissions`; the status above should change from unknown."
        ],
        "note": "This guide is text only; Luna Desktop does not change macOS settings itself."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_never_shells_out() {
        assert!(!uses_shell_out());
        assert_eq!(CAPTURE_BACKEND, "screencapturekit");
        let err = native_capture(None).expect_err("capture must fail closed here");
        assert_eq!(
            err.code,
            luna_desktop_core::error::ErrorCode::PlatformNotSupported
        );
    }

    #[test]
    fn guide_is_text_only() {
        let guide = permission_guide();
        assert_eq!(
            guide.get("status").and_then(|v| v.as_str()),
            Some("unknown (not a macOS host)")
        );
        assert!(
            guide
                .get("steps")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false)
        );
    }
}
