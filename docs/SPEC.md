# Luna Desktop — build spec (from scratch)

Source of truth for behaviour: the plan PDF
(`~/workspace/your_files/agent-desktop-clone-plan/agent-desktop-clone-plan.pdf`)
and the reverse-engineering report
(`~/workspace/rea-tools/agent-desktop-report.md`).
The research clone at `~/workspace/rea-tools/agent-desktop` is research
material only — **never copy files, code, or text from it into this repo**.
Reimplement behaviour from this spec and the plan.

## Identity

- Project: Luna Desktop. Binary: `luna-desktop`. Library:
  `libluna_desktop_ffi`. Licence: Apache-2.0.
- Language: Rust, edition 2024. Rust 1.100.1 at `~/.cargo/bin`.
- Workspace members: `crates/core`, `crates/linux`, `crates/macos`,
  `crates/windows`, `crates/ffi`, `crates/daemon`, `crates/policy`,
  `crates/vision`, plus the CLI in `src/`.
- Architecture rule: **core never imports a platform crate**; platform
  crates never import each other. Policy/vision/daemon may depend on
  core only (daemon may also depend on policy).
- File hygiene: no `unwrap`/`expect` outside tests (deny in non-test
  code), keep files small (aim ≤400 lines), doc comments only.
- State root: `~/.luna-desktop` by default, `LUNA_DESKTOP_HOME`
  relocates it. Files 0600, dirs 0700, atomic writes, reject symlinked
  or wrongly-owned state paths.

## JSON envelope (every command, exit 0/1/2)

```json
{"version": "1.0", "ok": true, "command": "snapshot", "data": {...}}
{"version": "1.0", "ok": false, "command": "click",
 "error": {"code": "STALE_REF", "message": "...", "suggestion": "...",
           "recovery": {"strategy": "...", "retryable": false},
           "platform_detail": "...", "details": {...},
           "disposition": {"delivery": "not_delivered", "retry": "safe"}}}
```

- Exit 0 success, 1 structured error, 2 argument/parse error.
- No `--json` flag — JSON is the only output.
- Envelope version: `1.0` for Luna Desktop (do not reuse the original's
  2.6/2.7 — ours is a new product).

### 17 error codes

`PERM_DENIED, ELEMENT_NOT_FOUND, APP_NOT_FOUND, ACTION_FAILED,
ACTION_NOT_SUPPORTED, STALE_REF, AMBIGUOUS_TARGET, WINDOW_NOT_FOUND,
PLATFORM_NOT_SUPPORTED, TIMEOUT, INVALID_ARGS, NOTIFICATION_NOT_FOUND,
SNAPSHOT_NOT_FOUND, SANDBOX_NOT_FOUND, POLICY_DENIED, APP_UNRESPONSIVE,
INTERNAL`

### Delivery / retry disposition

- `delivery`: `unknown | not_delivered | delivery_uncertain |
  delivered_unverified | delivered_verified`
- `retry`: `unknown | safe | unsafe`
- Retry an action only when `retry` is `safe`. A `RecoveryHint` is
  emitted only when `retry == Safe`.
- Never emit an unconditional success flag (no `clicked: true`).
  Stateful actions must re-read the element and report
  `delivered_verified` (postcondition met),
  `delivered_unverified` (no usable postcondition), or fail.

## Snapshots and refs

- Snapshot ID: `s` + base36 hash of (nanotime, pid, counter, random),
  e.g. `s8f3k2p9`.
- Refs are always qualified: `@<snapshot_id>:e<N>`. Bare `@e1` is
  rejected with `INVALID_ARGS`.
- Only addressable elements get refs: interactive role, or an element
  advertising a primary action.
- A ref records: role, stable identity (native id, stable name,
  description, value), process identity (pid + process-instance token),
  source (app / window id / title / bounds hash / surface), scope/path,
  geometry (bounds + hash — never identity), capabilities, identity proof.
- Capture proof: count the element's full predicate against one
  complete whole-window read (depth 50): `Unique | Twins | Unproven`.
- Resolution re-reads the recorded window in full. Zero matches over a
  complete observation → `STALE_REF` (`saved_ref_absent`); two or more
  → `AMBIGUOUS_TARGET` (`saved_ref_ambiguous` / `identity_not_unique`);
  incomplete evidence → `TIMEOUT` (`identity_unknown`). Stale and
  ambiguous are not retryable (`retryable: false` in details).
- Refmaps stored under `<state root>/snapshots/<id>/refmap.json`,
  capped at 1 MiB each; newest 128 snapshots kept, pruned to 96.
