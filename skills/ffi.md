# Luna Desktop — FFI skill

The C library is `libluna_desktop_ffi`, ABI major 1.

- `ld_init(expected_major)` succeeds only on an exact ABI major
  match. Call it first.
- Every entry point guards nulls. Strings are NUL-terminated UTF-8,
  capped at 1 MiB. Invalid enum values return an error instead of
  undefined behaviour. Handles are opaque registry keys.
- Panics are caught and never cross the boundary. Use
  `ld_last_error()` (thread-local) after a failure, and free returned
  strings with `ld_free_string()`.
- Operations use a fixed 5-second deadline.
- Build the FFI crate with the `release-ffi` profile
  (`panic = "unwind"`); the normal release profile uses
  `panic = "abort"` and the FFI crate refuses to build that way.
- Clipboard over FFI is text-only.
- Two "exact" entry points (`ld_snapshot_exact`, `ld_click_exact`)
  deliberately refuse with `ACTION_NOT_SUPPORTED`: a C caller cannot
  supply capture proof, so exact ref actions are not available
  through them.
