//! Input fragment: 8 methods. Every method defaults to
//! `PLATFORM_NOT_SUPPORTED`. Held input (key-down / key-up /
//! mouse-down / mouse-up) is refused in stateless mode until the
//! daemon exists (Phase 2).

use super::observation::not_supported;
use crate::error::LunaError;

/// Physical keyboard and mouse input (8 methods).
pub trait InputOps {
    /// Press (down + up) a key.
    fn press_key(&self, _key: &str) -> Result<(), LunaError> {
        Err(not_supported("press_key"))
    }

    /// Hold a key down (stateless mode refuses this).
    fn key_down(&self, _key: &str) -> Result<(), LunaError> {
        Err(not_supported("key_down"))
    }

    /// Release a held key (stateless mode refuses this).
    fn key_up(&self, _key: &str) -> Result<(), LunaError> {
        Err(not_supported("key_up"))
    }

    /// Move the mouse to a point.
    fn mouse_move(&self, _x: i64, _y: i64) -> Result<(), LunaError> {
        Err(not_supported("mouse_move"))
    }

    /// Click the mouse at a point.
    fn mouse_click(&self, _x: i64, _y: i64, _button: &str) -> Result<(), LunaError> {
        Err(not_supported("mouse_click"))
    }

    /// Hold a mouse button down (stateless mode refuses this).
    fn mouse_down(&self, _button: &str) -> Result<(), LunaError> {
        Err(not_supported("mouse_down"))
    }

    /// Release a held mouse button (stateless mode refuses this).
    fn mouse_up(&self, _button: &str) -> Result<(), LunaError> {
        Err(not_supported("mouse_up"))
    }

    /// Scroll the mouse wheel.
    fn mouse_wheel(&self, _dx: i64, _dy: i64) -> Result<(), LunaError> {
        Err(not_supported("mouse_wheel"))
    }
}
