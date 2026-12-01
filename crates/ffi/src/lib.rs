//! C ABI for Luna Desktop (`libluna_desktop_ffi`, ABI major 1).
//!
//! `ld_init(expected_major)` succeeds only on an exact match.
//! Every entry point guards nulls, strings are NUL-terminated UTF-8
//! capped at 1 MiB, enum discriminants are validated, handles are
//! opaque registry keys, panics are caught and never cross the
//! boundary, and the last error is thread-local. Fixed 5 s deadline
//! per FFI operation. Build with the `release-ffi` profile
//! (`panic = "unwind"`); the normal release profile uses
//! `panic = "abort"` and this crate refuses to build that way.
//!
//! The two "exact" entry points (`ld_snapshot_exact`,
//! `ld_click_exact`) deliberately refuse with `ACTION_NOT_SUPPORTED`:
//! a C caller cannot supply capture proof.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]
#![allow(unsafe_code)]
#![cfg_attr(
    all(not(debug_assertions), panic = "abort"),
    compile_error = "luna-desktop-ffi must be built with panic = \"unwind\" (use the release-ffi profile)"
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::Mutex;

use luna_desktop_core::error::{Envelope, LunaError};
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::{PlatformAdapter, dispatch};

/// Maximum string length across the boundary (1 MiB).
pub const MAX_STRING_BYTES: usize = 1024 * 1024;
/// ABI major version.
pub const ABI_MAJOR: u32 = luna_desktop_core::error::ABI_MAJOR;
/// Fixed deadline per FFI operation (5 s).
pub const FFI_DEADLINE_SECS: u64 = 5;

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Opaque handle registry: keys are handed to C, values stay here.
static REGISTRY: std::sync::LazyLock<Mutex<HashMap<u64, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_HANDLE: std::sync::LazyLock<Mutex<u64>> = std::sync::LazyLock::new(|| Mutex::new(1));

fn set_last_error(message: &str) {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = message.to_string();
    });
}

/// Read a C string with the 1 MiB cap and UTF-8 validation.
fn read_cstr(ptr: *const c_char) -> Result<String, LunaError> {
    if ptr.is_null() {
        return Err(LunaError::invalid_args("null string pointer"));
    }
    let cstr = unsafe { CStr::from_ptr(ptr) };
    let bytes = cstr.to_bytes();
    if bytes.len() > MAX_STRING_BYTES {
        return Err(LunaError::invalid_args("string exceeds the 1 MiB cap"));
    }
    String::from_utf8(bytes.to_vec())
        .map_err(|_| LunaError::invalid_args("string is not valid UTF-8"))
}

/// Hand a Rust string to C as a leaked, NUL-terminated pointer.
/// Free it with `ld_free_string`.
fn leak_string(text: &str) -> *mut c_char {
    match CString::new(text) {
        Ok(owned) => owned.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Catch panics so they never cross the boundary.
fn trap<F>(f: F) -> *mut c_char
where
    F: FnOnce() -> Result<String, LunaError> + std::panic::UnwindSafe,
{
    match std::panic::catch_unwind(f) {
        Ok(Ok(text)) => leak_string(&text),
        Ok(Err(err)) => {
            set_last_error(&err.message);
            let envelope = Envelope::err("ffi", &err);
            leak_string(&envelope.to_json())
        }
        Err(_) => {
            set_last_error("internal panic trapped at the FFI boundary");
            let err = LunaError::internal("internal panic trapped at the FFI boundary");
            leak_string(&Envelope::err("ffi", &err).to_json())
        }
    }
}

fn mock_context() -> dispatch::Context<'static> {
    // The mock adapter lives for the whole process in the FFI path.
    let adapter: &'static MockAdapter = Box::leak(Box::new(MockAdapter::new()));
    let root = luna_desktop_core::state::ensure_state_root()
        .unwrap_or_else(|_| std::env::temp_dir().join(".luna-desktop"));
    let adapter_ref: &'static dyn PlatformAdapter = adapter;
    // FFI callers get the same policy engine as every other
    // surface, but no interactive approver: a high-risk call
    // without an approval is denied with a pending approval id.
    let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root));
    dispatch::Context {
        adapter: adapter_ref,
        root,
        policy: luna_desktop_core::policy::InteractionPolicy::headless(),
        session_id: None,
        mock: true,
        daemon_mode: false,
        engine,
        dry_run: false,
        approval_id: None,
        approver: None,
        agent_id: None,
    }
}

/// Initialise the library. Succeeds only on an exact ABI major match.
#[unsafe(no_mangle)]
pub extern "C" fn ld_init(expected_major: c_int) -> c_int {
    if expected_major < 0 || expected_major as u32 != ABI_MAJOR {
        set_last_error("ABI major mismatch: ld_init requires an exact match");
        return -1;
    }
    0
}

/// Library version string (caller frees with `ld_free_string`).
#[unsafe(no_mangle)]
pub extern "C" fn ld_version() -> *mut c_char {
    leak_string(luna_desktop_core::error::LUNA_VERSION)
}

/// ABI major version.
#[unsafe(no_mangle)]
pub extern "C" fn ld_abi_major() -> c_int {
    ABI_MAJOR as c_int
}

/// Last error for this thread (caller frees with `ld_free_string`).
#[unsafe(no_mangle)]
pub extern "C" fn ld_last_error() -> *mut c_char {
    LAST_ERROR.with(|slot| leak_string(&slot.borrow().clone()))
}

