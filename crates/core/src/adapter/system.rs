//! System fragment: 44 methods. Every method defaults to
//! `PLATFORM_NOT_SUPPORTED`. Session / trace / sandbox bookkeeping
//! lives in core (file based) and is not part of this fragment.

use serde_json::Value;

use super::observation::not_supported;
use crate::error::LunaError;
use crate::refs::SavedRef;

/// System-level operations (44 methods).
pub trait SystemOps {
    /// Platform status (accessibility, display, bus, surfaces).
    fn get_status(&self) -> Result<Value, LunaError> {
        Err(not_supported("get_status"))
    }

    /// OS permission state (accessibility, screen recording, input).
    fn get_permissions(&self) -> Result<Value, LunaError> {
        Err(not_supported("get_permissions"))
    }

    /// Launch an app.
    fn launch_app(&self, _app: &str, _args: &[String]) -> Result<Value, LunaError> {
        Err(not_supported("launch_app"))
    }

    /// Close an app.
    fn close_app(&self, _app: &str) -> Result<(), LunaError> {
        Err(not_supported("close_app"))
    }

    /// Focus a window.
    fn focus_window(&self, _window_id: &str) -> Result<(), LunaError> {
        Err(not_supported("focus_window"))
    }

    /// Resize a window.
    fn resize_window(&self, _window_id: &str, _width: i64, _height: i64) -> Result<(), LunaError> {
        Err(not_supported("resize_window"))
    }

    /// Move a window.
    fn move_window(&self, _window_id: &str, _x: i64, _y: i64) -> Result<(), LunaError> {
        Err(not_supported("move_window"))
    }

    /// Minimise a window.
    fn minimize_window(&self, _window_id: &str) -> Result<(), LunaError> {
        Err(not_supported("minimize_window"))
    }

    /// Maximise a window.
    fn maximize_window(&self, _window_id: &str) -> Result<(), LunaError> {
        Err(not_supported("maximize_window"))
    }

    /// Restore a window.
    fn restore_window(&self, _window_id: &str) -> Result<(), LunaError> {
        Err(not_supported("restore_window"))
    }

    /// Open a system surface (e.g. a settings pane).
    fn open_system_surface(&self, _surface: &str) -> Result<(), LunaError> {
        Err(not_supported("open_system_surface"))
    }

    /// List notifications.
    fn list_notifications(&self) -> Result<Vec<Value>, LunaError> {
        Err(not_supported("list_notifications"))
    }

    /// Dismiss one notification by id.
    fn dismiss_notification(&self, _id: &str) -> Result<(), LunaError> {
        Err(not_supported("dismiss_notification"))
    }

    /// Dismiss all notifications.
    fn dismiss_all_notifications(&self) -> Result<(), LunaError> {
        Err(not_supported("dismiss_all_notifications"))
    }

    /// Act on a notification.
    fn notification_action(&self, _id: &str, _action: &str) -> Result<(), LunaError> {
        Err(not_supported("notification_action"))
    }

    /// Read the clipboard (text).
    fn clipboard_get(&self) -> Result<String, LunaError> {
        Err(not_supported("clipboard_get"))
    }

    /// Write text to the clipboard.
    fn clipboard_set(&self, _text: &str) -> Result<(), LunaError> {
        Err(not_supported("clipboard_set"))
    }

    /// Clear the clipboard.
    fn clipboard_clear(&self) -> Result<(), LunaError> {
        Err(not_supported("clipboard_clear"))
    }

    /// Take a screenshot (whole screen).
    fn screenshot(&self) -> Result<Vec<u8>, LunaError> {
        Err(not_supported("screenshot"))
    }

    /// Screenshot one window.
    fn screenshot_window(&self, _window_id: &str) -> Result<Vec<u8>, LunaError> {
        Err(not_supported("screenshot_window"))
    }

    /// Wait until an element appears.
    fn wait_for_element(&self, _saved: &SavedRef, _timeout_ms: u64) -> Result<bool, LunaError> {
        Err(not_supported("wait_for_element"))
    }

