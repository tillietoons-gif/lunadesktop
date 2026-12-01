# Phase 0 decisions — locked 2026-11-29

These are the five decisions the plan said to settle in Phase 0.
They are locked here; changing one needs a note in this file with a date.

1. **Project name and licence:** Luna Desktop. Binary `luna-desktop`,
   library `libluna_desktop_ffi`. Licence Apache-2.0, matching the
   original agent-desktop.
2. **Remote transport:** encrypted WebSocket (WSS). It streams events
   and screen relay, not just request/response. gRPC was considered
   and set aside: WebSocket is simpler to ship, browser-friendly, and
   enough for Phase 5 basic remote.
3. **Vision grounding:** local OCR first; grounding model pluggable
   behind one interface (local or API). Privacy and offline use matter
   for desktop content, so the default path never uploads a screenshot.
4. **Policy file format:** TOML, human-readable, versioned, user-owned,
   at `~/.luna-desktop/policy.toml` by default. Default risk tiers are
   set in `crates/policy/src/tiers.rs` (observe = low, act = medium,
   delete/send/purchase/system = high, needs approval).
5. **Remote in 1.0:** yes — basic remote mode stays in Phase 5 and in
   1.0, under host policy, with a user-visible active indicator and a
   host-side stop. If remote slips, 1.0 slips with it; it is not cut
   silently.

## Other Phase 0 choices

- **Core language:** Rust, workspace shape mirroring the original
  (core / linux / macos / windows / ffi / cli), edition 2024.
- **Daemon:** local socket / named pipe, JSON envelope reused. CLI
  delegates to the daemon when it is running; stateless CLI remains
  available beside it.
- **Observation:** AX (macOS), UIA (Windows), AT-SPI via D-Bus (Linux).
- **Distribution:** npm wrapper plus signed native installers.
- **Test rigs (honest status, 2026-11-29):** this VM is a headless
  Linux box — no D-Bus session bus, no AT-SPI, no tesseract. Linux
  live-desktop tests run here only as "denied / no bus" conformance,
  plus a mock adapter and fixture trees. macOS and Windows live rigs
  do not exist yet in this environment; they are a Phase 0 exit-criteria
  gap to close on a real Mac / Windows machine before 1.0, not something
  to pretend is done.