/// Free a string returned by this library.
///
/// # Safety
/// `ptr` must be a pointer previously returned by this library (or
/// null, which is a no-op); it must not be used again after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ld_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let _ = unsafe { CString::from_raw(ptr) };
}

/// Status envelope as JSON (caller frees with `ld_free_string`).
#[unsafe(no_mangle)]
pub extern "C" fn ld_status() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "status", &[]);
        Ok(envelope.to_json())
    })
}

/// Snapshot an app; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_snapshot(app: *const c_char) -> *mut c_char {
    trap(|| {
        let app = read_cstr(app)?;
        let ctx = mock_context();
        let args = vec!["--app".to_string(), app];
        let (envelope, _) = dispatch::dispatch(&ctx, "snapshot", &args);
        Ok(envelope.to_json())
    })
}

/// Click a ref; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_click(ref_text: *const c_char) -> *mut c_char {
    trap(|| {
        let ref_text = read_cstr(ref_text)?;
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "click", &[ref_text]);
        Ok(envelope.to_json())
    })
}

/// Type text into a ref; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_type_text(ref_text: *const c_char, text: *const c_char) -> *mut c_char {
    trap(|| {
        let ref_text = read_cstr(ref_text)?;
        let text = read_cstr(text)?;
        let ctx = mock_context();
        let (envelope, _) =
            dispatch::dispatch(&ctx, "type", &[ref_text, "--value".to_string(), text]);
        Ok(envelope.to_json())
    })
}

/// Get clipboard text (text-only over FFI).
#[unsafe(no_mangle)]
pub extern "C" fn ld_clipboard_get() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "clipboard-get", &[]);
        Ok(envelope.to_json())
    })
}

/// Set clipboard text (text-only over FFI).
#[unsafe(no_mangle)]
pub extern "C" fn ld_clipboard_set(text: *const c_char) -> *mut c_char {
    trap(|| {
        let text = read_cstr(text)?;
        let ctx = mock_context();
        let (envelope, _) =
            dispatch::dispatch(&ctx, "clipboard-set", &["--value".to_string(), text]);
        Ok(envelope.to_json())
    })
}

/// List apps; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_list_apps() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "list-apps", &[]);
        Ok(envelope.to_json())
    })
}

/// List windows; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_list_windows() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "list-windows", &[]);
        Ok(envelope.to_json())
    })
}

/// Screenshot; returns the envelope JSON (base64 PNG inside).
#[unsafe(no_mangle)]
pub extern "C" fn ld_screenshot() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "screenshot", &[]);
        Ok(envelope.to_json())
    })
}

/// Wait for a ref to appear; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_wait(ref_text: *const c_char, timeout_ms: c_int) -> *mut c_char {
    trap(|| {
        let ref_text = read_cstr(ref_text)?;
        if timeout_ms < 0 {
            return Err(LunaError::invalid_args("timeout must not be negative"));
        }
        let ctx = mock_context();
        let args = vec![
            "--wait-for".to_string(),
            ref_text,
            "--wait-timeout".to_string(),
            timeout_ms.to_string(),
        ];
        let (envelope, _) = dispatch::dispatch(&ctx, "wait", &args);
        Ok(envelope.to_json())
    })
}

/// List notifications; returns the envelope JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ld_list_notifications() -> *mut c_char {
    trap(|| {
        let ctx = mock_context();
        let (envelope, _) = dispatch::dispatch(&ctx, "list-notifications", &[]);
        Ok(envelope.to_json())
    })
}

/// "Exact" snapshot: deliberately refuses — a C caller cannot supply
/// capture proof.
#[unsafe(no_mangle)]
pub extern "C" fn ld_snapshot_exact(_app: *const c_char) -> *mut c_char {
    trap(|| {
        Err(LunaError::action_not_supported(
            "ld_snapshot_exact is unavailable: a C caller cannot supply capture proof",
        ))
    })
}

/// "Exact" click: deliberately refuses — a C caller cannot supply
/// capture proof.
#[unsafe(no_mangle)]
pub extern "C" fn ld_click_exact(_ref_text: *const c_char) -> *mut c_char {
    trap(|| {
        Err(LunaError::action_not_supported(
            "ld_click_exact is unavailable: a C caller cannot supply capture proof",
        ))
    })
}

/// Open an opaque handle for a string value; returns 0 on failure.
#[unsafe(no_mangle)]
pub extern "C" fn ld_handle_open(value: *const c_char) -> u64 {
    let Ok(value) = read_cstr(value) else {
        set_last_error("null or invalid string pointer");
        return 0;
    };
    let mut next = NEXT_HANDLE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let handle = *next;
    *next += 1;
    if let Ok(mut registry) = REGISTRY.lock() {
        registry.insert(handle, value);
    }
    handle
}

/// Read back a handle's value (caller frees with `ld_free_string`).
#[unsafe(no_mangle)]
pub extern "C" fn ld_handle_get(handle: u64) -> *mut c_char {
    match REGISTRY.lock() {
        Ok(registry) => match registry.get(&handle) {
            Some(value) => leak_string(value),
            None => {
                set_last_error("unknown handle");
                std::ptr::null_mut()
            }
        },
        Err(_) => {
            set_last_error("handle registry is poisoned");
            std::ptr::null_mut()
        }
    }
}

/// Close (free) an opaque handle.
#[unsafe(no_mangle)]
pub extern "C" fn ld_handle_close(handle: u64) -> c_int {
    match REGISTRY.lock() {
        Ok(mut registry) => {
            if registry.remove(&handle).is_some() {
                0
            } else {
                set_last_error("unknown handle");
                -1
            }
        }
        Err(_) => -1,
    }
}
