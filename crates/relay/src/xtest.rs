//! XTest input driver (R3): the relay's own control channel for
//! coordinate clicks and typing on a real X11 desktop.
//!
//! Luna's Linux adapter implements no input ops (it fails closed
//! with PERM_DENIED — no AT-SPI on this VM), so a viewer click at
//! raw screen coordinates cannot go through Luna's adapter at all.
//! This driver calls the X server's XTest extension directly
//! (tiny C helper, `src/xtest.c`, libXtst). It is used only from
//! `control::execute_coordinate_action`, which runs first: a live
//! control grant, the input lease, and the host policy engine —
//! so XTest never runs for a viewer who was refused upstream.
//!
//! On non-Linux (or when the display cannot be opened) every
//! function fails with a plain error — never a silent no-op, never
//! an invented success.

use std::ffi::CString;

#[cfg(target_os = "linux")]
mod ffi {
    use std::os::raw::{c_char, c_int};

    unsafe extern "C" {
        pub fn luna_xtest_move(display_name: *const c_char, x: c_int, y: c_int) -> c_int;
        pub fn luna_xtest_click(
            display_name: *const c_char,
            x: c_int,
            y: c_int,
            button: c_int,
        ) -> c_int;
        pub fn luna_xtest_key(display_name: *const c_char, keysym_name: *const c_char) -> c_int;
        pub fn luna_xtest_type(display_name: *const c_char, text: *const c_char) -> c_int;
    }
}

fn describe(code: i32, what: &str) -> String {
    match code {
        -1 => format!("cannot open the X display for {what}"),
        -2 => format!("unknown key for {what}"),
        -3 => format!("unsupported character in {what} (ASCII only)"),
        -4 => "XTest is not available on this X server".to_string(),
        _ => format!("XTest failed for {what} (code {code})"),
    }
}

/// Move the pointer to screen coordinates (x, y).
pub fn move_to(display: &str, x: i64, y: i64) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let name = CString::new(display).map_err(|_| "bad display name".to_string())?;
        let rc = unsafe { ffi::luna_xtest_move(name.as_ptr(), x as i32, y as i32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(describe(rc, "mouse-move"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (display, x, y);
        Err("XTest input is Linux/X11 only".to_string())
    }
}

/// Click at screen coordinates. `button` is the X button number
/// (1 = left, 2 = middle, 3 = right).
pub fn click_at(display: &str, x: i64, y: i64, button: u32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let name = CString::new(display).map_err(|_| "bad display name".to_string())?;
        let rc = unsafe { ffi::luna_xtest_click(name.as_ptr(), x as i32, y as i32, button as i32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(describe(rc, "mouse-click"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (display, x, y, button);
        Err("XTest input is Linux/X11 only".to_string())
    }
}

/// Press and release one key by X keysym name (`Return`, `Tab`,
/// `Escape`, `space`, `BackSpace`, …).
pub fn press_key(display: &str, key: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let name = CString::new(display).map_err(|_| "bad display name".to_string())?;
        let keysym = CString::new(key).map_err(|_| "bad key name".to_string())?;
        let rc = unsafe { ffi::luna_xtest_key(name.as_ptr(), keysym.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(describe(rc, &format!("key {key}")))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (display, key);
        Err("XTest input is Linux/X11 only".to_string())
    }
}

/// Type ASCII text at the current keyboard focus, character by
/// character (Shift is held for capitals and shifted symbols).
pub fn type_text(display: &str, text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let name = CString::new(display).map_err(|_| "bad display name".to_string())?;
        let body = CString::new(text).map_err(|_| "text contains a NUL byte".to_string())?;
        let rc = unsafe { ffi::luna_xtest_type(name.as_ptr(), body.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(describe(rc, "type"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (display, text);
        Err("XTest input is Linux/X11 only".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xtest_refuses_an_unreachable_display() {
        // :99 is the display nothing listens on (the R1 test uses
        // it the same way). The failure must be an honest error,
        // never a silent success.
        assert!(move_to(":99", 10, 10).is_err());
        assert!(click_at(":99", 10, 10, 1).is_err());
        assert!(press_key(":99", "Return").is_err());
        assert!(type_text(":99", "hi").is_err());
    }
}
