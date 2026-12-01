//! Luna's cursor position on the captured desktop.
//!
//! On Linux this is a real XQueryPointer call (tiny C helper,
//! `src/xpointer.c`, compiled by build.rs and linked against
//! libX11) — the actual pointer position on the real desktop. On
//! any other platform, or when the display cannot be opened, the
//! position is `None`: unknown, never invented. The viewer shows
//! "cursor: unknown" in that case rather than a fake dot.

/// Pointer position in root-window pixels, or `None` when it
/// cannot be read (no X display, wrong platform, query failed).
#[cfg(target_os = "linux")]
pub fn pointer_position(display: &str) -> Option<(i32, i32)> {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};

    unsafe extern "C" {
        fn luna_xpointer(display: *const c_char, x: *mut c_int, y: *mut c_int) -> c_int;
    }

    let c_display = CString::new(display).ok()?;
    let mut x: c_int = 0;
    let mut y: c_int = 0;
    let rc = unsafe { luna_xpointer(c_display.as_ptr(), &mut x, &mut y) };
    if rc == 0 { Some((x, y)) } else { None }
}

/// Windows: a real `GetCursorPos` read (R4). Anywhere else the
/// cursor position is unknown.
#[cfg(target_os = "windows")]
pub fn pointer_position(_display: &str) -> Option<(i32, i32)> {
    luna_desktop_windows::capture::cursor_position_windows()
}

/// No X11 and no Win32 on this platform: the cursor position is
/// unknown.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn pointer_position(_display: &str) -> Option<(i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_on_missing_display_is_unknown() {
        // :99 has no X server; this must be None, never a guess.
        assert_eq!(pointer_position(":99"), None);
    }
}