- Default snapshot deadline 3,000 ms. Incomplete full snapshot still
  succeeds with `complete: false, truncated: true`; a `--root` drill
  returns `TIMEOUT` instead of a partial tree.

## Commands — 61 total, 57 operational in stateless mode

Observe (6): `snapshot, find, get, is, screenshot, list-surfaces`
Act on a ref (16): `click, double-click, triple-click, right-click,
type, set-value, clear, focus, select, toggle, check, uncheck, expand,
collapse, scroll, scroll-to`
Keyboard & mouse (10): `press, hover, drag, mouse-move, mouse-click,
mouse-wheel, key-down, key-up, mouse-down, mouse-up`
Apps & windows (12): `launch, close-app, list-apps, list-windows,
list-displays, focus-window, resize-window, move-window, minimize,
maximize, restore, open-system-surface`
Notifications (4): `list-notifications, dismiss-notification,
dismiss-all-notifications, notification-action`
Clipboard (3): `clipboard-get, clipboard-set, clipboard-clear`
Wait (1): `wait`
Sessions (3): `session, trace, cursor-overlay`
Sandboxes (1): `sandbox`
System (5): `status, permissions, version, batch, skills`

- The 4 held-input commands (`key-down, key-up, mouse-down, mouse-up`)
  refuse in stateless mode with `ACTION_NOT_SUPPORTED` ("unavailable in
  stateless mode") until the daemon exists (Phase 2); then they work
  via the daemon. That is how all 61 become operational.
- Global flags (11): `--trace, --trace-strict, --session, --agent-id,
  --headed, --wait-for, --wait-for-gone, --wait-timeout, -v/--verbose,
  --debug, --screenshot`. Env: `LUNA_DESKTOP_SESSION`,
  `LUNA_DESKTOP_AGENT_ID`, `LUNA_DESKTOP_HOME`.
- Headless by default. `--headed` allows focus-steal + cursor move.
  Physical-only commands (`double-click, triple-click, hover, drag,
  mouse-click, mouse-move, mouse-wheel`) and clipboard write require
  `--headed`. Never switch to headed to recover from a headless failure.
- Timeouts: ref actions 5,000 ms, snapshot 3,000 ms,
  find/list-windows/list-apps 5,000 ms, launch/wait 30,000 ms,
  batch 60,000 ms.
- `batch`: sequential, same dispatch; nested batch, sandbox and
  cursor-overlay rejected inside batch.
- `--stdin` only for `type, set-value, clipboard-set`: ≤128 KiB,
  UTF-8, no NUL, pipe/file only; value redacted from returned JSON.
- Stateful actions read before, dispatch, then poll every 50 ms up to
  400 ms until the postcondition holds.
- `launch --cdp <port>`: appends `--remote-debugging-port` +
  `--remote-debugging-address=127.0.0.1`, rejects caller-supplied
  `--remote-debugging-*` switches, rejects launching when an instance
  is already running, verifies the DevTools endpoint. Warn in docs:
  every local account can reach the `--cdp` port.

## PlatformAdapter trait

Marker supertrait over four fragment traits; every method defaults to
`PLATFORM_NOT_SUPPORTED` (fail closed).

- `ObservationOps`: 30 methods (observe tree, list windows, query app
  inventory, get tree, resolve element strict, list surfaces, get live
  value/state/actions/element, hit test, etc.)
- `ActionOps`: 7 methods
- `InputOps`: 8 methods
- `SystemOps`: 44 methods (permissions, launch, focus, screenshot,
  clipboard via InputOps, notifications, wait subscription, sandbox
  provider script, etc.)

Platform is chosen at compile time (`#[cfg(target_os)]`); an
unsupported platform is a compile error. Only the FFI `stub-adapter`
feature may use a stub that returns `not_supported` for everything.

- macOS: AX API, batched attribute reads, native capture (do NOT shell
  out to `screencapture`), permission prompt/guide flow, retained
  element tokens.
- Windows: UI Automation, SendInput, GraphicsCapture/D3D11 + GDI
  fallback, retained element tokens (Phase 2 parity fix — original
  lacked this), permission guide flow.
- Linux: AT-SPI over D-Bus (direct D-Bus, no libatspi), X11 XTest,
  Wayland via GNOME Mutter RemoteDesktop + libei + KDE RemoteDesktop
  (Phase 2), portal screenshot with exact-window capture, D-Bus signal
  subscription for `wait`, cursor overlay on Wayland (Phase 2).

## Sessions, trace, cursor overlay

- Sessions under `<root>/sessions/<id>/`, manifest `session.json`
  (max 64 KiB): id, name, created_at, ended_at, trace mode, artifacts
  mode, cursor overlay. IDs 1–64 chars `[A-Za-z0-9_-]`; generated ids
  `run-<epoch_millis>-<pid>-<counter>`.
- Selection: explicit `--session` > `LUNA_DESKTOP_SESSION` env > none.
  In Phase 1, `session start` does NOT activate later processes (caller
  must pass the id); Phase 2 daemon activates it for daemon/MCP.
- Trace: JSONL, one file per process segment, first line `trace.meta`.
  Caps: file ≤64 MiB, event ≤1 MiB, per-session budget 32 MiB /
  100,000 events. Full artifacts: 128 MiB / 200 screenshots / 64 MiB
  refmaps. `trace show` default limit 500.
- Cursor overlay: separate visible agent cursor (hand/arrow + label
  pill, ≤6 words / 512 bytes), acknowledged before real input.
  Default disabled. Wayland support in Phase 2.

## MCP

- Phase 1: `luna-desktop mcp` serves 75 `desktop_*` tools over stdio,
  derived from the command tree (56 top-level + 19 leaves from 5
  parents: skills 3, session 4, sandbox 8, trace 2, cursor-overlay 2).
  Child-process model acceptable in Phase 1. Max 8 concurrent calls,
  4 MiB messages. Screenshots also as MCP image blocks.
  `sandbox exec` is a raw passthrough (guest stdout verbatim).
- Phase 5 (MCP v2): in-process, streaming, per-call timeout, real
  sessions, safe secret passing. Keep all 75 tool names stable.

## FFI

- `libluna_desktop_ffi`, ABI major **1** (ours is a new product; bump
  only on breaking change). `ld_init(expected_major)` succeeds only on
  exact match — function names use the `ld_` prefix, NOT `ad_`.
- Must build with `panic = "unwind"` profile; null guards, strings
  NUL-terminated UTF-8 ≤1 MiB, enum discriminants validated, handles
  are opaque registry keys, panics caught and never cross the boundary,
  thread-local last-error. Fixed 5 s deadline per FFI operation.
- Mirror the original's 90-function surface in spirit (version/
  lifecycle, observation, actions/input, clipboard, notifications,
  wait/trace, errors/logging, ownership, struct-size getters), renamed
  `ld_*`. Two "exact" entry points deliberately refuse
  `ACTION_NOT_SUPPORTED` (a C caller cannot supply capture proof).