    /// Wait until an element disappears.
    fn wait_for_element_gone(
        &self,
        _saved: &SavedRef,
        _timeout_ms: u64,
    ) -> Result<bool, LunaError> {
        Err(not_supported("wait_for_element_gone"))
    }

    /// List displays.
    fn list_displays(&self) -> Result<Vec<Value>, LunaError> {
        Err(not_supported("list_displays"))
    }

    /// System information (OS, arch, versions).
    fn get_system_info(&self) -> Result<Value, LunaError> {
        Err(not_supported("get_system_info"))
    }

    /// OS version string.
    fn get_os_version(&self) -> Result<String, LunaError> {
        Err(not_supported("get_os_version"))
    }

    /// Frontmost app.
    fn get_frontmost_app(&self) -> Result<Value, LunaError> {
        Err(not_supported("get_frontmost_app"))
    }

    /// Number of open windows.
    fn get_window_count(&self) -> Result<usize, LunaError> {
        Err(not_supported("get_window_count"))
    }

    /// Hover over an element (physical input; headed only).
    fn hover_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("hover_element"))
    }

    /// Drag an element to a point (physical input; headed only).
    fn drag_element(&self, _saved: &SavedRef, _x: i64, _y: i64) -> Result<(), LunaError> {
        Err(not_supported("drag_element"))
    }

    /// Scroll an element.
    fn scroll_element(&self, _saved: &SavedRef, _dx: i64, _dy: i64) -> Result<(), LunaError> {
        Err(not_supported("scroll_element"))
    }

    /// Scroll an element into view.
    fn scroll_to_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("scroll_to_element"))
    }

    /// Focus an element.
    fn focus_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("focus_element"))
    }

    /// Select an element (list / combo box).
    fn select_element(&self, _saved: &SavedRef, _value: &str) -> Result<(), LunaError> {
        Err(not_supported("select_element"))
    }

    /// Toggle an element.
    fn toggle_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("toggle_element"))
    }

    /// Check a checkbox.
    fn check_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("check_element"))
    }

    /// Uncheck a checkbox.
    fn uncheck_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("uncheck_element"))
    }

    /// Expand a disclosure / tree item.
    fn expand_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("expand_element"))
    }

    /// Collapse a disclosure / tree item.
    fn collapse_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("collapse_element"))
    }

    /// Clipboard formats currently available.
    fn get_clipboard_formats(&self) -> Result<Vec<String>, LunaError> {
        Err(not_supported("get_clipboard_formats"))
    }

    /// Set clipboard text (alias used by the FFI text-only path).
    fn set_clipboard_text(&self, _text: &str) -> Result<(), LunaError> {
        Err(not_supported("set_clipboard_text"))
    }

    /// Bounds of a window.
    fn get_window_bounds(&self, _window_id: &str) -> Result<Value, LunaError> {
        Err(not_supported("get_window_bounds"))
    }

    /// Set the bounds of a window.
    fn set_window_bounds(
        &self,
        _window_id: &str,
        _x: i64,
        _y: i64,
        _w: i64,
        _h: i64,
    ) -> Result<(), LunaError> {
        Err(not_supported("set_window_bounds"))
    }

    /// Details of one display.
    fn get_display_info(&self, _display_id: &str) -> Result<Value, LunaError> {
        Err(not_supported("get_display_info"))
    }

    /// Whether an app is running.
    fn is_app_running(&self, _app: &str) -> Result<bool, LunaError> {
        Err(not_supported("is_app_running"))
    }

    /// Start the separate visible agent cursor overlay (hand/arrow +
    /// label pill). Acknowledged before real input; default disabled.
    fn cursor_overlay_start(&self, _label: &str) -> Result<Value, LunaError> {
        Err(not_supported("cursor_overlay_start"))
    }

    /// Stop the cursor overlay.
    fn cursor_overlay_stop(&self) -> Result<Value, LunaError> {
        Err(not_supported("cursor_overlay_stop"))
    }
}