## Skills

- Skills compiled into the binary, matched to its version:
  `luna-desktop skills get desktop|platform|macos|windows|linux|ffi`.
  Text is written from scratch for Luna Desktop (do not copy the
  original's skill text). Put skill markdown under `skills/`.

## Policy (Phase 3, design now so Phase 1 does not need rework)

- Policy file: TOML at `~/.luna-desktop/policy.toml`, versioned,
  user-owned. Default tiers: observe = low, act = medium, delete /
  send / purchase / system = high (needs approval). Read-only mode.
- Every action path (CLI, MCP, SDK, remote, replay) goes through
  policy. No side doors. Policy decisions are logged.

## Vision (Phase 4, design now)

- Vision refs are a distinct, labelled kind (`vision`), with a
  confidence score, in the same envelope. Never mix vision and
  accessibility identity silently. Local OCR first; grounding model
  pluggable behind one interface; default path never uploads a
  screenshot.

## Remote (Phase 5, design now)

- Encrypted WebSocket (WSS). Host-side policy enforced, user-visible
  active indicator, host-side stop. Same commands, same envelope.

## Sandbox (Phase 5)

- One API across platforms, honest capability reporting. Linux:
  container/namespace basic tier. Windows: Windows Sandbox.
  macOS: VM provider. If a platform cannot isolate the network, the
  API says so.

## Testing — honest rules for this VM

- This VM is headless Linux: no D-Bus session bus, no AT-SPI, no
  tesseract. Linux live tests run here only as "denied / no bus"
  conformance, plus a mock adapter and fixture trees.
- macOS/Windows live rigs do not exist here. Implement the code,
  test what can be tested here, record the gap in BUILD_LOG.md.
  Never fake a macOS/Windows live test.
- Every phase ends with a working, tested build: `cargo build`,
  `cargo test`, and real CLI runs. Record actual output in
  BUILD_LOG.md. Never claim a test passed without running it.
