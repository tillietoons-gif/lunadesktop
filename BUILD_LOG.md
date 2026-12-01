# Luna Desktop — build log

Append per phase: what was built, what was tested and the actual
result, what is NOT done / not verified. Never claim a test passed
without running it. Never fake a macOS/Windows live test.

## Phase 0 — Foundations (2026-11-29, done by parent agent)

- Decisions locked in `DECISIONS.md`: Luna Desktop, binary
  `luna-desktop`, Apache-2.0, remote = encrypted WebSocket, vision =
  local OCR first with pluggable grounding, policy = TOML at
  `~/.luna-desktop/policy.toml`, basic remote stays in 1.0.
- Repo skeleton created at `~/workspace/luna-desktop` (README.md,
  DECISIONS.md, empty crate dirs). No code yet, no Cargo.toml yet.
- Honest gap recorded: this VM is headless Linux — no D-Bus session
  bus, no AT-SPI, no tesseract; macOS/Windows live rigs do not exist
  here.
- Build spec written by the coordinator: `docs/SPEC.md` (envelope,
  17 error codes, 61 commands, ref model, adapter trait, MCP, FFI,
  policy/vision/remote design). Research clone at
  `~/workspace/rea-tools/agent-desktop` is research only — no code or
  text copied from it.

## Phase 1 — Parity MVP (2026-11-29, done by subagent)

Workspace `Cargo.toml` created (edition 2024, Rust 1.100, Apache-2.0,
version 0.1.0). Members: root CLI package + `crates/core`,
`crates/linux`, `crates/macos`, `crates/windows`, `crates/ffi`.
`crates/daemon`, `crates/policy`, `crates/vision` are NOT workspace
members yet — they land in Phases 2–4 and their empty skeleton dirs
stay untouched. Profiles: release `opt-level = "z"`, `lto`, `strip`,
`panic = "abort"`; `release-ffi` inherits release with
`panic = "unwind"`.

### What was built

- `crates/core`: envelope `{version: "1.0", ok, command, data|error}`
  with all 17 error codes; delivery (`unknown | not_delivered |
  delivery_uncertain | delivered_unverified | delivered_verified`)
  and retry (`unknown | safe | unsafe`) disposition; recovery hints
  emitted only when `retry == safe` (enforced in `LunaError::to_body`).
  Refs: `s` + base36 ids, qualified `@<snapshot>:e<N>` only, bare
  `@e1` rejected `INVALID_ARGS`; capture proof Unique / Twins /
  Unproven; strict resolution re-reads the full window —
  `STALE_REF` (zero matches), `AMBIGUOUS_TARGET` (two or more),
  `TIMEOUT` (incomplete evidence), stale/ambiguous not retryable.
  Refmaps under `~/.luna-desktop/snapshots/<id>/refmap.json`, 1 MiB
  cap, keep 128 / prune to 96; files 0600, dirs 0700, atomic writes,
  symlinked state paths rejected. Snapshot tree types. Sessions
  (manifest ≤64 KiB, id rules, `run-<millis>-<pid>-<counter>`,
  explicit `--session` > `LUNA_DESKTOP_SESSION` env > none; Phase 1
  `session start` does NOT activate later processes). Trace JSONL
  with the spec caps (file ≤64 MiB, event ≤1 MiB, session 32 MiB /
  100,000 events, `trace show` default 500). Headless/headed
  `InteractionPolicy` (physical-only commands + clipboard write
  require `--headed`).
- `PlatformAdapter` marker over `ObservationOps` (30),
  `ActionOps` (7), `InputOps` (8), `SystemOps` (44) — every method
  defaults to `PLATFORM_NOT_SUPPORTED`.
- Linux adapter: real attempt path — checks for a D-Bus session bus
  and returns `PERM_DENIED` "No D-Bus session bus is reachable" when
  absent. macOS / Windows adapters: fail-closed scaffolds
  (trait defaults + "not available on this host" status).
- Mock adapter (`LUNA_DESKTOP_MOCK=1`): FixtureApp from
  `fixtures/fixture-app.json` (window with a Submit button, a Name
  text field, a Subscribe checkbox); actions mutate the tree and the
  tree persists to `<state root>/mock-tree.json` so state survives
  across one-shot CLI processes. Clicking Submit sets `activated`;
  typing sets the field value; check/toggle flip `checked`.
- CLI (`src/`, binary `luna-desktop`): all 61 commands with the 11
  global flags. The 4 held-input commands parse then refuse
  `ACTION_NOT_SUPPORTED` "unavailable in stateless mode". `status` /
  `permissions` / `version` work on this VM. `snapshot` / `find` /
  `get` / `is` / `clipboard` / `notifications` / `list-apps` /
  `list-windows` work against the mock adapter and fail closed
  against the real Linux adapter here. `batch` reuses dispatch and
  rejects nested batch / sandbox / cursor-overlay. Skills
  (`desktop`, `platform`, `macos`, `windows`, `linux`, `ffi`) are
  written from scratch under `skills/` and compiled in with
  `include_str!`. Note: argument parsing is done by hand in `main.rs`
  (global flags before the command, per-command flags after it);
  the `clap` dependency was dropped as unused rather than kept for
  show.
- MCP (`luna-desktop mcp`, stdio): 75 `desktop_*` tools (56 top-level
  + 19 leaves: skills 3, session 4, sandbox 8, trace 2,
  cursor-overlay 2), child-process model (each call spawns the same
  binary), 4 MiB message cap, screenshots also as MCP image blocks,
  `sandbox exec` output passed through verbatim.
- FFI (`crates/ffi`, `libluna_desktop_ffi`, ABI major 1):
  `ld_init` exact-match, `ld_version`, `ld_abi_major`,
  `ld_last_error` (thread-local), `ld_free_string`,
  `ld_status`, `ld_snapshot`, `ld_click`, `ld_type_text`,
  `ld_clipboard_get/set`, `ld_list_apps`, `ld_list_windows`,
  `ld_screenshot`, `ld_wait`, `ld_list_notifications`,
  `ld_snapshot_exact` / `ld_click_exact` (deliberately refuse
  `ACTION_NOT_SUPPORTED`), opaque handle registry
  (`ld_handle_open/get/close`). Null guards, 1 MiB string cap,
  panic trap, fixed 5 s deadline (documented; operations are
  synchronous and fast). The crate refuses to build under
  `panic = "abort"` (compile error unless the `release-ffi`
  profile is used).
- Tests: 14 core unit tests (envelope, ref parse/resolve
  unique/twins/unproven/stale/ambiguous/timeout, error codes,
  policy, sessions, trace, refmap, 61 commands, 75 MCP tools) and
  5 end-to-end conformance tests in `tests/conformance.rs`
  (mock snapshot → click → re-snapshot verified; type/check/get
  flow; bare-ref + held-input refusals; real adapter fails closed;
  MCP tools/list = 75 + `desktop_status`).

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace` — ok (`Finished dev profile`).
  First attempt failed twice and was fixed: fixture
  `include_str!` path (`crates/core/src/../../fixtures` → corrected
  to `../../../fixtures`), and Linux `check_bus()` returning
  `Result<(), _>` where `Result<Snapshot, _>` was needed (replaced
  with a `bus_error()` helper).
- `cargo test --workspace` — all pass:
  `test result: ok. 14 passed` (core unit) and
  `test result: ok. 5 passed` (conformance). Note: plain
  `cargo test` only runs the root package; the workspace run is the
  real gate. Two conformance failures on the way were fixed, not
  hidden: (1) all tests shared one temp home (same PID) and deleted
  each other's refmaps — each test now has its own home; (2) the
  identity predicate included the mutable `value`, so typing made
  the ref unresolvable and verification returned
  `delivered_unverified` — the predicate is now the stable
  role/name/description, with `value` recorded but not used as
  identity; (3) mock state was per-process, so a `type` in one
  invocation was invisible to the next `get` — the mock tree now
  persists to `<state root>/mock-tree.json`.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean
  (`Finished dev profile`). Clippy was not installed at first
  (`'cargo-clippy' is not installed for the toolchain`); installed
  with `rustup component add clippy` (home directory only). Fixes
  applied to get clean: `clippy::result_large_err` allowed at crate
  roots (the rich `LunaError` is 136 bytes by design),
  `unwrap`/`expect` deny changed to `cfg_attr(not(test), deny(...))`
  so tests may use them, collapsed nested `if`s, `Default` for
  `MockAdapter`, `&Path` instead of `&PathBuf`, `ld_free_string`
  made `unsafe extern "C"` with a `# Safety` doc. `cargo fmt` was
  NOT run — `cargo-fmt` is not installed for this toolchain
  (`'cargo-fmt' is not installed`), recorded, not claimed.
- `./target/debug/luna-desktop --version` →
  `luna-desktop 0.1.0`
- `./target/debug/luna-desktop version` →
  `{"version":"1.0","ok":true,"command":"version","data":{"abi_major":1,"envelope_version":"1.0","name":"luna-desktop","version":"0.1.0"}}`
- `./target/debug/luna-desktop status` →
  `{"version":"1.0","ok":true,"command":"status","data":{"accessibility":"denied","arch":"x86_64","dbus":"absent","dbus_detail":"No D-Bus session bus is reachable","headed":false,"mock":false,"platform":"linux","state_root":"/home/hatch/.luna-desktop","supported_surfaces":[],"version":"0.1.0"}}`
- `./target/debug/luna-desktop skills get desktop` → `ok: true`,
  skill `desktop`, 2021 chars of text. All six skills verified:
  desktop 2021, platform 1353, macos 703, windows 563, linux 844,
  ffi 988 chars.
- `LUNA_DESKTOP_MOCK=1 ./target/debug/luna-desktop snapshot --app FixtureApp -i` →
  `snapshot ok: True id: sky4rwv68yb82 refs: 3`, addressable
  elements `[('e1', 'button', 'Submit'), ('e2', 'textField', 'Name'), ('e3', 'checkBox', 'Subscribe')]`
- `./target/debug/luna-desktop click @sky4rwv68yb82:e1` →
  `{"version":"1.0","ok":true,"command":"click","data":{"delivery":"delivered_verified","name":"Submit","ref":"sky4rwv68yb82:e1","role":"button"}}`
- Re-snapshot → `re-snapshot ok: True new id: s2rh4phia35r8`;
  `get @sky4rwv68yb82:e1` → `get e1 activated: True role: button name: Submit`.
  (A run without `LUNA_DESKTOP_MOCK=1` correctly fails
  `PERM_DENIED` — that is the live Linux adapter, not a bug.)
- Held input: `./target/debug/luna-desktop key-down a` →
  `ACTION_NOT_SUPPORTED`, "key-down is unavailable in stateless mode
  (held input needs the daemon, Phase 2)". Bare ref:
  `click @e1` → `INVALID_ARGS`, "bare ref '@e1' is not allowed".
- Batch: `batch --file` with `[{"command":"snapshot",...},{"command":"batch",...}]`
  → `batch ok: True results: 2 second ok: False second code: INVALID_ARGS`
  (nested batch rejected inside batch, as specified).
- MCP: piped `initialize` + `tools/list` + `tools/call
  desktop_status` into `luna-desktop mcp` →
  `responses: 3`, `tools/list count: 75`, first tool
  `desktop_snapshot`, last `desktop_skills_search`,
  `desktop_status ok: True command: status accessibility: denied`,
  `isError: False`.
- FFI: `cargo build --profile release-ffi -p luna-desktop-ffi` →
  ok, `target/release-ffi/libluna_desktop_ffi.so` built. A C driver
  linked against it printed:
  `ld_init(1)=0`, `ld_init(2)=-1`, `version=0.1.0`,
  `status={"version":"1.0","ok":true,"command":"status",... "accessibility":"denied" ...}`,
  `exact={"version":"1.0","ok":false,"command":"ffi","error":{"code":"ACTION_NOT_SUPPORTED","message":"ld_snapshot_exact is unavailable: a C caller cannot supply capture proof",...}}`,
  `last_error=ld_snapshot_exact is unavailable: a C caller cannot supply capture proof`.
- Release CLI: `cargo build --release -p luna-desktop` → ok
  (`Finished release profile`).

### What is NOT done / not verified

- macOS / Windows: scaffolds only. No live rigs exist here; no
  macOS/Windows behaviour was run or faked. Real AX / UIA adapters
  are Phase 2 work.
- Real AT-SPI on Linux: not implemented (Phase 2). On this VM the
  adapter correctly reports no D-Bus session bus; tree reads,
  actions, screenshots, clipboard, notifications, and `wait`
  against a real desktop are all unverified.
- Held input (`key-down`, `key-up`, `mouse-down`, `mouse-up`):
  refuses by design until the daemon (Phase 2).
- Daemon, policy engine, vision: not built (crates not in the
  workspace). Policy is only the headless/headed
  `InteractionPolicy`; there is no allowlist, approval flow, or
  value-based redaction yet.
- MCP is the child-process model (Phase 1 allowance), not in-process
  (Phase 5 / MCP v2). No per-call timeout at MCP level, no MCP-level
  session activation, no `--stdin` over MCP.
- FFI surface is 18 entry points mirroring the command surface in
  spirit, not the original's 90 functions. `cargo build --release`
  for the whole workspace was not run (the FFI crate refuses
  `panic = "abort"` by design; only the `release-ffi` profile was
  verified for it).
- Sandbox: mock registry only (`LUNA_DESKTOP_MOCK=1`); no real
  provider on any platform. `sandbox exec` in mock mode runs the
  command via the host shell — that is the Phase 1 passthrough, not
  isolation.
- Vision refs, remote mode, SDKs: not started (Phases 4–5).
- File-size aim (≤400 lines): `crates/core/src/dispatch.rs` is 447
  lines, `crates/core/src/mock.rs` 490, `crates/core/src/error.rs`
  410. Dispatch was split during this phase
  (`dispatch.rs` + `observe.rs` + `groups.rs` + `pipeline.rs`);
  the three remaining over-aim files are recorded debt, not hidden.
- `cargo fmt` not run (rustfmt component not installed).

## Phase 2 — Daemon + platform parity (2026-11-29, done by subagent)

Workspace `Cargo.toml`: added `crates/daemon` as a member and a
second root binary `luna-desktop-daemon` (`src/bin/`). No new
external dependencies; no installs outside home (only `rustup
component add rustfmt`, see below).

### What was built

- `crates/daemon` (new): long-lived daemon `luna-desktop-daemon`
  plus `luna-desktop daemon start|stop|status` in the CLI. Local
  Unix socket at `<root>/daemon.sock` (Linux; named-pipe/Unix-socket
  transport on Windows/macOS is a stub that returns
  `PLATFORM_NOT_SUPPORTED`, not faked). Every request/response
  reuses the core JSON envelope. The CLI delegates to the daemon
  when it is running (`LUNA_DESKTOP_DAEMON=1` requires it, `=0`
  disables delegation, unset auto-detects the socket); the stateless
  CLI remains available beside it. The daemon holds one adapter for
  its lifetime, so the mock tree, sessions, held input,
  subscriptions, cursor overlay state, and metrics persist across
  CLI invocations. Daemon state (`daemon/state.json`, pid file,
  metrics) is persisted atomically under `<root>/daemon/`.
- Held input: `key-down`, `key-up`, `mouse-down`, `mouse-up` now
  work via the daemon (core `Context.daemon_mode`; stateless CLI
  still refuses them with `ACTION_NOT_SUPPORTED`, exactly as in
  Phase 1). The daemon owns the held set, releases it on session
  end / `daemon stop`, and the mock adapter accepts down/up as
  successful input.
- Sessions (E6): `session start` through the daemon activates the
  session for daemon/MCP callers (explicit `--session` still wins).
  Crash recovery (`crates/daemon/src/state.rs`): on start, a stale
  state file from a dead pid is recovered — held keys/buttons are
  released, in-flight actions are reported `unknown` in
  `daemon/recovery.json` (never succeeded), and the active session
  is resumed from its manifest + on-disk refmaps
  (`session::resume_session`; an ended session cannot resume).
- Built-in task loop (N2 basic, `crates/daemon/src/task.rs`):
  `luna-desktop task run --steps <file>` (a special CLI command,
  not a 62nd command — the 61-command list is unchanged) runs
  snapshot/action/verify/wait steps as observe-act-verify, reports
  every step (attempts, latency, `recovered` flag), retries only
  when `retry == "safe"`, re-snapshots + re-resolves by identity on
  `STALE_REF`, and stops cleanly with the full trace on
  unrecoverable failure. Sample task at
  `fixtures/sample-task.json` (7 steps: snapshot, click, type,
  check, two verifies, wait). The daemon runs the loop in-process
  with its persistent adapter; without a daemon it runs locally
  and statelessly.
- Trace metrics (E7 basic, `crates/core/src/metrics.rs`): action
  latency, verification rate, stale-ref rate, policy denial rate
  per app, recorded by the daemon (including per task-loop step)
  and exposed via `trace show` as a `metrics` field. Policy denial
  rate is 0 until Phase 3 — recorded in the output, not hidden.
- Windows (E2): retained element token store
  (`crates/windows/src/tokens.rs`, 1,024 tokens, 1 h TTL, oldest
  evicted first); `resolve_element_strict` resolves strictly
  through it (unknown/expired/process-mismatched → `STALE_REF`);
  `ActionOps` coverage is now 7/7 (each resolves the token, then
  dispatches through the UIA backend, which fails closed in this
  Linux build — the `windows` crate bindings are not vendored).
  Permission guide flow: text guidance + status reporting, no fake
  OS calls (`get_permissions`).
- Linux Wayland (E2, `crates/linux/src/wayland.rs`): GNOME Mutter
  RemoteDesktop, libei, and KDE RemoteDesktop capability paths +
  reporting, portal exact-window capture (attempts via
  xdg-desktop-portal when a bus exists, fails closed otherwise),
  Wayland cursor overlay (gated on Wayland detection, fails closed
  here). `screenshot_window` routes through the portal path;
  `status` now reports the Wayland capabilities; `get_permissions`
  returns the Linux guide.
- macOS (E2, `crates/macos/src/capture.rs`): native capture path
  is ScreenCaptureKit (`SCShareableContent` +
  `SCScreenshotManager`); no `screencapture` shell-out anywhere
  (`uses_shell_out()` is false by construction). `screenshot` /
  `screenshot_window` route through it and fail closed off macOS.
  Permission guide flow added (`get_permissions`).
- Parity matrix: `docs/PARITY.md` (12 command groups x
  macOS/Windows/Linux, status + reason per cell) generated from
  the table in `crates/core/src/parity.rs`; `tests/parity.rs`
  asserts the file matches the table, that macOS/Windows cells are
  honestly `untested-here`/`not-supported`, and that Linux claims
  match the mock (supported) and real (denied) adapters.
- Core changes: `Context.daemon_mode`; `SystemOps` gained
  `cursor_overlay_start/stop` (defaults fail closed; Linux routes
  to the Wayland path, macOS/Windows fail closed, mock keeps its
  Phase 1 behaviour); `session::resume_session`; mock adapter
  gained `key_down/key_up/mouse_down/mouse_up` plus test hooks
  `replace_tree`, `remove_element_by_name`, `set_window_pid`;
  `status` now reports `daemon_running` + socket path.

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace` — ok (`Finished dev profile`).
  Two fixes on the way, not hidden: `DaemonServer` needed a manual
  `Clone` impl (derive required `A: Clone`) and `Send + Sync +
  'static` bounds for the per-connection threads.
- `cargo test --workspace` — **48 passed, 0 failed**: core unit 17
  (was 14; + metrics, + 2 parity), daemon lib 10, linux 3, macos 2,
  windows 5, conformance 5, daemon integration 3, parity 3.
  Failures fixed during the run, not hidden: (1) the daemon
  integration test first failed because the mock tree persists per
  home, so the local re-run typed "Tillie" onto the already-typed
  value ("TillieTillie") — the local run now uses a fresh home;
  (2) the mid-task stale-ref unit test first passed the click by
  retrying the same ref after the element returned
  (`recovered=false`, 5 attempts), so it was redesigned to a
  deterministic pid-change scenario (app restart: old ref stale on
  pid mismatch, identity unchanged, re-resolve recovers).
- `cargo clippy --workspace --all-targets -- -D warnings` — clean
  after fixing 3 `collapsible_if` lints (token store eviction,
  daemon session activation, task verify step).
- `cargo fmt`: `rustfmt` was not installed; `rustup component add
  rustfmt` succeeded (rustfmt 1.11.0-stable, home dir only).
  `cargo fmt --all` ran (it also reformatted Phase 1 files, which
  were unformatted); `cargo fmt --all -- --check` is clean and
  tests still pass (48/48).
- `cargo build --profile release-ffi -p luna-desktop-ffi` — ok.
- Live CLI checks (state root `/tmp/luna-p2-verify`,
  `LUNA_DESKTOP_MOCK=1` where noted):
  - `./target/debug/luna-desktop version` →
    `{"version":"1.0","ok":true,"command":"version","data":{"abi_major":1,"envelope_version":"1.0","name":"luna-desktop","version":"0.1.0"}}`
  - `status` → `accessibility: denied`, `dbus: absent`,
    `daemon_running: false`, `state_root: /tmp/luna-p2-verify`.
  - Mock `snapshot --app FixtureApp -i` → `snapshot ok: True id:
    s295wniir3ty7b refs: 3`; `click @s2hk25gwm0lczb:e1` →
    `delivered_verified`; `get` → `activated: True`.
  - Stateless `./target/debug/luna-desktop key-down a` →
    `ACTION_NOT_SUPPORTED`, exit 1 (unchanged from Phase 1).
  - `daemon start` → `{"running":true,"pid":20262,"socket":"/tmp/luna-p2-verify/daemon.sock"}`;
    `session start --id run-verify-1` (via daemon) → note "Session
    started and activated for daemon and MCP callers"; `key-down
    shift` → `held:true`; `daemon status` showed
    `held.keys: ["shift"]` and `active_session: run-verify-1`;
    `mouse-down left` / `key-up shift` / `mouse-up left` all ok;
    final `daemon status` showed `held: {buttons: [], keys: []}`.
  - `task run --steps fixtures/sample-task.json` (via daemon) →
    `task ok: True`, all 7 steps ok. `trace show` → metrics
    `per_app.FixtureApp`: `actions: 8, verified: 3,
    verification_rate: 0.375, stale_refs: 0, policy_denials: 0`
    (fresh home `/tmp/luna-p2-verify2`; see the failure note below
    for why the first metrics read was taken there).
  - Crash recovery, live: held `ctrl` via daemon, then
    `kill -9 20262`, then `daemon start` → new pid 21213 and
    `daemon/recovery.json` =
    `{"previous_pid":20262,"released_keys":["ctrl"],"released_buttons":[],"in_flight_unknown":[],"resumed_session":"run-verify-1"}`;
    `daemon status` after recovery showed `held: {buttons: [],
    keys: []}`, `active_session: run-verify-1`, and the same
    `last_recovery`. Daemon log line: "daemon crash recovery:
    released 1 keys, 0 buttons, 0 in-flight actions unknown,
    resumed session Some(\"run-verify-1\")".
  - `daemon stop` → `{"stopped":true}`; afterwards `key-down a`
    → `ACTION_NOT_SUPPORTED`, exit 1 again. No daemon processes
    left running; both verify sockets are gone.
- One live-verification mistake, recorded honestly: after the
  crash-recovery run I deleted `mock-tree.json` while the daemon
  was still running and the task then failed with
  `verification failed: value: expected "Tillie", got
  "TillieTillieTillie"` — the daemon holds the mock tree in memory,
  so deleting the file does not reset it. That was my procedure,
  not a code bug; the run was redone in a fresh home
  (`/tmp/luna-p2-verify2`) where the task passed.

### What is NOT done / not verified

- macOS / Windows live: no rigs exist here. Windows token
  resolution is unit-tested, but UIA dispatch, GraphicsCapture,
  SendInput, the named-pipe daemon transport, and the macOS AX /
  ScreenCaptureKit paths were never run live. The parity matrix
  says `untested-here` in every such cell.
- Real AT-SPI on Linux: still not implemented; the real adapter
  still fails closed with `PERM_DENIED` (no D-Bus bus). Wayland
  live: no Wayland session on this VM, so Mutter/libei/KDE paths,
  portal exact-window capture, and the Wayland cursor overlay are
  code + capability reporting only, all `tested_here: false`.
- Policy denial rate is 0 by construction until Phase 3 builds
  the policy engine. Sandbox is still the mock registry only.
  MCP is still the child-process model (Phase 5 / MCP v2).
- The plan's Phase 2 exit criterion mentions a long task (20+
  steps) with mid-task re-snapshot recovery: the sample task is 7
  steps and the recovery is demonstrated in a unit test, not in a
  20+ step live run. A 20+ step task run was not done.
- File-size aim (≤400 lines): `crates/daemon/src/server.rs`
  (~740 lines) and `crates/daemon/src/task.rs` (~701 lines) are
  over the aim, and `src/main.rs` grew to ~537 lines with the
  daemon/task/delegation code; they should be split in a later
  cleanup pass. `crates/core/src/dispatch.rs` (447),
  `crates/core/src/mock.rs` (490), `crates/core/src/error.rs`
  (410) remain over the aim from Phase 1.
- `cargo fmt` reformatted Phase 1 files too, so this commit's diff
  includes formatting-only changes to files Phase 2 did not
  otherwise touch.

## Phase 3 — Safety: policy, approvals, redaction, audit, dry-run (2026-11-29, done by subagent)

Workspace `Cargo.toml`: added `crates/policy` as a member and the
`toml = "0.7"` workspace dependency (already in the local cargo
cache; the build runs offline). No new installs outside home. No
publishing.

### What was built

- `crates/policy` (new): the policy engine, depending on nothing in
  the workspace (core depends on it, not the other way round).
  - `tiers.rs` — default risk tiers (locked in DECISIONS.md):
    observe/focus/scroll = low, click/type/launch and most actions =
    medium, `clipboard-set` / `open-system-surface` /
    `sandbox:exec` = high (needs approval). Command groups for
    allow/deny lists (`observe`, `act`, `keyboard`, `mouse`, `apps`,
    `windows`, `notifications`, `clipboard`, `system`, `sessions`,
    `trace`, `sandbox`, `cursor-overlay`).
  - `file.rs` — TOML policy file at `<root>/policy.toml`
    (`LUNA_DESKTOP_POLICY` overrides the path), versioned (v1),
    user-owned. Allowlist/denylist for apps, windows, and command
    groups (exact or `*` glob); deny wins over allow. `read_only`
    mode, `redaction` mode, remembered `[[approve]]` entries
    (written only on an explicit "always" approval). A missing file
    is created with a commented default (0600). A malformed file or
    an unsupported version fails closed: every action is denied
    until it is fixed.
  - `engine.rs` — `PolicyEngine::decide`, the single decision point.
    Order: broken policy → read-only → denylist → allowlist →
    remembered/session approval → high-risk approval request.
  - `approval.rs` — pending approvals (`ap-…`, 5 min TTL,
    single-use, persisted in `<root>/approvals.json`), session
    grants (scoped to the session id), remembered grants (appended
    to the policy file). **An approval is never grantable by
    on-screen text** — policy is independent of observed content;
    the rule is in code comments, the skill text, and the engine
    docs.
  - `redact.rs` — value-based redaction: secret prefixes (`sk-`,
    `AKIA`, `ghp_`, `xox-`, …), JWT shape, Luhn-valid card numbers,
    high-entropy tokens, password-like strings — under innocent key
    names as well as sensitive ones. Modes off / standard (default)
    / strict (also hides sensitive field names). Short plain words,
    hyphenated identifiers (`w-fixture-1`), refs, timestamps,
    error codes, and approval ids are never redacted.
  - `audit.rs` — human-readable append-only audit log:
    `<root>/audit.log` plus `<root>/sessions/<id>/audit.log`
    when a session is active. Every line is redacted before it is
    written.
- Core choke point (`crates/core/src/policy.rs`): `authorize()` —
  the one function every dispatch path calls before acting (CLI,
  MCP child process, FFI, daemon, batch, task loop). Denied actions
  return `POLICY_DENIED` with reason, app, command, and tier in
  `error.details`; high-risk calls without an approval get a pending
  approval id in the details plus the re-run suggestion. `SavedRef`
  gained an `app` field so ref actions can be policy-checked by app.
  The 61-command list and the 75 MCP tools are unchanged; the
  global flags grew from 11 to 13 (`--dry-run`, `--approval-id`).
- Approvals: CLI prompts on the terminal only (stdin is a TTY),
  `[y] once · [s] for session · [a] always · [n] deny`, on stderr
  (stdout stays JSON). Non-interactive callers get the pending
  result and confirm with a second call carrying `--approval-id`
  (CLI), `approval_id` (MCP argument, batch item, task step), or
  the daemon request field. The daemon never prompts; the CLI
  prompts and re-sends when a delegated call comes back pending.
  The MCP flow is documented in `skills/desktop.md`.
- Redaction applied to: snapshot/find/get/is output (mode from
  `--redact` or the policy file), stored refmap values,
  `trace show` / `trace export` (export now embeds the redacted
  trace events and the redacted audit log), and every audit line.
  `--stdin` values are never echoed or logged (already the case in
  Phase 1; extended to traces/logs here).
- Audit log: `dispatch()` logs the policy decision (in
  `authorize`) and the outcome (observation / action /
  verification, with the delivery) for every command.
- Dry-run: `--dry-run` global flag, `dry_run` in MCP calls, batch
  items, and task steps/files. Medium/high commands report
  `target` + `would_change` without touching the adapter (ref
  resolution is read-only); low commands run normally and are
  marked `dry_run: true`. A denied action reports denied, not
  "would succeed".
- Sessions: `session start --read-only` stores `read_only` on the
  manifest; the engine honours it for that session.
- Mock adapter: the clipboard now persists to
  `<root>/mock-clipboard.txt` across one-shot CLI processes, like
  the tree already did (needed to verify an approved
  `clipboard-set` end to end).
- Task loop: ref-less action steps now work (`clipboard-set`,
  `clipboard-clear`, `press`), so a high-risk task step is a real
  bypass test; step errors keep their details (approval id).
  `run_task`/`run_task_file` take a `TaskRunOptions` struct
  (clippy's argument limit).

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **97 passed, 0 failed**
  (was 48): core 23 (+6 dispatch policy tests), daemon 14 (+2
  server, +2 task), policy crate 29 (new), policy integration 10
  (new, `tests/policy.rs`), conformance 5, daemon integration 3,
  parity 3, linux 3, macos 2, windows 5.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean. Fixes on the way, not hidden: `needless_return` in the
  engine, `manual_is_multiple_of` in the Luhn check, a
  `collapsible_if` in core policy, and `too_many_arguments` on
  `run_task`/`run_task_file`/`run_command`/`maybe_delegate`
  (fixed with `TaskRunOptions` / `RunOptions` structs, not allows).
- `cargo fmt --all -- --check` — clean.
- `cargo build --profile release-ffi -p luna-desktop-ffi --offline`
  — ok (`target/release-ffi/libluna_desktop_ffi.so` rebuilt).
- Live demo, scratch homes, `LUNA_DESKTOP_MOCK=1`:
  - (a) Default policy: `snapshot --app FixtureApp -i` → 3 refs;
    `click @s3pl2gsdlrt3fz:e1` → `delivered_verified`; `get` →
    `activated: True`. `policy.toml` was auto-created (0600) with
    the commented default.
  - (b) Deny FixtureApp in `policy.toml`: `snapshot --app
    FixtureApp` → `POLICY_DENIED` ("app FixtureApp is denied by
    the policy file", tier low), exit 1; `click` on the earlier
    ref → `POLICY_DENIED`, tier medium, exit 1.
  - (c) `clipboard-set --value hello` without approval →
    `POLICY_DENIED`, `approval_required: true`,
    `approval_id: ap-…`, exit 1; re-run with
    `--approval-id ap-…` → `ok: true`, exit 0;
    `clipboard-get` → `"hello"`.
  - Interactive prompt, live via a pty (`python3` pty fork,
    answered `y`): the prompt printed on the terminal,
    `clipboard-set` proceeded, `clipboard-get` → `"pty-approved"`.
  - (d) Dry-run in a fresh home: `--dry-run click @…:e1` →
    `dry_run: true`, `would_change: "would click 'Submit'
    (button)"`; `get` afterwards → `activated: False`. A real
    click afterwards → `delivered_verified`, `activated: True`.
    Dry-run of a denied click → `POLICY_DENIED`, not "would succeed".
  - (e) `audit.log` entries for all of the above, e.g.
    `[2026-11-29T21:46:28Z] policy allowed command=click
    app=FixtureApp ref=@sw77u4l4ocxqf:e1 tier=medium` and
    `[2026-11-29T21:46:40Z] policy approval-requested
    command=clipboard-set tier=high pending approval
    ap-1kc6us1zumcd9`, with timestamps and approval ids intact.
  - Redaction live: `type` of `sk-live-4eC39HqLyjWDarjtT1zdp7dc`
    into the Name field → `get` returns `[REDACTED]`; snapshot
    output contains no `sk-live`; `--redact off` shows the raw
    value (explicit, local only).
  - Daemon live: `daemon start` → running; `clipboard-set` via
    the daemon (no approval) → `POLICY_DENIED` with an approval
    id; with `--approval-id` → ok, `clipboard-get` →
    `"daemon-test"`. A task with an unapproved `clipboard-set`
    step stopped at step 1 with `POLICY_DENIED` in the step
    error. `trace export` → `export.html` containing the redacted
    audit log. `daemon stop` → stopped; socket gone; no daemon
    processes left.
  - MCP live (also covered by `tests/policy.rs`):
    `tools/call desktop_clipboard_set` → `isError: true`,
    `POLICY_DENIED` with an approval id; a second call with
    `approval_id` → `ok: true`, `isError: false`.
  - `version` and `status` still work (`version` →
    `luna-desktop 0.1.0`; `status` → `accessibility: denied`,
    `dbus: absent`, `daemon_running: false`).

### Failures found and fixed during verification (not hidden)

- The first audit-log run redacted its own timestamps
  (`[2026-11-29T…]`), the `error:POLICY_DENIED` outcome, and
  approval ids as "password-like". Fixed: `redact_text` skips the
  timestamp token and `error:CODE` tokens, and `ap-…` ids are
  exempt from the token/password rules (they are single-use
  identifiers, printed to the caller anyway). Regression test
  `redact_text_keeps_audit_structure` added.
- The audit log also printed `tier=low` twice (once as the detail,
  once as the field). Fixed: the "allowed" decision carries no
  detail now.
- The task report redacted the window id `w-fixture-1` as
  password-like. Fixed: the password rule now requires an
  uppercase letter or a stronger symbol than `-`/`_`, so
  hyphenated identifiers are not secrets. Regression values
  (`w-fixture-1`, `run-1-2-3`, `my-app-2`) added to the innocent
  list.
- The MCP `dry_run` flag swallowed the following ref positional
  (`parse_args` treats `--flag value` as a pair). Fixed: MCP
  emits positionals before flags. The same hazard does not affect
  the CLI, where `--dry-run` is a global flag parsed before the
  command.
- One live-demo mistake, recorded honestly: the first dry-run
  check reused a home where Submit had already been clicked, so
  `activated` read `True` after the dry-run. That was my
  procedure, not a code bug; the check was redone in a fresh home
  where dry-run left `activated: False` and the real click set it
  to `True`.

### What is NOT done / not verified

- macOS / Windows live: no rigs exist here. The policy engine,
  approvals, redaction, audit, and dry-run are platform-neutral
  code paths exercised only against the mock adapter and the
  headless Linux adapter on this VM.
- Real AT-SPI on Linux: still not implemented; the real adapter
  still fails closed with `PERM_DENIED` (no D-Bus bus). Policy
  checks against real apps (not the fixture) are unverified.
- The interactive prompt was verified live once via a pty
  (`y` → approve once). The `s` (session) and `a` (always)
  prompt answers are covered by unit tests (approver functions)
  and by the session/always engine tests, not by a live pty run
  each.
- Approval expiry (5 min TTL) and approval-id guessing resistance
  are by construction (random-ish base36 ids, single-use); no
  adversarial test was run.
- Replay (Phase 6) does not exist yet; the shared choke point it
  must use is `core::policy::authorize` via `dispatch::dispatch`.
- Remote mode (Phase 5) does not exist yet; the host-side policy
  enforcement point will be the same `authorize`.
- File-size aim (≤400 lines): `crates/core/src/dispatch.rs`
  (~1150 lines with tests), `crates/daemon/src/server.rs`
  (~830), `crates/daemon/src/task.rs` (~900 with tests),
  `crates/core/src/mock.rs` (490), `crates/core/src/error.rs`
  (410) remain over the aim; the new policy crate files are all
  under it except `engine.rs` (431 lines). A split/cleanup pass is
  still owed.

## Phase 4 — Vision + smart snapshots (2026-11-29, done by subagent)

Workspace `Cargo.toml`: added `crates/vision` as a member. No new
external dependencies (vision uses only `serde`/`serde_json`, already
in the cache); nothing installed outside home. No publishing. The
61-command surface is unchanged: vision is `snapshot --vision` /
`find --vision` flags, plus `--since`, `--depth`, `--region`,
`--role`, `--min-confidence` flags on the existing commands.

### What was built

- `crates/vision` (new, leaf crate — it depends on no other Luna
  crate, so core can use it without a dependency cycle):
  - `types.rs` — `VisionElement` (text, guessed role, pixel bounds,
    confidence, region, adapter source), the `Grounding` trait
    (screenshot bytes in, labelled elements out), `VisionConfig`
    (min confidence default 0.7, headed threshold 0.9, env override
    `LUNA_DESKTOP_VISION_MIN_CONFIDENCE`), uniqueness counting /
    capture proof for vision elements.
  - `tesseract.rs` — `TesseractGrounding`: shells out to the
    `tesseract` binary (`--psm 11 tsv`, word rows, confidence
    0–100 scaled to 0.0–1.0) when present; when absent it fails
    closed with a clear error and returns no elements. It never
    fabricates OCR output.
  - `fixture.rs` — `FixtureGrounding`: deterministic labelled
    elements from a JSON file, re-read on every call (a changed
    fixture is a changed screen). Explicitly NOT OCR and labelled
    as such in the code, the fixture, and the docs.
  - `lib.rs` — `grounding_for_env()`: the fixture adapter when
    `LUNA_DESKTOP_VISION_FIXTURE` is set, else tesseract.
- Vision refs (N3): a distinct kind in the same envelope,
  `@<snapshot_id>:v<N>`, `"source": "vision"`, with a confidence
  score (`crates/core/src/refs.rs`: `RefKind`, `parse_ref` accepts
  `:v<N>`, `SavedRef` gained `kind`/`source`/`confidence` with
  defaults so old refmaps still load, `from_vision` /
  `render()`). Vision refs follow the same rules as tree refs:
  uniqueness proved as far as possible (two identical labels →
  `AMBIGUOUS_TARGET`), verify after acting by re-grounding, never
  mixed with tree identity silently. `snapshot --vision` and
  `find --vision` return them; `get`/`is`/dry-run work on them.
  Vision actions (`crates/core/src/vision_ops.rs`,
  `pipeline.rs`): re-ground to resolve (0 matches → `STALE_REF`,
  ≥2 → `AMBIGUOUS_TARGET`), refuse below the confidence threshold
  with `ACTION_FAILED` + `low_confidence` (not retryable), require
  `--headed` below 0.9 confidence, act through the backing tree
  element when one exists (name + overlapping bounds) or by
  coordinates for a vision-only element (headed only), then verify
  by re-grounding + re-reading the tree postcondition (same rules
  as the tree pipeline). All vision actions go through the same
  policy choke point (`core::policy::authorize`) as tree actions —
  a denied app gives `POLICY_DENIED` for vision snapshot and
  vision click alike (tested).
- Smart snapshots (E5, `crates/core/src/smart.rs`,
  `observe.rs`, `state.rs`):
  - Diffs: full snapshots are stored as
    `<root>/snapshots/<id>/snapshot.json` alongside the refmap;
    `snapshot --since <id>` returns only the added/changed
    elements (with a `diff` of added/removed/changed, including
    before/after per changed field) and errors `INVALID_ARGS`
    when the two snapshots are of different apps.
  - Semantic grouping: `groups` field on every snapshot (tree
    snapshots grouped by window/dialog/toolbar/form/group;
    vision snapshots grouped by the region each element
    reported), listing each group's refs.
  - Cross-window search: `find` searches every window of the
    app (every app when `--app` is omitted) in one call, with the
    identity proof (`Unique`/`Twins`/`Unproven`) and window/app
    per result, and stores the refs so results are actionable.
  - Token budgets: `--depth`, `--region x,y,w,h`, `--role`
    filters; a filtered snapshot honestly reports
    `complete: false, truncated: true`. Default snapshot output
    is backwards-compatible (all previous fields unchanged;
    `groups` and `tree_health` are new fields).
- Tree health (N9, `smart::tree_health`): every snapshot and
  `status` report per-window health — `ok`, `empty_tree`, or
  `broken_tree` — naming the likely cause (custom-drawn controls
  / canvas / game / WebGL UI / remote window / missing labels)
  and suggesting `snapshot --vision` or a headed path.
  `status` also reports vision availability (tesseract
  present/absent, fixture path, thresholds).
- Trace metrics + diff viewer (E7): `AppMetrics` gained vision
  counters (actions, verified, low-confidence refusals, mean
  confidence of actions that ran — refusals do not join the
  average); `trace show` surfaces them per app; the daemon
  records vision actions from envelopes, and stateless CLI
  vision actions persist them into the metrics summary, so
  `trace show` reports them without a daemon. `trace export`
  now includes a snapshot-diff view (before/after between the
  two most recent stored snapshots, redacted; an honest note
  when fewer than two snapshots exist).
- Mock adapter: `LUNA_DESKTOP_MOCK_FIXTURE=<path>` loads a
  fixture-app file instead of the default (the no-tree fixture),
  `LUNA_DESKTOP_MOCK_EXTRA_WINDOW=1` loads the two-window
  fixture. `skills/desktop.md` and the CLI `--help` document the
  vision flags, the thresholds, diffs, grouping, and health.
- Fixtures: `fixtures/vision-fixture.json` (Submit 0.95, Name
  0.82, Subscribe 0.91, Cancel 0.45, all in region "Form"),
  `fixtures/no-tree-app.json` (CanvasApp, one window, empty
  tree), `fixtures/fixture-app-two-windows.json` (FixtureApp
  Main + Settings windows).

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **125 passed, 0 failed**
  (was 97): core 30 (+7 smart/vision), vision crate 6 (new),
  daemon 14, policy 29, conformance 5, daemon integration 3,
  parity 3, policy integration 10, linux 3, macos 2, windows 5,
  vision e2e 15 (new, `tests/vision.rs`).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean. Fixes on the way, not hidden: `needless_borrow` on
  three `ref_kind_matches` call sites and
  `field_reassign_with_default` in `Metrics::from_summary`.
- `cargo fmt --all -- --check` — clean.
- `cargo build --profile release-ffi -p luna-desktop-ffi --offline`
  — ok (`target/release-ffi/libluna_desktop_ffi.so` rebuilt).
- Live demo, scratch homes, `LUNA_DESKTOP_MOCK=1`,
  `LUNA_DESKTOP_VISION_FIXTURE=$PWD/fixtures/vision-fixture.json`
  (home `/tmp/luna-p4-demo`):
  - `version` → `luna-desktop 0.1.0`; `status` →
    `accessibility: denied`, `dbus: absent`, `mock: true`,
    `tree_health: [{status: ok, addressable: 3, elements: 5}]`,
    `vision: {tesseract: absent, min_confidence: 0.7,
    headed_threshold: 0.9}`.
  - `snapshot --app FixtureApp --vision` → snapshot
    `s1da1qaga7yq4j`, `refs: 4`, `source: vision`,
    `@…:v1 Submit button conf 0.95 Unique`,
    `@…:v2 Name textField conf 0.82 Unique`,
    `@…:v3 Subscribe checkBox conf 0.91 Unique`,
    `@…:v4 Cancel button conf 0.45 Unique`,
    `groups: [('Form', 4)]`.
  - `click @s1da1qaga7yq4j:v1` → `delivered_verified`,
    `source: vision`, exit 0.
  - `click @…:v4` → `ACTION_FAILED`, "confidence 0.45 is below
    the threshold 0.70 (low_confidence)", exit 1; Submit stayed
    un-activated in the tree check afterwards (verified in the
    e2e test).
  - `click @…:v2` headless → `ACTION_FAILED`, "needs --headed
    confirmation: confidence 0.82 is below the headed threshold
    0.90", exit 1; `--headed click @…:v2` →
    `delivered_verified`, exit 0.
  - `find --vision --text Submit` → count 1, ref `@…:v1`,
    proof `Unique`, source `vision`.
  - Mock tree flow still works: `snapshot --app FixtureApp` →
    `refs: 3`, groups `[('FixtureApp — Main', 3)]`.
  - Diff demo (home `/tmp/luna-p4-diff`): snapshot, click
    Submit, `type` "Tillie" into Name, then
    `snapshot --since <id>` → `changed_count: 2`
    (Submit `activated` false→true, Name `value` ""→"Tillie"),
    `added_count: 0`, returned windows contain only Submit and
    Name.
  - Cross-window find (home `/tmp/luna-p4-xwin`,
    `LUNA_DESKTOP_MOCK_EXTRA_WINDOW=1`): `find --text Apply` →
    count 1, window `FixtureApp — Settings`, proof `Unique`,
    ref `…:e4`; `find --role button` → count 2, both windows.
  - No-tree fixture (home `/tmp/luna-p4-notree`,
    `LUNA_DESKTOP_MOCK_FIXTURE=fixtures/no-tree-app.json`):
    `snapshot --app CanvasApp` → `refs: 0`,
    `tree_health: [{status: empty_tree, addressable: 0,
    cause: "the window returned an empty accessibility tree —
    likely custom-drawn controls, a canvas / game / WebGL UI, or
    a remote-desktop window", suggestion: "Use
    \`snapshot --vision\` for a vision fallback; …"}]`;
    `status` reports the same health entry.
  - Tesseract absent, honestly: `which tesseract` → not found;
    `snapshot --vision` with no fixture env →
    `PLATFORM_NOT_SUPPORTED`, "tesseract is not installed on
    this host, so local OCR is unavailable; install tesseract,
    or set LUNA_DESKTOP_VISION_FIXTURE to a labelled fixture
    file for testing", exit 1. Tesseract was NOT installed.
  - Vision metrics (fresh home `/tmp/luna-p4-metrics`, after a
    0.95 click, a 0.45 refusal, and a headed 0.82 click):
    `trace show` → `vision: {actions: 2, verified: 2,
    verification_rate: 1.0, low_confidence_refusals: 1,
    avg_confidence: 0.885}`.
  - Trace export: `trace export` in the diff home →
    `export.html` containing the "Snapshot diff" section and the
    changed element "Submit".
  - One fix made during verification, not hidden: the first
    metrics run averaged refusals into `avg_confidence`
    (0.74 for 0.95 + 0.82 + 0.45); the average now covers only
    vision actions that ran (0.885), and the
    `vision_confidence_buckets` helper was renamed to
    `vision_confidence_summary` because it never returned
    buckets. Tests still pass (125/125) after the fix.

### What is NOT done / not verified

- Real OCR: tesseract is not installed on this VM and was not
  installed (deliberately — no installs outside home, and the
  task made it optional). The tesseract adapter's TSV parsing
  is unit-tested, but no real OCR run happened here; the
  `tesseract` code path live is only the absent-binary failure.
  A local OCR binary under home was not built.
- Real desktop / AT-SPI: still not implemented; the real Linux
  adapter still fails closed with `PERM_DENIED` (no D-Bus bus).
  Vision on a real desktop (screenshot capture, OCR over a real
  screenshot, vision-only coordinate clicks) is unverified.
- macOS / Windows live: no rigs exist here. The vision code is
  platform-neutral and exercised only against the mock adapter
  and the fixture adapter on this VM.
- The vision confidence distribution is reported as an average
  plus a below-threshold count, not per-bucket histograms (the
  summary does not persist buckets).
- `snapshot --vision` on the real (non-mock) adapter fails at
  the tree read (`PERM_DENIED`) before grounding on this VM,
  because there is no desktop to screenshot; on a real desktop
  the screenshot path would be reached.
- File-size aim (≤400 lines): `crates/core/src/dispatch.rs`,
  `crates/daemon/src/server.rs`, `crates/daemon/src/task.rs`,
  `crates/core/src/mock.rs`, `crates/core/src/error.rs` remain
  over the aim from earlier phases; the new Phase 4 files are
  also over it: `crates/core/src/smart.rs` (563 lines),
  `crates/core/src/vision_ops.rs` (463), and
  `crates/core/src/observe.rs` (459 after the snapshot/find
  rewrite). A split/cleanup pass is still owed.
- The plan's Phase 4 exit criterion mentions defined no-tree
  tasks (canvas editor, game UI, remote-desktop window)
  completing via vision refs with verification: the no-tree
  fixture task completes here only in the mock + fixture sense
  (a vision click on the empty-tree CanvasApp fixture was not
  run end to end, because the fixture has no labelled elements
  for CanvasApp). Real no-tree tasks remain unverified.

## Phase 5 — Ecosystem: MCP v2, SDKs, remote, sandbox, leases (2026-11-29, done by subagent)

Workspace `Cargo.toml`: added `crates/remote` as a member and four
new workspace dependencies, all fetched from crates.io (the VM's
cargo registry is reachable): `tungstenite 0.26`, `rustls 0.23`
(ring), `rcgen 0.14`, `rustls-pemfile 2`. No installs outside home.
No publishing. No remote desktop was contacted.

### What was built

- MCP v2 (E3, `src/mcp_v2.rs`, 567 lines): `luna-desktop mcp --v2`
  (also `mcp-v2`). In-process server over stdio — one adapter for
  the server's lifetime, no child process per call. Same 75 tool
  names as v1, with additive fields in the schemas (`timeout_ms`,
  `session`, `secret_value`, `approval_id`, `dry_run`). Streaming
  progress (`notifications/progress`, token from
  `_meta.progressToken` else the request id). Per-call timeout
  (default 30,000 ms, clamped 100–120,000 ms) on a worker thread.
  Cancellation via `notifications/cancelled` (a cancelled call gets
  no response). Real sessions: `desktop_session_start` — and any
  call carrying a `session` argument — activates the session for
  later calls (verified: the next call's trace lands in the started
  session's directory). Safe secrets: `secret_value` (or
  `value: {"secret": ...}`) for `type` / `set-value` /
  `clipboard-set` travels in memory only, is passed to dispatch as
  the `--value` flag, is scrubbed from the reply text, and is never
  written to a trace (the v2 trace event records command + outcome
  only, no argument values at all). MCP v1 (`luna-desktop mcp`) is
  untouched and still lists 75 tools.
- Python SDK (`sdks/python/`, stdlib only): `DaemonClient` over the
  daemon Unix socket and `McpV2Client` over MCP v2 stdio, with
  `LunaDesktopError` carrying the CLI's code, disposition, details,
  and `approval_id` / `retryable` helpers. Session handling
  (`start_session` activates), snapshot/click/type/wait/get
  helpers, and an `approve` callback that re-sends a denied call
  once with the approval id. README, `examples/basic.py` (real
  daemon binary + mock adapter in a throwaway home), and 9
  `unittest` tests (mock daemon server + real-binary MCP v2 tests,
  skipped when the binary is absent).
- TypeScript SDK (`sdks/typescript/`, no runtime dependencies):
  same surface, typed (`Envelope`, `Ref`, `Snapshot`,
  `LunaDesktopError` with `approvalId` / `retryable`). Built with
  TypeScript 5.9.3 + `@types/node` (devDependencies, installed
  under `sdks/typescript/node_modules`, not committed). README,
  `examples/basic.mjs`, and 8 `node:test` tests (Node's built-in
  runner — no test framework installed; `node --test dist/tests/`
  as a directory argument misbehaves on this Node, so the script
  runs `node --test dist/tests/*.test.js`). `dist/` is build output
  and is not committed.
- Remote mode, basic tier (N5, `crates/remote/` + `src/remote_cli.rs`):
  real encrypted WebSocket (WSS), not a claim — tungstenite over
  rustls, verified by a plain-TCP probe that receives a TLS alert
  instead of an HTTP 101. Host: `luna-desktop remote serve
  [--port N]` binds 127.0.0.1 only, generates a self-signed cert
  (rcgen, `localhost` + `127.0.0.1`) under `<root>/remote/` on first
  run (cert.pem/key.pem, 0600), writes the user-visible active
  indicator `<root>/remote/active.json` (pid, url, started_at) plus
  a `remote.log` line per connection, and dispatches every request
  through the same `core::dispatch` choke point — delegating to the
  local daemon when it is running, else statelessly with a fresh
  policy engine per request. `status` reports `remote_active`.
  Client: `luna-desktop remote connect <wss://host:port> <command>
  [args...]`; plain `ws://` URLs are refused, and the host
  certificate must be trusted explicitly (`--trust-cert <path>`,
  or the cert in the same state root for localhost) — no
  trust-on-first-use, no insecure fallback. Host-side stop:
  `luna-desktop remote stop` kills the host pid and clears the
  indicator. Live screen relay is NOT in this phase (Phase 6/1.x).
- Cross-platform sandbox, basic tier (N1, `crates/core/src/sandbox.rs`
  + `groups.rs` rewrite of `cmd_sandbox`): `sandbox install`
  reports honest per-provider capabilities
  (`linux-namespace`, `windows-sandbox`, `macos-vm`, `mock`) with
  `network_isolated` / `filesystem_isolated` flags;
  `create [--provider ...] [--network isolated|shared]`,
  `start|stop|exec|destroy|rm|reset|show|status|list`. Linux tier
  runs `unshare --user --map-root-user --mount --pid --fork --net`
  with a fresh tmpfs over `$HOME` and `/tmp` inside the namespace
  (guest sees itself as uid 0, only `lo` exists, no host interface;
  the host filesystem outside those mounts is still visible — no
  chroot in this tier — and the UTS namespace is not changed; the
  isolation string says exactly that). `reset` wipes the sandbox
  directory in one command. `exec` is high-risk and needs approval
  (same choke point). Windows Sandbox: a `.wsb` config generator
  plus capability reporting (cannot run here); macOS VM provider:
  capability reporting only (cannot run here). The `mock` provider
  keeps the Phase 1 host-shell passthrough, labelled as not
  isolation. `sandbox exec` refuses a non-running sandbox.
- Multi-agent leases (N8, `crates/core/src/leases.rs` + `src/lease_cli.rs`):
  `lease acquire|release|list|show` (a special command like
  `daemon`/`task`, not a 62nd desktop command — the 61-command list
  and 75 MCP tools are unchanged). Leases name a window by title,
  live in `<root>/leases.json`, TTL default 300 s. Dispatch enforces
  them: a ref action from a named agent (`--agent-id` /
  `LUNA_DESKTOP_AGENT_ID`, now threaded into `Context` on the CLI
  and through the daemon request) against a window leased by another
  agent is refused with `ACTION_FAILED`, `lease_conflict: true`,
  and the holder named in the error details. Agents without an id
  are never lease-checked.
- Shared redacted event stream (N8, `crates/core/src/events.rs`):
  the daemon appends one redacted event per dispatch to
  `<root>/events.jsonl` (command, agent, session, outcome,
  delivery — never argument values; capped at 10,000 lines).
  Readable via `luna-desktop daemon events [--limit N]`.
- Secret-leak fix found during verification (pre-existing, Phase 1/3):
  the mock adapter persisted typed values raw in `mock-tree.json`
  (and clipboard text raw in `mock-clipboard.txt`), so a secret
  typed via any surface ended up in cleartext on disk. The mock
  adapter now redacts secret-shaped values when persisting the
  tree and the clipboard (in-memory verification still sees the
  real value). One Phase 3 test changed for the honest consequence:
  `secret_shaped_values_are_redacted_under_innocent_keys` no longer
  expects `--redact off` to recover the raw secret from disk — it
  now asserts the secret appears nowhere on disk, including the
  mock state file. Nothing else in that test changed.
- `skills/desktop.md` documents MCP v2, the SDKs, remote, sandbox,
  and leases; `README.md` status is Phase 5.

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace` — ok. The WSS stack was probed first
  in `/tmp/cargoprobe` (tungstenite 0.26 + rustls 0.23 ring + rcgen
  0.14 + rustls-pemfile 2): a self-signed WSS roundtrip printed
  `WSS_ROUNDTRIP_OK echo:hello-wss` before it was wired in.
- `cargo test --workspace --offline` — **140 passed, 0 failed**
  (was 125): core 37 (+7 leases/events/sandbox), remote 1 (new),
  daemon 14, policy 29, vision 6, conformance 5, daemon
  integration 3, parity 3, policy integration 10, linux 3, macos
  2, windows 5, vision e2e 15, MCP v2 4 (new, `tests/mcp_v2.rs`),
  Phase 5 3 (new, `tests/phase5.rs`).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean. Fixes on the way, not hidden: two `collapsible_if`
  lints (events, mcp_v2), `unnecessary_lazy_evaluations` in the
  sandbox network default, `match_result_ok` in remote_cli.
- `cargo fmt --all -- --check` — clean (after `cargo fmt --all`).
- `cargo build --profile release-ffi -p luna-desktop-ffi --offline`
  — ok.
- MCP v2 live (scratch homes, `LUNA_DESKTOP_MOCK=1`):
  - `tools/list` → 75 tools, first `desktop_snapshot`, last
    `desktop_skills_search`; `desktop_status` → ok, with progress
    0 and 100 notifications around it.
  - `desktop_session_start` (`mcp2-smoke`) then a bare
    `desktop_snapshot` → ok, and the trace landed in
    `sessions/mcp2-smoke/trace/` — the session was inherited.
  - Slow call: `desktop_wait` with `wait_for_gone` on a present
    element (10 s wait) and `timeout_ms: 600` → progress events
    0,10,…,90, then `TIMEOUT` ("exceeded the per-call timeout of
    600 ms") in under 5 s, `isError: true`.
  - Secret: `desktop_type` with `secret_value: "sk-live-…"` →
    `delivered_verified`; a byte-level scan of the whole state
    root found the secret in **no** file (traces, audit log,
    mock-tree.json all clean).
- MCP v1 still works: piped initialize + tools/list + tools/call
  `desktop_status` into `luna-desktop mcp` → 75 tools,
  `desktop_status ok: True`.
- Remote live (scratch home `/tmp/luna-p5-final-remote`,
  `LUNA_DESKTOP_MOCK=1`): `remote serve --port 0` → host on
  `wss://127.0.0.1:45485`, cert/key generated under
  `remote/`; `status` → `remote_active: true`; `remote connect
  <url> snapshot --app FixtureApp` → ok, app `FixtureApp`; a
  plain-TCP probe received TLS alert bytes (`\x15\x03\x03…`),
  not an HTTP 101 — TLS is enforced. With FixtureApp denied in
  `policy.toml`, the same remote snapshot → `POLICY_DENIED`
  (host-side policy enforced). `remote stop` → `stopped: true`,
  active indicator gone. The remote integration test
  (`tests/phase5.rs`) covers the same flow.
- Sandbox live (scratch home, `LUNA_DESKTOP_MOCK=1`):
  `sandbox install` → `linux-namespace` available, network
  isolated, `default_provider: linux-namespace`; Windows Sandbox
  and macOS VM both `available: false` with reasons.
  `sandbox create` → `sb-…`, provider `linux-namespace`,
  network `isolated`. `sandbox exec` without approval →
  `POLICY_DENIED` with an approval id; with it → stdout `0`
  (guest uid), `/proc/net/dev` shows only `lo:`, no `eth0`.
  A file written in the sandbox was `GONE` after `sandbox reset`.
  `sandbox status` reports the provider + capabilities; `sandbox
  rm` → count 0.
- Leases live: agent A acquired `FixtureApp — Main`; agent B's
  click → `ACTION_FAILED`, `lease_conflict: true`,
  `lease_holder: agent-a`; agent A's click →
  `delivered_verified`; after release, agent B's click →
  `delivered_verified`.
- Daemon events live: after agent-a snapshot and agent-b click via
  the daemon, `daemon events --limit 5` → 3 events with the agent
  ids and outcomes, no argument values.
- Python SDK: `python3 -m unittest discover -s sdks/python/tests`
  → **9 passed, 0 failed** (mock-daemon unit tests + real-binary
  MCP v2 tests). `python3 sdks/python/examples/basic.py` → daemon
  started, snapshot, click `delivered_verified`, type `Tillie`,
  get → `Tillie`, expected `SNAPSHOT_NOT_FOUND` error,
  daemon stopped.
- TypeScript SDK: `npm test` → **8 passed, 0 failed** (mock-daemon
  unit tests + real-binary MCP v2 tests, Node built-in runner).
  `npm run example` → same flow as the Python example, ending
  `daemon stop: {"stopped":true}`.
- `version` → `luna-desktop 0.1.0`; `status` →
  `accessibility: denied`, `dbus: absent`, `daemon_running: false`,
  `remote_active: false`; mock snapshot → click →
  `delivered_verified` still works.

### Failures found and fixed during verification (not hidden)

- MCP v2 first passed the secret as the *first* positional, so
  `type` failed with `INVALID_ARGS` ("ref must start with '@'").
  Fixed: secrets (and plain values) travel as the `--value` flag,
  which is how the pipeline reads them; the ref stays positional 0.
- The secret then appeared in cleartext in `mock-tree.json` (see
  the leak fix above). Fixed at the persist path, not by hiding
  the test: the mock adapter redacts secret-shaped values on
  write, and the Phase 3 test now asserts the secret is absent
  from disk.
- The first clippy run flagged 3 lints in new code (listed above);
  fixed with real code changes, not allows.
- Python SDK: the example and the MCP tests first located the
  binary at `sdks/target/debug/luna-desktop` (wrong `parents[N]`);
  fixed to the repo root. The mock-daemon test handler first
  called scripted replies with no argument; fixed to pass the
  request. The stale-ref test first expected `STALE_REF` for
  `@stale:e1`; the real answer is `SNAPSHOT_NOT_FOUND` (no such
  snapshot), which the test now accepts.
- TypeScript SDK: `@types/node` was missing (installed as a
  devDependency); `node --test dist/tests/` as a directory argument
  fails on this Node, so the script uses the file glob; the example
  first imported `dist/index.js` but tsc emits `dist/src/index.js`
  (fixed in the example and in `package.json` main/types).

### What is NOT done / not verified

- macOS / Windows live: no rigs exist here. Windows Sandbox
  (`.wsb` generation) and the macOS VM provider are code +
  capability reporting only; no Windows/macOS sandbox was ever
  run. The Windows/macOS daemon transports and adapters are
  unchanged from Phase 2 (untested here).
- Real AT-SPI on Linux: still not implemented; the real adapter
  still fails closed with `PERM_DENIED` (no D-Bus bus). Remote,
  sandbox, leases, and MCP v2 were exercised only against the mock
  adapter on this VM.
- Live screen relay: NOT built (Phase 6/1.x). Remote mode is
  request/response over WSS only; there is no screen stream and no
  host-side take-over UI beyond the active indicator + stop.
- Remote host binding is loopback-only by design in this phase;
  driving a desktop on another machine needs the host reachable
  from that machine (a later phase) — the cert-trust step is
  documented in `skills/desktop.md` and the README.
- MCP v2 timeout semantics: a timed-out call returns `TIMEOUT` to
  the client, but the worker thread keeps running detached and the
  underlying action may still complete. Cancellation drops the
  response; it cannot interrupt a dispatch already in progress.
- MCP v2 `daemon_mode: true` is set for its dispatch context (so
  held input works in-process); the v2 server does not yet wire
  `--agent-id` into calls (leases are enforced for CLI/daemon
  callers; MCP v2 callers pass no agent id today).
- E8 (clipboard image/file support, notification subscription
  beyond the daemon's existing `subscribe`, cursor-overlay
  "explain" label) is not part of this phase's exit criteria: the
  daemon `subscribe` from Phase 2 is the subscription mode, and
  clipboard stays text-only. Recorded as a gap, not claimed.
- The plan's Phase 5 exit criterion (an agent on Linux driving a
  Windows desktop over remote, host watching and stopping it) is
  not met here: there is no Windows rig, and no screen relay. The
  pieces verified are the WSS transport, host policy, active
  indicator, and host stop — against the mock adapter on Linux.
- File-size aim (≤400 lines): `src/mcp_v2.rs` (567 lines) joins
  the over-aim list with `crates/core/src/dispatch.rs`,
  `crates/daemon/src/server.rs`, `crates/daemon/src/task.rs`,
  `crates/core/src/mock.rs`, `crates/core/src/error.rs`,
  `crates/core/src/smart.rs`, `crates/core/src/vision_ops.rs`,
  `crates/core/src/observe.rs`. A split/cleanup pass is still owed.
- The shared event stream's observation outcome reads
  `delivery: "ok"` (observations have no delivery); cosmetic, not
  a correctness issue.

## Phase 6 — Productise and release 1.0 (2026-11-29, done by subagent)

Version 1.0.0 (was 0.1.0: workspace `Cargo.toml`, all path
dependencies, `LUNA_VERSION` in `crates/core/src/error.rs`,
CLI `--help`, Python + TypeScript SDKs). No installs outside
home. No publishing, no signing key generated at all.

### What was built

- Recorder / replay / dry-run (N4, `crates/core/src/record.rs`,
  `src/phase6_cli.rs`): `record start|stop|list|show` records a
  session into an editable JSON script under
  `<state root>/recordings/<name>.json`. The hook lives in the
  central dispatch (`dispatch::dispatch`, after a successful
  command), so CLI, MCP, FFI, daemon, batch, and the task loop
  all record the same way. Actions are stored by stable identity
  (role / name / description / window / app — never by snapshot
  ref), plus `snapshot` steps (with app, and `vision: true` when
  applicable), `verify` steps with expected element fields, and
  `wait` steps (the task loop records its waits directly, since
  it sleeps instead of dispatching `wait`). Secret-shaped typed
  values are never stored (`value_redacted: true` instead).
  `replay <script|name> [--dry-run]` runs the script through
  the built-in task loop — the same policy choke point
  (`core::policy::authorize`) and the same ref-action pipeline
  as every other surface, with a replay guard so a replay is
  never recorded itself. The report gives pass/fail per step.
  The task loop gained: a `vision` flag on snapshot steps,
  app/window-aware identity resolution (`ref_for_identity`
  passes `--app` and matches the window), a dry-run verify
  mode (resolving the ref is the check; it reports what it
  would verify instead of failing on a postcondition that
  never happened), and identity errors that name the missing
  role/name/description. The sample task is recorded as
  `fixtures/recorded-sample-task.json`.
- App skills generation (N7, `crates/core/src/app_skills.rs`):
  `skills generate --app <App> [--version <v>]` snapshots the
  app and writes a markdown skill (main flows, one per window;
  stable element descriptions; known dialogs; shortcuts —
  honestly "none observed", the tree does not report them),
  stored versioned under `<state root>/skills/<app>/<version>.md`
  plus a `latest.md` copy. Every generated skill states "A
  skill never bypasses policy or identity proof; it only
  guides observation." The `generate` leaf is CLI-only and
  deliberately not added to the MCP group leaves, so the
  75-tool surface is unchanged. `skills list` now also lists
  generated app skills.
- Doctor (N10, `crates/core/src/doctor.rs`): `luna-desktop
  doctor` checks state root, accessibility, display, D-Bus
  bus, AT-SPI availability, sandbox readiness (`unshare` on
  Linux), daemon status, policy file validity (parses TOML,
  version 1), remote certificate presence, and vision adapter
  availability (tesseract / fixture) — each ok/warn/fail with
  a suggested fix. On this headless VM it honestly reports
  overall `fail`.
- Docs: `docs/USAGE.md` (full loop + examples),
  `docs/MIGRATION.md` (agent-desktop → Luna Desktop: 61
  commands with identical names, envelope 2.6/2.7 vs 1.0,
  binary `agent-desktop` vs `luna-desktop`, state root
  `~/.agent-desktop` vs `~/.luna-desktop`, FFI `ad_*`/ABI 7
  vs `ld_*`/ABI 1, identical 75 MCP tool names, policy
  prompts as the only new visible behaviour, pre-approval in
  `policy.toml`), `docs/ROADMAP.md` (real phase outcomes),
  `docs/RELEASE.md` (release checklist), `docs/PARITY.md`
  updated for Phases 3–6 (including the sandbox row: the
  Linux namespace tier is now honestly `supported
  (namespace tier); mock verified`, with the code table in
  `crates/core/src/parity.rs` updated in sync), `README.md`
  status 1.0-ready with honest caveats, `skills/desktop.md`
  Phase 6 section.
- Release 1.0 (local, NOT published): `cargo build --release
  -p luna-desktop` and `cargo build --profile release-ffi
  -p luna-desktop-ffi`, asserted asset list + SHA-256
  checksums in `release/checksums.txt` (verified with
  `sha256sum -c`), smoke runs on every built binary (see
  below and `docs/RELEASE.md`).
- Cleanup pass (mechanical moves only, no behaviour change):
  `dispatch.rs` 1249 → 331 (extracted `args.rs`,
  `dryrun.rs`, `host.rs`, `dispatch_cmds.rs`; test module
  moved to `tests/dispatch_policy.rs`), `server.rs` 892 →
  495 (extracted `server_cmds.rs`, `server_conn.rs`;
  `DaemonServer` fields and `persist`/`persist_metrics`
  became `pub(crate)` so the moved impl block can use them),
  `task.rs` 903 → 506 (extracted `task_types.rs`; tests
  moved to `crates/daemon/tests/task_unit.rs`), `main.rs`
  862 → 568 (extracted `src/daemon_cli.rs`),
  `groups.rs` 574 → 291 (extracted `groups_sandbox.rs`).
  `cargo fmt` clean; all tests green after every split.

### Verification — actual commands and results

All run 2026-11-29 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`.

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **147 passed, 0 failed**
  (was 140): core 31, daemon lib 9, policy 29, vision 6,
  conformance 5, daemon integration 3, parity 3, policy
  integration 10, linux 3, macos 2, windows 5, remote 1,
  vision e2e 15, MCP v2 4, Phase 5 3, FFI 3, Phase 6 7
  (new, `tests/phase6.rs`), task-unit 5 (moved from
  `task.rs`, same tests), dispatch-policy 6 (moved from
  `dispatch.rs`, same tests).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean.
- `cargo fmt --all -- --check` — clean.
- `cargo build --profile release-ffi -p luna-desktop-ffi --offline`
  — ok.
- Python SDK: `python3 -m unittest discover -s sdks/python/tests`
  → 9 passed. TypeScript SDK: `npm test` → 8 passed.
- Recorder live (home `/tmp/luna-p6-smoke`,
  `LUNA_DESKTOP_MOCK=1`): `record start --name smoke --app
  FixtureApp` → active; snapshot, click Submit, type "Tillie",
  check Subscribe, `get` Name → recorded script with 6 steps
  (2 snapshots — two were taken — click/type/check by identity,
  one verify with `expect` including `value: "Tillie"`).
  `record stop` → `recordings/smoke.json`, steps 6.
- Replay live: fresh home `/tmp/luna-p6-replay` → `replay
  smoke` → ok, all 6 steps pass. Same home (already-acted-on
  tree) → replay fails honestly at step 5:
  `verification failed: value: expected "Tillie", got
  "TillieTillie"`, exit 1.
- Sample task live: `record start --name sample-task`, `task
  run --steps fixtures/sample-task.json` → task ok, 7 steps;
  `record stop` → 7 steps (snapshot, click, type, check, two
  verifies, wait 50 ms); saved as
  `fixtures/recorded-sample-task.json`. Replay in a fresh home
  → ok, 7/7 steps pass. `replay --dry-run` → ok,
  `dry_run: true`.
- Regression live (test `tests/phase6.rs`, fixture
  `fixtures/fixture-app-no-subscribe.json` — FixtureApp
  without the Subscribe checkbox): replay stops at step 3
  (the check) with `ELEMENT_NOT_FOUND`, "no element matches
  the identity (role='checkBox', name='Subscribe', ...)".
- Policy live (test): FixtureApp denied in `policy.toml` →
  replay fails at step 0 with `POLICY_DENIED` — replay is
  not a side door.
- Skills live (home `/tmp/luna-p6-replay`): `skills generate
  --app FixtureApp --version 1.0` → ok, 3 elements, 1 window,
  `skills/FixtureApp/1.0.md` + `latest.md`, text contains the
  Submit/Subscribe elements, the policy sentence, and the
  honest "No keyboard shortcuts were observed" note.
- Doctor live (home `/tmp/luna-p6-replay`, mock): overall
  `fail`, summary `{ok: 4, warn: 3, fail: 3}` — display, D-Bus,
  AT-SPI fail; sandbox ok (`unshare` present); daemon,
  remote cert, vision warn. Non-mock doctor (test) also
  reports accessibility `fail`.
- Release smoke (home `/tmp/luna-p6-rel-smoke`,
  `LUNA_DESKTOP_MOCK=1`, release binaries):
  `--version` → `luna-desktop 1.0.0`; `version` → envelope
  1.0, ABI 1; `status` → accessibility denied, dbus absent;
  `doctor` → overall `fail` (3/4/3); `daemon start` →
  running (pid 21991); `daemon status` → running, no held
  input; `key-down shift` via daemon → ok, held;
  `daemon stop` → stopped; no `luna-desktop-daemon` process
  left running. Mock flow on the release binary: snapshot →
  click → `delivered_verified` → `get` shows
  `activated: true`. FFI C driver (`/tmp/ffi_smoke.c`)
  against `target/release-ffi/libluna_desktop_ffi.so`:
  `ld_init(1)=0`, `ld_init(2)=-1`, `ld_abi_major=1`,
  `version=1.0.0`, `status` envelope ok,
  `ld_snapshot_exact` → `ACTION_NOT_SUPPORTED` ("a C caller
  cannot supply capture proof"), `last_error` matches.
- MCP still 75 tools on both servers (debug binary, mock):
  v1 `tools/list` → 75, first `desktop_snapshot`, last
  `desktop_skills_search`, `desktop_status` ok; v2 same 75.
- Checksums: `sha256sum -c release/checksums.txt` from the
  repo root → all 3 OK (`luna-desktop`
  f1bb24e6b3ca18f6fe82b89b4fc33c4d3375952c47e2b2f23973c6683dff8826,
  `luna-desktop-daemon`
  f921063a6b649f4f4ed8f226a0078aeb15e56c18375a539a9f94fce7a55e0b64,
  `libluna_desktop_ffi.so`
  113db9705fac0a099f07db75e03db662c4f87bfe94087be833bab5a503b2c200).

### Failures found and fixed during verification (not hidden)

- The first dry-run replay test failed at its verify step:
  in dry-run mode the `type` never happens, so the recorded
  `expect: value "Tillie"` could never match (got null after
  50 attempts / 5 s of polling). That was a real semantics
  bug, not a test bug: a dry-run verify now resolves the ref
  (proving the element still exists) and reports what it
  would verify, instead of failing on a postcondition that
  never happened. The same test run also exposed that my
  manual dry-run replay had only passed because the home
  already held the typed value from a real replay — the
  fresh-home test caught it.
- The regression test first asserted the error message named
  "Subscribe"; the real message was the generic "no element
  matches the identity". Fixed in code, not in the test:
  `ref_for_identity` now names the missing role/name/
  description in the error, which makes replay failures
  useful.
- The first `sha256sum -c` run failed: `release/checksums.txt`
  listed bare file names but the assets live in
  `target/release/` and `target/release-ffi/`. Fixed by
  writing repo-root-relative paths into the checksums file;
  `sha256sum -c release/checksums.txt` now passes from the
  repo root.
- Two split-script mistakes, both caught by the compiler, not
  hidden: the dispatch split initially copied `run()` into
  `dispatch_cmds.rs` too (the stdin→host range spans it) and
  missed the `close-app` arm's direct `required_app` call
  and the generic `list_json` signature; the daemon split
  script died on a missing `crates/daemon/tests/` directory
  after already rewriting `task.rs`, so the task tests were
  recovered from `git show HEAD:crates/daemon/src/task.rs`
  (the tests section was unchanged by Phase 6 edits) and the
  server split was re-run separately.
- The Phase 6 test run first reported a bogus "23 passed, 2
  failed" from a bad `awk` summary of `cargo test` output;
  the real counts were re-checked directly (147 passed,
  0 failed).

### What is NOT done / not verified

- macOS / Windows live: no rigs exist here. Recorded flows
  have not been replayed on macOS or Windows; no live
  desktop was used for any Phase 6 work.
- Real AT-SPI on Linux: still not implemented; the real
  adapter still fails closed with `PERM_DENIED` (no D-Bus bus).
- Real OCR: tesseract is not installed on this VM and was not
  installed. Vision was verified only with the labelled
  fixture adapter.
- Remote Windows desktop: no remote desktop was contacted.
  Remote mode is loopback-only request/response with no live
  screen relay; the plan's Phase 5/6 exit criteria that need
  live rigs (a recorded flow replaying green on all three
  OSes; an agent on one OS driving a desktop on another;
  a canvas/no-tree task via vision on a real desktop) are
  not met and are not claimed.
- Signed installers, Scoop / Homebrew / winget coverage,
  verified auto-update with rollback: not built. The doctor
  command is the N10 deliverable in this release; the
  installer half of N10 is 1.x work. No signing key was
  generated (not even test-only).
- No real published release: nothing was published to npm or
  GitHub. Version 1.0.0 marks the code state, not a publication.
- File-size aim (≤400 lines): split where safe this phase —
  `dispatch.rs` 1249 → 331, `server.rs` 892 → 495, `task.rs`
  903 → 506, `main.rs` 862 → 568, `groups.rs` 574 → 291 —
  but still over the aim: `mock.rs` (731), `main.rs` (568),
  `mcp_v2.rs` (567), `smart.rs` (563), `task.rs` (506),
  `server.rs` (495), `vision_ops.rs` (464), `observe.rs`
  (459), `error.rs` (425), `dispatch_cmds.rs` (297, under),
  `server_cmds.rs` (360, under). These were not split
  further: each would need a behaviour-level refactor, not a
  mechanical move, and that risk was not worth taking in the
  release phase. Recorded, not hidden.

## Phase R0 — Luna Relay: decisions + real test desktop (2026-11-30, done by subagent)

First relay phase, per `docs/RELAY_DECISIONS.md` and the Luna Relay
plan (14 pp., Phases R0–R5 to Luna 1.1). R0 only: lock the five
decisions, stand up a real test desktop, add relay checks to doctor
as failing checks first. Nothing streams until R1.

### What was built

- `docs/RELAY_DECISIONS.md` (2026-11-30): all five R0 decisions
  locked with reasons — (a) codec H.264 (libx264 via ffmpeg
  subprocess), MJPEG/JPEG fallback; (b) default link expiry 1 hour,
  renewable during a live session, settable in policy.toml; (c)
  public reachability off by default, per-session host-approved,
  shown in the indicator while on; (d) control grant never bundled
  with a watch link, separate timed host-approved grant; (e)
  recording off unless the host turns it on for the session,
  recordings follow Luna's redaction rules.
- `scripts/test-desktop.sh` (start/stop/status/restart) + `scripts/README.md`:
  real X desktop rig — Xvfb `:0` 1280x720x24 + XFCE under
  dbus-run-session, state in `~/.luna-desktop/test-desktop/`.
  The script lives under home so it survives VM replacements; the
  system packages (Xvfb/XFCE/ffmpeg) do not, and the README says so
  with the reinstall + restore steps.
- Doctor relay checks in `crates/core/src/doctor.rs`:
  `relay_capture`, `relay_encoder`, `relay_viewer`,
  `relay_test_desktop` — following the existing Check pattern,
  honest fail/warn where not built yet. One new integration test in
  `tests/phase6.rs` (`doctor_reports_relay_checks_honestly`).
- No version bump (still 1.0.0; 1.1.0 only at R5). No code copied
  from screen-relay.dev; only the already-installed Xvfb/XFCE/ffmpeg
  system tools were used as a test rig. No public tunnel, no viewer
  link created or shared.

### Verification — actual commands and results

- Codec test (ffmpeg 8.1.2; encoders verified present first:
  libx264, libx264rgb, libx265, libvpx/VP9, mjpeg):
  `ffmpeg -f x11grab -video_size 1280x720 -framerate 15 -i :0 -t 5 -c:v libx264 -preset veryfast -pix_fmt yuv420p /tmp/relay-h264-test.mp4`
  → ffprobe: `codec_name=h264`, 1280x720, 15/1 fps, duration
  5.000000 s, 57,564 bytes, 88.19 kb/s (1 I, 19 P, 55 B frames).
  Decoded back to a 1280x720 PNG — it plays.
  Fallback: `ffmpeg -f x11grab -video_size 1280x720 -framerate 10 -i :0 -t 3 -c:v mjpeg -q:v 5 /tmp/relay-mjpeg-test.avi`
  → ffprobe: `codec_name=mjpeg`, 1280x720, 10/1 fps, duration
  3.000000 s, 3,150,706 bytes (~55x larger than H.264). Decoded
  back to a 1280x720 PNG.
- Test desktop: `scripts/test-desktop.sh start` → Xvfb pid 6992,
  xfce4-session pid 7001, xfwm4 pid 7036, X socket
  `/tmp/.X11-unix/X0` present. `DISPLAY=:0 xfce4-terminal &` opened
  a window (pid 7108, "Xfce Terminal" in `xwininfo -root -tree`).
  Single-frame x11grab → 1280x720 PNG, 143,417 bytes. Desktop left
  RUNNING at the end of R0.
  Two failures found and fixed during setup (recorded in
  RELAY_DECISIONS.md): `startxfce4` exits because it wants `xinit`
  to start its own X server — script now runs `xfce4-session`
  directly under Xvfb; `DISPLAY` was not exported into the
  dbus-run-session child (`Cannot open display: .`) — script now
  exports it.
- Doctor (`./target/debug/luna-desktop doctor`, plain shell, no
  DISPLAY): overall fail, 5 ok / 3 warn / 6 fail (14 checks).
  Relay checks: `relay_capture` fail (no DISPLAY),
  `relay_encoder` ok (ffmpeg with libx264 at /usr/bin/ffmpeg),
  `relay_viewer` fail (viewer is R1 work, not built),
  `relay_test_desktop` ok (Xvfb pid 6992, DISPLAY=:0, 1280x720).
  With the test-desktop env sourced (DISPLAY=:0): overall fail,
  7 ok / 5 warn / 2 fail; `relay_capture` warn (display reachable,
  Luna capture not built yet), other relay checks as above.
- `cargo build --workspace`: finished ok in 10.63 s, no errors.
- `cargo test --workspace`: **148 passed, 0 failed** across 30 test
  binaries (147 baseline + 1 new `doctor_reports_relay_checks_honestly`).

### What is NOT done / not verified

- No relay streaming exists: no capture code, no encoder, no
  viewer, no control channel, no pairing/links — all R1–R5.
  Transport framing (fragmented MP4 vs Annex B over WSS) is an R1
  decision, not made here.
- The test desktop is virtual (Xvfb), not a physical display; no
  Wayland, Windows or macOS capture was tested. The Windows
  cross-machine test and macOS relay remain unverified (R4/R5).
- Doctor's `relay_capture`/`relay_viewer` have not been exercised
  against a real relay session (none exists yet); `relay_viewer`
  will only flip when R1 writes `<root>/relay/active.json`.
- The `doctor` run above used the debug binary; no release build or
  checksums were produced in R0. Nothing was committed (working
  tree left for the coordinator to commit as the R0 commit).
- No public tunnel or viewer link was created in R0.

## Phase R1 — Luna Relay: capture + stream, Linux, watch-only (2026-11-30, done by subagent)

### What was built

- New `crates/relay` crate (workspace member, Rust only; ffmpeg
  subprocess is the encoder, no vendored codec code):
  - `capture.rs` — ffmpeg x11grab subprocess (libx264, yuv420p,
    `-g <fps>`, `-vf scale=trunc(iw/2)*2:trunc(ih/2)*2`), output
    fragmented MP4 on stdout; fail-fast if ffmpeg exits at once;
    killed on drop. `contains_init_segment` (ftyp + moov) check.
    Single-window capture via x11grab `-window_id`
    (`--window <id>`, decimal or 0x hex), size from xwininfo
    rounded down to even.
  - `cursor.rs` — real pointer position via XQueryPointer (tiny C
    helper `src/xpointer.c`, compiled by build.rs, libX11, Linux
    only); `None` (unknown, never invented) elsewhere.
  - `session.rs` — `RelaySession` state machine (Idle -> Starting
    -> Live -> Stopping -> Stopped; illegal transitions error) and
    the active indicator `<root>/relay/active.json` (mode
    "watch-only", urls, port, server/ffmpeg/indicator pids,
    display, size, fps, codec, framing, started_at). Liveness is
    always checked against the pid, never trusted from the file.
  - `stream.rs` — `RelayStream` (implements the remote crate's
    `RelaySource`): reader thread pulls 32 KiB fMP4 chunks off
    ffmpeg stdout, cursor thread polls XQueryPointer every 500 ms
    and reports moves; `stop()` kills ffmpeg (reader then sends
    `RelayEvent::End`).
  - `viewer.rs` + `viewer/index.html` — the viewer page Luna
    serves itself: MSE player (tries avc1.64001f, 4d401f, 42E01E,
    then plain video/mp4), LIVE/FROZEN (no frame > 2 s)/ENDED
    labels, cursor dot + coordinates from `relay.cursor`, a
    plain-words action line, and a "Watch-only" note. No buttons,
    no inputs, no control UI of any kind (asserted by a test).
  - `serve.rs` — `serve_relay`: validates encoder + display,
    writes the active indicator on bind, spawns the on-screen
    host indicator (xmessage, dark red, one button "Stop relay"
    exiting 101 → the server removes the indicator and exits 0),
    records the ffmpeg pid per watcher so `relay stop` can kill
    it explicitly; `stop_relay` / `status_relay` for the CLI.
- `crates/remote` extended (existing WSS host, same cert, same
  loopback bind): `serve_with_relay` adds `relay.watch` (one
  ffmpeg capture per watcher, binary fMP4 frames + `relay.cursor`
  / `relay.ended` text messages interleaved with a 50 ms socket
  read timeout) and serves the viewer page on the same port —
  plain HTTP on loopback, or HTTPS after the TLS handshake (first
  byte peek: 0x16 → TLS, else plain HTTP; the WS handshake is
  done with tungstenite's public `create_response` /
  `write_response` + `WebSocket::from_partially_read`). The
  original `serve()` is byte-identical; JSON commands still go
  through the same policy choke point as the CLI.
- CLI: `luna-desktop relay start [--port N] [--display :0]
  [--size WxH] [--fps N] [--window <id>]` (foreground, like
  `remote serve`), `relay stop`, `relay status`, wired in
  `src/main.rs` + `src/relay_cli.rs`, help text updated.
- Doctor: `relay_capture` now ok when a display is reachable and
  the R1 capture is built (was warn); `relay_viewer` ok when a
  session is live with a live pid (viewer URL in the detail),
  warn when the indicator is stale, fail when no session is
  active. `relay_encoder` / `relay_test_desktop` unchanged.
- R0 decisions (a)–(e) untouched; the R1 framing decision
  (fragmented MP4 over WSS, why not Annex B) and the findings
  below are appended to `docs/RELAY_DECISIONS.md`.

### Verification — actual commands and results

- `cargo build --workspace`: finished ok, no errors, no
  warnings.
- `cargo clippy --workspace --all-targets`: 0 warnings (5
  style warnings found during the run were fixed: 2
  single_match, 2 collapsible_if, 1 zombie_processes).
- `cargo test --workspace`: **164 passed, 0 failed** across 33
  test binaries (148 R0 + 11 new relay unit tests + 3 new relay
  integration tests in `tests/relay.rs` + 2 new capture tests).
  New tests: fMP4 init-segment detection, display/window size
  parsing, session state machine (legal path + rejected skips),
  stale indicator not alive, active-indicator round trip,
  empty stream ends at once, start fails on unreachable display,
  viewer page markers + no control UI, `relay status` inactive
  in a fresh home, `relay start` refuses `:99`, and the live
  session test below.
- Live session test (`tests/relay.rs`,
  `relay_live_session_streams_real_video`, against the real R0
  test desktop): spawns `relay start`, waits for active.json,
  fetches the viewer page over plain HTTP and over HTTPS (both
  200, both the MSE player), runs `doctor` with DISPLAY=:0
  (`relay_capture` ok, `relay_viewer` ok), connects a real WSS
  client trusting the relay cert, sends `relay.watch`, receives
  binary frames, asserts ftyp + moov, writes the bytes out and
  runs ffprobe on them (`h264,1280,720`), then `relay stop`
  (stopped: true, indicator removed) and asserts the WSS stream
  ends. Passed.
- Manual end-to-end (real home, debug binary, port 37841, then
  41055, then 42979 — ephemeral ports, loopback only, no tunnel,
  no public link):
  - `curl http://127.0.0.1:37841/` → the viewer page (first bytes
    `<!doctype html>`); `curl -sk https://127.0.0.1:37841/` → same
    page (4x "MediaSource"); unknown path → HTTP 404.
  - `relay status` while live → active: true, mode watch-only,
    h264, 1280x720 @ 15 fps, viewer_url shown.
  - `doctor` while live → all four relay checks ok
    (`relay_capture`, `relay_encoder`, `relay_viewer` with the
    live pid + viewer URL, `relay_test_desktop`).
  - Independent Node 24 WSS probe (`NODE_TLS_REJECT_UNAUTHORIZED=0
    node /tmp/relay-node-probe.mjs`, global WebSocket, not
    Luna's own client): connected, got
    `{"watching":true,"mode":"watch-only"}`, got a real cursor
    message `{"type":"relay.cursor","x":640,"y":360}` (XQueryPointer
    at screen centre), received 19 binary messages / 548,597
    bytes in 7 s, first bytes `....ftyp`; ffprobe on the received
    bytes: `h264, 1280x720, duration 6.000000`.
  - Frames decoded from the received stream and inspected
    visually: the 1 s frame shows the real XFCE desktop — the
    terminal window, the red xmessage indicator with its "Stop
    relay" button, the panel and clock (04:49). A later full-screen
    frame (04:52) shows the demo terminal reading
    "LUNA-RELAY-LIVE-TEST" / "The quick brown fox jumps over the
    lazy dog" / `root@htch-runtime:~/workspace/luna-desktop#`,
    plus the fixed xmessage text (see below).
  - The visible thing happening on the desktop was a real
    xfce4-terminal window opened on the test desktop (launched via
    the desktop's own app path, `xfce4-terminal --command "bash -c
    'echo LUNA-RELAY-LIVE-TEST; ...; exec bash'"`, detached with
    setsid/nohup) — not Luna acting through AT-SPI. Luna's real
    adapter still fails closed with PERM_DENIED on this VM; no
    claim is made that Luna acted on the real desktop.
  - Single-window capture: first attempt failed honestly — 0
    bytes, watcher got `relay.ended`. Direct ffmpeg run showed
    the cause: the window is 817x485 (odd), libx264/yuv420p
    refuses it ("width not divisible by 2 (817x485)"). Fixed by
    rounding window sizes down to even (816x484, recorded in
    active.json) and forcing
    `-vf scale=trunc(iw/2)*2:trunc(ih/2)*2`. Re-test: Node probe
    received 7 binary messages / 58,748 bytes; ffprobe `h264,
    816x484, duration 5.000000`; the decoded frame shows exactly
    the terminal window with the LUNA-RELAY-LIVE-TEST text.
  - Host stop from the indicator: xmessage geometry read
    (509,303 260x136), "Stop relay" button clicked via XTest
    (XTestFakeMotionEvent + ButtonEvent at (552,427)) — the R1
    demo input on the virtual test desktop, logged here. Result:
    relay pid gone, active.json gone, xmessage window gone,
    viewer port closed, relay.log records "host stopped the relay
    from the on-screen indicator".
  - Host stop from the CLI (twice, manually): `relay stop`
    reported stopped: true and killed server + ffmpeg + indicator
    pids (e.g. killed [18534, 18605, 18538]); active.json removed;
    no ffmpeg/xmessage/relay processes left afterwards
    (verified with pgrep).
  - Two bugs found live and fixed (recorded, not hidden):
    1. xmessage under the C locale renders UTF-8 as mojibake
       (`LUNA RELAY IS LIVE â\200\224 watch-only`) and does not
       wrap long lines (cut off at the right edge). Indicator
       text is now plain ASCII with explicit newlines; the
       streamed frame confirms it reads correctly.
    2. Single-window capture failed on odd window sizes (above);
       fixed with even-rounding + the scale filter.
  - One process-management lesson, also recorded: the first demo
    terminal was launched as a child of an exec session and died
    when that session's process tree was killed; demo apps on the
    test desktop must be launched detached (setsid/nohup). The
    R0 terminal window was destroyed by this worker while
    investigating stacking (XDestroyWindow on 0x1400003); a
    replacement terminal with the demo text was left open instead.

### What is NOT done / not verified

- No real browser watched the viewer: no headless browser
  (Chromium/Firefox) exists on this VM, so MSE playback in a
  browser was NOT verified. What was verified: the page is served
  (HTTP + HTTPS, curl), the fMP4 stream it consumes is real and
  decodes (ffprobe + PNG frames inspected), and the page's JS
  contains the MSE + `relay.watch` + cursor + frozen-state logic
  (asserted by unit test). A browser watch is still unverified.
- No control channel (by design — R2/R3), no pairing/links (R2),
  no recording (R5), no fan-out (one ffmpeg per watcher), no
  public reachability, no Windows/macOS capture, no Wayland.
  The viewer page's HTTPS first visit needs the self-signed cert
  trusted (browser warning), same as `remote`.
- The `relay.watch` stream was verified with one watcher at a
  time; two simultaneous watchers were not tested (each would
  spawn its own ffmpeg).
- Cursor overlay: the `relay.cursor` JSON value was verified
  (640,360 at screen centre, matching the cursor drawn in the
  video by x11grab); the viewer's red dot positioning on screen
  was not verified in a browser (same headless-browser limit).
- The `doctor` run above used the debug binary; no release build
  or checksums were produced in R1. No version bump (still
  1.0.0; 1.1.0 only at R5). Nothing was committed (working tree
  left for the coordinator).
- No public tunnel or viewer link was created in R1.

## Phase R2 — Luna Relay: sync, pause, safety basics (2026-12-01, done by subagent)

R2 on top of R1 (commit 01cb0fa) + Luna 1.0.0 (cde4e2b). No version
bump (still 1.0.0). Nothing committed — working tree left for the
coordinator. No public tunnel, no shared viewer link, ever.

### What was built

1. **Frame-to-snapshot sync + highlighting** (`crates/relay/src/sync.rs`,
   viewer page): the task loop writes `<root>/relay/sync.json` after
   every snapshot/action step (lowest-numbered ref of the latest
   snapshot — refmaps store refs in hash order, so "first" is
   arbitrary; the lowest number is deterministic). The stream emits
   a `relay.sync` message about once a second and on change: snapshot
   id, ref/role/name, pixel bounds from the snapshot, source
   (`tree` / `vision` / `none`). The viewer draws a blue highlight
   box with the ref + name, and a dashed green vision box with the
   confidence + source when vision was used. No sync file means
   `"snapshot_id": null` and the viewer says "No snapshot yet"
   instead of inventing one. Staleness is real: a sync is stale when
   a *newer* snapshot exists on disk than the one it names (the
   viewer shows a dashed amber box + "STALE: a newer snapshot
   exists"). Vision boxes in tests come from the fixture adapter
   (source `"fixture"`, never claimed to be OCR — real tesseract is
   still not installed). The video itself is still fMP4, so the sync
   rides alongside as JSON; the frame's snapshot is the sync most
   recently emitted with it.
2. **Viewer pause / stop through policy** (`crates/core/src/pause.rs`,
   `crates/daemon/src/task.rs`, remote `relay.pause` / `relay.resume`
   / `relay.stop`, viewer Pause/Resume/Stop buttons): pause state is
   `<root>/relay/pause.json`, shared across processes. The task loop
   calls `wait_while_paused` before every step — it blocks, it does
   not fail the step — so a paused task genuinely halts mid-task and
   resumes where it stopped. Core dispatch refuses new *action*
   commands while paused at the same choke point policy uses
   (`ACTION_FAILED`, "Luna is paused…"); observations (snapshot,
   find, get, …) keep working so the viewer can still see the
   desktop. Stop ends the task and the stream at once (the relay
   process exits, indicator removed). The viewer labels a paused
   picture PAUSED and a stalled picture FROZEN (never left looking
   live), with a resume path. Pause/resume/stop work in watch-only
   mode; there is still no viewer clicking/typing in R2.
3. **Adaptive quality + sharp-still fallback** (`crates/relay/src/quality.rs`,
   `crates/relay/src/stream.rs`, `capture_still`): the reader pushes
   fMP4 chunks into a bounded channel (capacity 8); how long a push
   blocks is the measured drain lag. Sustained lag steps the ladder
   Full (15 fps, crf 23) → Reduced (8 fps, crf 30) → Low (5 fps,
   crf 33) → Still, restarting ffmpeg at each rung and telling the
   viewer with `relay.restart` so it rebuilds its MediaSource (a
   second init segment in the same SourceBuffer would fail). In
   Still mode there is no video: one sharp JPEG (mjpeg q 3) is
   captured whenever the sync file changes, i.e. on every Luna
   action, and sent as `relay.still` (header + raw JPEG). Fast
   drains step back up. Measurements live in
   `<root>/relay/stats.json` (frames, bytes, dropped, restarts,
   stills, mode, avg/max lag), written every ~5 s — not only on
   stop, because `relay stop` kills the server with SIGTERM and a
   Drop-time write would never land. `--slow` / `LUNA_RELAY_FORCE_SLOW=1`
   starts already degraded (Reduced).
4. **Pairing + expiring watch links + local-only**
   (`crates/relay/src/links.rs`, `crates/relay/src/control.rs`,
   `relay link|pause|resume`, `[relay] link_expiry_secs` in
   policy.toml, default 3600): `relay start` generates a 6-char
   pairing code (printed to the host on stderr, stored 0600 in
   `relay/pairing.json`). A watcher sends `relay.pair {code,
   device_id}` and gets a 24-char watch token; `relay.watch
   {token}` validates it. Unknown tokens are refused, expired
   tokens are refused ("watch link has expired"), and an expired
   link cannot be renewed. `relay link` issues a host link (URL
   with `?token=`); `relay link --renew <token>` extends a live
   link while the session is live. Expiry is settable in
   policy.toml (`[relay] link_expiry_secs`). Relay binds 127.0.0.1
   by default; `--public` binds 0.0.0.0 for that session only
   (LAN, never a tunnel) and is audited; no public path was used.
5. **Audit logging** (`crates/policy/src/audit.rs`: new
   `AuditKind::Relay`): session-start/end, link-issued/renewed,
   pair / pair-refused, watcher-join/leave/refused, pause, resume,
   stop all go to Luna's existing `<root>/audit.log` in the
   existing format — no second log. Tokens and pairing codes are
   never written to the log. One fix found live: the audit detail
   `by=viewer:e2e-manual` was redacted as password-like (the ':'
   counts as a strong symbol), so pause/resume/stop now audit as
   `by=viewer device=<id>` and the redactor test locks that shape
   in. Handover has no producer in R2 (that is R3+ work), so no
   handover line is faked; the audit kind exists for it.

### Verification — actual commands and results

All run 2026-12-01 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`. The VM was replaced
mid-task (see "What is NOT done" for the test-desktop fallout).

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline --no-fail-fast` — **197 passed,
  0 failed** (was 164 in R1): core 36 (+5 pause), daemon 10 (+1
  task-pause test), policy 29 (+1 redact regression), relay lib 33
  (+13 sync/links/quality/stream), dispatch_policy 8 (+1 pause
  gate), relay integration 8 (+3: unpaired refused, expired link
  refused, viewer pause/resume/stop, forced-slow stats,
  undrained-stream ladder — the R1 live test updated to pair first),
  plus all Phase 1–6 suites unchanged and green.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean. Fixes on the way, not hidden: derivable `Default` for
  `PauseState`, three `collapsible_if` in the remote connection
  loop (extracted `audit_watcher_leave`), `field_reassign_with_default`
  in quality stats, `manual_is_multiple_of`, an empty-line-after-doc
  comment from a misplaced helper, an unused import in the relay test.
- `cargo fmt`: my files are formatted (`rustfmt --edition 2024` on
  each touched file). `cargo fmt --all -- --check` still shows two
  diffs in files R2 did not touch (`crates/relay/build.rs`,
  `tests/phase6.rs`) — pre-existing rustfmt drift, left alone.
  (Two formatting-only diffs R2 did pick up: `crates/core/src/doctor.rs`
  and `crates/relay/src/cursor.rs`, reformatted by the same rustfmt
  run; they are whitespace-only.)
- Negative tests (all in the suite, all passing): unpaired
  `relay.watch` refused with "pair first" + connection closed, no
  video; expired token refused with "expired" + `relay link --renew`
  on it fails; wrong pairing code refused; pause gate refuses a
  mock click with `ACTION_FAILED` "Luna is paused" while snapshot
  still works; task loop does not complete any step while paused
  (1 s of paused run, mock tree untouched) and completes all 3
  steps after resume.
- Live end-to-end on the real test desktop (manual, before the VM
  replacement; home `/tmp/luna-r2-e2e`, Xvfb :0 1280x720 + XFCE):
  - `relay start --port 0` → port 35855, pairing code `ty6d3w`,
    `relay link` → viewer URL with token, `expires_at` =
    started + 3600.
  - Real WSS client (`/tmp/r2-e2e`, tungstenite + the relay's own
    cert): paired ok (token len 24), watching ok, 2,071,183 video
    bytes in ~13 s, 13 `relay.sync` messages (first ones honestly
    `snapshot_id: null, source: "none"` — no snapshot yet).
  - Viewer pause at ~3 s → `pause.json` `{"paused": true, "by":
    "viewer:e2e-manual"}`; a daemon task run
    (`fixtures/sample-task.json`, 7 steps, mock adapter) started
    at ~5 s was **still running at ~8 s** with the mock tree
    untouched; viewer resume at ~11 s → the task finished, all 7
    steps ok (`ok: true`, click/type/check delivered_verified).
    The task's snapshot `sxsa3e08m0mxg` reached
    `relay/sync.json`: `@sxsa3e08m0mxg:e1`, Submit, button, bounds
    120,140 120x36, source tree, stale false.
  - Viewer stop → `relay.ended` ("stopped by watcher"), relay
    process exited, `active.json` gone, `relay status` → inactive.
  - `audit.log` relay lines: session-start, link-issued
    (expires_at), pair + watcher-join (device=e2e-manual), pause,
    resume, stop (attribution was `[REDACTED]` in this run — fixed
    afterwards, see above; host-side re-check below shows it clean).
  - Stats at stop (last periodic write): `{"frames": 49, "bytes":
    1363571, "dropped": 0, "restarts": 0, "mode": "full",
    "avg_lag_ms": 0.0, "max_lag_ms": 0}` — no lag on loopback, as
    expected; the client-side byte count (2.07 MB) is higher
    because stats are a periodic snapshot, not a final total.
- Forced-slow live numbers (integration test, 6 s):
  `{"mode": "reduced", "frames": 14, "bytes": 353857, "dropped": 0,
  "restarts": 0, "avg_lag_ms": 0.0, "max_lag_ms": 0, "samples": 0}`
  — starts degraded as designed; no lag was observed because the
  test client drains fast (forced slow is a starting rung, not a
  measured stall).
- Undrained-stream live numbers (integration test, 8 s, real
  stream never drained): `mode: "still", frames: 5, bytes: 7912,
  dropped: 47, restarts: 3, avg_lag_ms: 100.0, max_lag_ms: 100,
  samples: 47` — the ladder stepped Full → Reduced → Low → Still
  on its own. (The bare-Xvfb desktop is nearly static, hence 5
  chunks / 7,912 bytes of video.)
- Host-side audit re-check after the redaction fix (home
  `/tmp/luna-r2-audit`, bare Xvfb): `relay pause` / `relay resume` /
  `relay stop` → audit lines `relay pause command=relay by=host`,
  `relay resume … by=host`, `relay session-end … stopped from the
  host`, with no `[REDACTED]`.

### Failures found and fixed during verification (not hidden)

- `SyncSender::send_timeout` is still unstable in Rust 1.100:
  the stream was rewritten on stable `try_send` + a
  `push_blocking` helper (100 ms stall slices, stop-flag aware).
- The first ladder threshold (250 ms per sample) never fired,
  because stalls arrive as 100 ms slices: 48 samples of 100 ms
  left the mode at Full. The slow threshold is now 100 ms (three
  slices = 300 ms of continuous stall); the undrained test then
  stepped to Still. Unit test added for the 100 ms slices.
- The final `tx.send(RelayEvent::End)` blocked forever when the
  channel was full (nobody draining — exactly the stalled case),
  hanging `stop()`/`Drop` and the first undrained-stream run.
  All `End` sends are now best-effort `try_send`.
- A throttled-*network*-client test was tried and dropped: loopback
  TCP buffering (4 MB wmem) absorbs ~20 s of video before the
  server send blocks, so a client-side stall cannot trigger the
  ladder inside a test-length window (12 s of no reads still showed
  mode Full, 2.2 MB delivered). The ladder is driven by the drain,
  and the undrained-stream test stalls the drain directly — the
  same mechanism. The dropped test and its `libc` dev-dependency
  were removed, not left half-working.
- The R1 live test's `video.len() > 20_000` assertion failed on
  the bare Xvfb desktop (12,331 bytes in 6 s — a static desktop
  compresses far smaller than XFCE + terminal). Threshold lowered
  to 5,000 with the ffprobe h264 1280x720 decode kept as the real
  proof.
- `write_sync_for_snapshot` first picked "first ref", but refmaps
  store refs in hash order (observed 3, 1, 2) — it now picks the
  lowest-numbered ref (vision first).
- Stats were first written only on `stop()`; `relay stop` kills
  the server with SIGTERM, so no stats file ever landed. Stats are
  now written every ~5 s by the sync thread.

### What is NOT done / not verified

- The VM was replaced mid-task: the R0 test desktop went down and
  the system packages (`xfce4`, `xfce4-terminal`, `xwininfo`,
  `xmessage`, `dbus-x11`) are gone. Xvfb (1280x720, pid 2033) and
  ffmpeg survived and were restarted bare (`Xvfb :0 -screen 0
  1280x720x24`), so capture/stream tests run against a blank
  desktop with no window manager, no terminal, and no on-screen
  indicator (xmessage missing is logged and the relay continues).
  System packages were NOT reinstalled (R2 rule: nothing outside
  home). To restore the full rig, reinstall them and run
  `scripts/test-desktop.sh start` per `docs/RELAY_DECISIONS.md`.
- No real browser watched the viewer: MSE/viewer behaviour is
  verified by serving the page + a real WSS client + decoding
  frames, not by a browser rendering it. The Pause/Resume/Stop
  buttons, highlight box, vision box, FROZEN/PAUSED/STILL labels
  and the pairing form are in the served HTML and asserted by
  string in `viewer.rs` tests — no browser clicked them.
- Vision sync on a real desktop is unverified: real OCR is not
  installed; vision boxes are proven only through the fixture
  adapter (unit test) + the mock adapter (task sync test). The
  real Linux adapter still fails closed with PERM_DENIED, so
  snapshot sync against a real accessibility tree is labelled as
  such wherever the real tree is absent.
- Still-mode JPEG delivery to a real viewer is unverified end to
  end (the `relay.still` header + JPEG path is exercised only
  through the stream's still loop reaching Still in the undrained
  test; no client consumed a still frame). Recovery Still → video
  on a fast drain is unit-tested at the controller level, not live.
- `--public` (LAN bind) is implemented and audited but was never
  exercised live (no LAN peer on this VM); default loopback is
  what every live run used. No public tunnel was built or enabled.
- Handover audit: no handover exists in R2, so no handover line
  was produced (nothing faked). Link renewal was tested for an
  expired link (refused); renewal of a live link is unit-tested
  (`renew_extends_a_live_link`) and CLI-wired, but not exercised
  in a live session.
- `cargo build --release` was not run; `cargo fmt --all -- --check`
  still disagrees with two untouched files (see above).
- File-size aim (≤400 lines): the new files are under it except
  `crates/remote/src/server.rs` (grew with the R2 control
  commands) and the pre-existing over-aim files from Phases 1–6.

## Phase R3 — Luna Relay: viewer control and handovers (2026-12-01, done by subagent)

R3 on top of R2 (commit f0d9350) + Luna 1.0.0 (cde4e2b). No version
bump (still 1.0.0). Nothing committed — working tree left for the
coordinator. No public tunnel, no shared viewer link, ever.

### What was built

1. **Co-pilot pointing** (`crates/relay/src/point.rs`, stream,
   viewer page): a paired watcher sends `relay.point {token, x, y,
   label?}` — a marker only, never an action: it moves no cursor,
   clicks nothing, types nothing, and needs no control grant (only
   a valid watch token). Stored in `<root>/relay/point.json`
   (30 s TTL), broadcast to every watcher as `relay.point` by the
   stream's sync thread (alongside `relay.sync`), drawn by the
   viewer as a pulsing amber marker, and audit-logged with device
   + coordinates. Out-of-range points are refused, not silently
   clamped.
2. **Full viewer control, host-granted and timed**
   (`crates/relay/src/grants.rs`, `handover.rs`, `control.rs`,
   `crates/remote/src/server.rs`, `relay grant|revoke|grants|
   takeover`): a watch link never carries control. The host grants
   control separately (`relay grant --device <id> [--secs N]
   [--window <title>]`, default 300 s from new `[relay]
   control_grant_secs` in policy.toml); the viewer takes it with
   `relay.control-take` (watch token proves the device). Taking
   control takes the input lease visibly — the same lease
   multi-agent Luna uses, agent id `viewer:<device>`, window from
   the grant or `"relay-desktop"` — and pauses Luna (pause
   `by = "viewer:<device>"`), so the daemon task loop blocks
   before its next step and core dispatch refuses Luna's own
   actions. The holder's own actions are exempt from that pause
   gate (`core::pause::control_holder_agent`, `dispatch.rs`) and
   pass the lease check as the holder. Control actions go through
   `relay.control` only: ref actions (click/type/…) and
   dispatch-only actions (clipboard-set, open-system-surface,
   close-app, launch) run through Luna's normal dispatch with the
   viewer as the named agent (same policy choke point, same
   approval store); coordinate actions (mouse-move/click/wheel,
   press) try dispatch first and fall back to the relay's own
   XTest driver only when the adapter honestly cannot do them
   (`ACTION_NOT_SUPPORTED` / `PLATFORM_NOT_SUPPORTED` /
   `PERM_DENIED`) — a `POLICY_DENIED` never falls back.
   `type-text` has no dispatch equivalent, so its policy check
   runs directly against the same `PolicyEngine`. R3 also closes
   the side door R2 left open: a relay connection now accepts
   `relay.*` commands only — a raw `{"command": "click"}` over
   the relay socket is refused.
3. **Take-over / hand-back** (`handover.rs`): the viewer hands
   back with `relay.control-handback` (only the holder can), the
   host takes over instantly with `relay takeover` (CLI) or by
   revoking the grant (`relay revoke`, which ends a live session
   for that device). Both release the lease, restore the pause
   state Luna had *before* the viewer took control (a host pause
   from before is put back, not silently cleared), and write one
   audit line naming who held control and when
   (`control-handed-back` / `control-taken-over`, with
   `held_from` + `held_secs`). Luna resumes from where it
   stopped: the task loop was blocked, not failed. Control also
   expires on its own: the next control check finds the session
   past its grant expiry, releases everything, and audits
   `control-expired`.
4. **High-risk still needs approval**: viewer actions go through
   `authorize`, so `clipboard-set` / `open-system-surface`
   without an approval are refused with `POLICY_DENIED` +
   `approval_required` + a pending approval id, and the action
   does not run; with the approval id it runs. Policy-blocked
   apps/actions are refused exactly as for Luna
   (`POLICY_DENIED`, app named). Negative tests cover all of it
   (see below).
5. **Password-field masking** (`crates/relay/src/masking.rs`,
   stream, viewer page): the stream emits a `relay.mask` message
   (on change, alongside sync) with the bounds of every password
   field in the latest snapshot — role `passwordField`, or a text
   field/area whose name/description contains "password" — and
   the viewer draws opaque black boxes over them. When there is
   no snapshot/tree it reports `tree_available: false` and the
   viewer says masking is unavailable instead of pretending the
   stream is masked. Honest limit (recorded in code and viewer):
   on the real test desktop Luna's Linux adapter fails closed
   with PERM_DENIED (no AT-SPI), so there is no tree and no
   masking there — video shows what the screen shows. Masking is
   proven through the mock adapter + a password fixture
   (`fixtures/fixture-app-password.json`, Password textField at
   120,300).
6. **XTest driver** (`crates/relay/src/xtest.c`, `xtest.rs`,
   `build.rs` links libXtst): Luna's Linux adapter implements no
   input ops, so coordinate clicks/typing on the real desktop go
   through XTest (fake motion/button/key events) — the relay's
   own control channel, stated as such, running only after the
   grant + lease + policy checks. Non-Linux fails honestly.
7. **Viewer page**: Take control / Hand back buttons, Point mode
   (click the picture to point), click-the-picture while holding
   control, a type box, point marker + mask boxes, control status
   line. No direct `relay.click` / `relay.type` / `relay.mouse`
   commands exist — everything goes through `relay.control`.
   `relay status` now reports the live control session
   (holder, window, expires_at); the on-screen indicator text
   now says control needs a separate timed host grant.
8. **Test-desktop script fix**: `scripts/test-desktop.sh`
   `status` wrongly said "Xvfb: not running" — `setsid` forks,
   so the pid file held the dead setsid pid, not Xvfb's (pid
   2033). `do_start` now rewrites the pid files with
   `pgrep -x Xvfb` / `pgrep -x xfce4-session` after start, and
   the live pid files were corrected the same way. `status` now
   reports Xvfb running (pid 2033).

### Verification — actual commands and results

All run 2026-12-01 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`. The test desktop was
verified live first (`scripts/test-desktop.sh status` now
reports Xvfb running pid 2033, X socket present, xfce4-session
pid 12538, xfwm4 pid 12583).

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **222 passed, 0 failed**
  (was 197 in R2): +17 relay unit tests (grants 5, handover 5,
  point 2, masking 3, xtest 1, viewer 1) + 8 new integration
  tests in `tests/relay_control.rs`. All 197 R2 tests still
  green.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean. One fix on the way: an unused `std::io` import in
  the new test file.
- `cargo fmt --all -- --check` — clean. (The run reformatted
  `tests/phase6.rs` too — 5 lines, pre-existing rustfmt drift
  R2 had left alone; formatting-only.)
- Negative tests (all in the suite, all passing):
  `viewer_control_without_a_grant_is_refused` (take refused
  "no live control grant", control refused "no live control
  session", raw `click` over the relay socket refused
  "relay.* commands"); `expired_grant_cannot_take_control`
  (1 s grant, take after 2 s refused); `control_take_click_
  handback_with_mock` (Luna's click refused "paused" while the
  viewer holds control, viewer's click `delivered_verified`,
  control after hand-back refused, Luna acts again after
  hand-back); `host_takeover_ends_control_instantly` (takeover
  names the previous holder, control afterwards refused);
  `policy_blocked_viewer_action_is_refused` (FixtureApp denied
  in policy.toml → viewer click `POLICY_DENIED` naming the app);
  `high_risk_viewer_action_needs_approval` (clipboard-set
  without approval → `POLICY_DENIED`, `approval_required: true`,
  pending approval id, clipboard untouched; with the approval id
  → ok, clipboard holds the approved value).
- Live end-to-end on the real test desktop (manual, home
  `/tmp/luna-r3-e2e`, Xvfb :0 1280x720 + XFCE, relay port 44589
  then 39363 after a rebuild, pairing code `64dkhu`):
  - Real WSS client (`/tmp/r3-e2e-probe.mjs`, Node 24): paired
    (token len 24), watching, `relay.point` (640,360) accepted
    (`"pointed":true`), `point.json` on disk, the stream
    broadcast `{"type":"relay.point","x":640,"y":360,…}`, and
    the stream sent `relay.mask` as
    `{"boxes":[],"snapshot_id":null,"tree_available":false}`
    (no snapshot/tree yet in that home — the honest
    real-desktop state) plus 21 `relay.sync` messages with
    `"paused":true` while control was held.
  - `relay grant --device e2e-live --secs 300` → grant
    `cg-76fxv58gwud9`, expires_at = granted + 300. Take before
    the grant was refused; after it, `relay.control-take` →
    `"control":true`, `control.json` holder e2e-live, window
    `relay-desktop`, `pause.json` `{"paused":true,"by":
    "viewer:e2e-live"}`.
  - Viewer `mouse-click` at (413,298) — centre of the real
    xfce4-terminal window (817x485 at +5+56) — returned
    `input_path: "relay-xtest"` and the stream's next
    `relay.cursor` read `(413,298)`: the real pointer moved.
  - A mock daemon task (`fixtures/sample-task.json`, 7 steps)
    started while the viewer held control was still running
    after 4 s with the mock tree untouched (no `mock-tree.json`
    at all — the loop was blocked before step 0). Host
    `relay takeover` → `taken_over: true`, previous holder
    e2e-live, `held_from` + 40 s held; the task then finished
    all 7 steps ok (click/type/check `delivered_verified`,
    verifies Name "Tillie", Subscribe checked) — Luna waited
    and resumed from where it stopped.
  - Decoded stream frames (ffprobe: h264, 1280x720, 30 s,
    4,924,819 bytes in run 2) inspected visually: the last
    frame shows the real XFCE desktop, the terminal reading
    `LUNA-R3-LIVE-TEST` and the viewer-typed line. A second
    clean run (`/tmp/r3-type-check.mjs`) typed
    `echo LUNA-R3-OK > /tmp/r3-marker2.txt` + Return into the
    terminal; `/tmp/r3-marker2.txt` contains `LUNA-R3-OK`.
  - Audit log (`/tmp/luna-r3-e2e/audit.log`) relay lines for
    the whole run: `point`, `control-granted`,
    `control-taken`, `control-action … mouse-click outcome=ok`,
    `type-text outcome=ok`, `press outcome=ok`,
    `control-handed-back … held_secs=16`,
    `control-taken-over … held_secs=40 … by=host`,
    `control-revoked`.
  - `relay status` at the end: active, control `held: false`,
    paused false, quality `mode: full, frames: 176,
    bytes: 5275274, dropped: 0`.
  - `relay stop` → stopped, pids killed; no relay server or
    ffmpeg left running afterwards; the test desktop was left
    running.

### Failures found and fixed during verification (not hidden)

- `XStringToKeysym` does not map punctuation by glyph:
  `XStringToKeysym(">")` and `XStringToKeysym(" ")` are both
  `NoSymbol`, so the first live `type-text` failed with
  "unknown key for type" — after the click had already moved
  the pointer, and after run 1 had typed a stray `echo` into
  the terminal (its type failed on the space, before Return).
  The next run's full command therefore read `echoecho
  LUNA-R3-CONTROL-TEST > /tmp/r3-marker.txt` in the decoded
  frame (`bash: echoecho: command not found`, marker file
  created empty by the redirection). Fixed in `xtest.c`: the
  keysym for a Latin-1 character is the character code itself
  (`'>'` is `XK_greater` = 0x3e), so `luna_xtest_type` no longer
  does a name lookup per character (named keys in
  `luna_xtest_key`, e.g. `Return`, still use
  `XStringToKeysym` — that path is correct). The clean re-run
  typed the whole command and `/tmp/r3-marker2.txt` contains
  `LUNA-R3-OK`. The stray `echo` and the empty marker file are
  artefacts of the failed first run, not of the fix.
- The first `relay_control` run failed 2 tests on the snapshot
  JSON shape (`refs` is a count, not an array — refs live in
  `groups[].elements` as bare `e<N>`). Fixed in the test helper
  (`ref_for` builds `@<snapshot_id>:e<N>`), not in the product.
  A third failure was the same shape in `get` (`data.element.
  activated`, not `data.activated`); fixed in the test.
- The `regranting` unit test first expected the replaced grant
  to stay in the store; regranting removes the old live grant
  (one live grant per device). Fixed in the test.
- Three relay servers from the integration-test runs were
  found still running afterwards (pids 20955, 21040, 21303 —
  `cargo test` runs, not the manual e2e); killed by hand and
  verified gone. The test `stop_server` helper kills the child
  it spawned, but a server whose test process ends another way
  can be left behind — worth a look in R4, not hidden here.

### What is NOT done / not verified

- No real browser watched the viewer: MSE/viewer behaviour is
  verified by serving the page + a real WSS client + decoding
  frames, not by a browser rendering it. The Take control /
  Hand back / Point buttons, click-the-picture, type box, point
  marker, and mask boxes are in the served HTML and asserted by
  string in `viewer.rs` tests — no browser clicked them.
- No public tunnel, no LAN peer: `--public` was not exercised
  in R3 (same as R2); every live run was loopback-only.
- Password masking on a real desktop is unverified beyond the
  honest negative: the real desktop has no accessibility tree
  here, so `relay.mask` reports `tree_available: false`. The
  positive case (a real password field masked in the stream) is
  proven only through the mock adapter + password fixture.
  Masking a field the tree does *not* identify (e.g. a custom
  password box with no "password" name) is out of scope by
  design — nothing is guessed from pixels.
- XTest typing is ASCII-only (non-ASCII returns an error) and
  sends key events with no inter-key delay; fast typing into a
  slow app could drop keys — not observed here (two full
  commands landed intact), but not stress-tested.
- `mouse-wheel` over XTest maps to buttons 4/5 (wheel up/down)
  and was not exercised live (only unit/integration via the
  mock adapter, where it is a no-op success).
- `cargo build --release` was not run. File-size aim (≤400
  lines): `crates/relay/src/control.rs` is now ~700 lines and
  `crates/remote/src/server.rs` grew further with the R3
  commands; the pre-existing over-aim files from Phases 1–6
  remain. A split/cleanup pass is still owed.

## Phase R4 — Luna Relay: Windows relay and true remote watching (2026-12-01, done by subagent)

R4 on top of R3 (commit 3d21996) + Luna 1.0.0 (cde4e2b). No version
bump (still 1.0.0). Nothing committed — working tree left for the
coordinator. No public tunnel, no shared viewer link, ever.
Tillie's Windows device (eac9466e352f) was NOT contacted.

### What was built

1. **Windows capture** (`crates/windows/src/capture.rs`, new;
   `windows` 0.101 as a Windows-only dependency in
   `crates/windows/Cargo.toml`): WinRT GraphicsCapture is the
   primary route — a `GraphicsCaptureItem` for the primary
   monitor (or one HWND, when `--window` gives one) through
   `IGraphicsCaptureItemInterop` (`CreateForMonitor` /
   `CreateForWindow`, the Win32 interop the WinRT capture
   samples use), a `Direct3D11CaptureFramePool` (2 buffers,
   BGRA), each frame read back to CPU BGRA through a staging
   texture (`CopyResource` → `Map` → row-by-row copy honouring
   `RowPitch` → `Unmap`), and the raw frames piped to ffmpeg's
   rawvideo input for the same libx264 fMP4 encoding Linux uses
   — so the transport (one fMP4 byte stream over the existing
   encrypted WebSocket) is identical on both platforms. The
   frame pump polls `TryGetNextFrame` on its own thread (no
   `FrameArrived` handler, so every COM object stays on one
   thread) and writes frames to ffmpeg's stdin; the session is
   created synchronously in `start()` so the real item size is
   known before ffmpeg spawns. Fallbacks, same shape as the
   Linux x11grab capture: DXGI Desktop Duplication via ffmpeg
   `ddagrab`, then GDI via `gdigrab` (`desktop`, or
   `hwnd=0x…` for one window). Still captures use the ffmpeg
   DXGI/GDI route (one MJPEG frame), not a WinRT session.
   Cursor on Windows is a real `GetCursorPos` read. The
   argument builders (`encoder_args`, `ddagrab_args`,
   `gdigrab_args`, `rawvideo_args`) are pure functions,
   unit-tested on Linux.
2. **Relay serving from the Windows adapter**
   (`crates/relay/src/capture.rs`, `stream.rs`, `serve.rs`,
   `cursor.rs`): a new `VideoCapture` trait (take_stdout /
   read_chunk / kill / pid / running) implemented by the Linux
   `FfmpegCapture` and, on Windows, by the windows crate's
   `WindowsCapture` (the relay implements its own trait for
   the foreign type, so there is no dependency cycle);
   `start_platform_capture` + `capture_ready` select the
   route per platform, and `RelayStream` is platform-blind.
   `serve_relay` runs the same WSS host, pairing, links,
   policy choke point and audit log on both platforms, and
   fails closed before binding on a platform with no route
   (macOS: not done). The host indicator is xmessage on Linux
   and a Win32 message box on Windows (informational in R4 —
   no Stop button; stop via `relay stop` / `relay takeover`).
   `relay stop` and `RelayStream::stop` kill pids with
   taskkill on Windows, `kill` elsewhere. The R3 XTest control
   fallback already fails closed off-Linux, so it needed no
   change; viewer control on Windows goes through the Windows
   adapter (SendInput scaffold, fail-closed) and then fails
   honestly — input driving on Windows is out of R4 scope.
3. **Remote reach beyond loopback, under pairing**
   (`crates/remote/src/server.rs`, `crates/relay/src/
   serve.rs`, `session.rs`): `--public` already bound
   0.0.0.0 in R2, but the URLs, the active indicator and the
   link all still said 127.0.0.1. R4 makes it real: the
   session URL / viewer URL / link carry the LAN IPv4
   (`lan_ipv4()` — UDP-connect trick against TEST-NET-1,
   sends no packets), the bind is audited (`session-start …
   public=true lan_ip=…`) and shown on the host indicator
   ("LAN-VISIBLE THIS SESSION … No public tunnel"), and
   `relay status` reports `public` + `lan_ip`. Watching still
   needs pairing + a live watch token; the default is still
   loopback-only; no public tunnel is ever created.
   `ActiveInfo` gained `public` + `lan_ip` (`#[serde(default)]`,
   so R1–R3 indicators still parse). `link_relay`'s plain
   viewer URL now derives its host from the session URL
   instead of a hard-coded 127.0.0.1.
4. **Test-server cleanup — the R3 flag, fixed**
   (`tests/support/mod.rs`, new): `RelayServerGuard` owns
   the server child and stops it on Drop — `relay stop`,
   then a kill of the child if it is still alive after 5 s,
   then a kill of any ffmpeg / indicator pids the active
   indicator still names — on the happy path, on an early
   return, and on a panic (Drop runs during unwinding). All
   live tests in `tests/relay.rs` and
   `tests/relay_control.rs` start servers through it; the old
   `stop_server` helpers are gone (and the local scopeguard
   shim in `tests/relay.rs` with them). A direct regression
   test (`relay_server_guard_cleans_up_on_drop`) drops a
   server out of scope and asserts the pid is dead, the port
   closed, and the indicator gone. A second wart found while
   verifying: `RelayStream`'s Drop re-writes `stats.json` at
   scope end, so the undrained test's temp home was recreated
   after its `remove_dir_all` — the test now drops the stream
   before removing the home.
5. **Capability reporting** (`crates/core/src/relay_caps.rs`,
   new; `crates/relay/src/platform.rs`; `crates/core/src/
   doctor.rs`): one capability table, shared by `doctor`
   (`relay_platforms`), `relay status` (`capabilities` +
   `platform`), and docs/PARITY.md — Linux working /
   live-tested, Windows implemented — untested-live, macOS
   not-done. `doctor`'s `relay_capture` is now
   platform-aware (ok/warn/fail by platform), and its
   `which()` helper splits PATH on `;` on Windows.
   `WindowsAdapter::status()` reports the R4 capture routes
   and the untested-live relay state.

### Verification — actual commands and results

All run 2026-12-01 from `~/workspace/luna-desktop` with
`export PATH="$HOME/.cargo/bin:$PATH"`. The test desktop was
running throughout (`scripts/test-desktop.sh status`: Xvfb
pid 2033, X socket present, xfce4-session pid 12538, xfwm4
pid 12583).

- `rustup target add x86_64-pc-windows-gnu` — installed
  (into `~/.rustup`, inside home; this is the only toolchain
  install in R4, and it is what the cross-check below uses).
- `cargo check -p luna-desktop-windows --target
  x86_64-pc-windows-gnu` — **ok**. The WinRT code (all of
  `crates/windows/src/capture.rs`, `windows` 0.101 bindings)
  compiles for Windows. One fix on the way:
  `D3D11_CPU_ACCESS_FLAG` wraps `i32`, not `u32`
  (`CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32`).
- `cargo build --workspace` — ok.
- `cargo test --workspace` — **246 passed, 0 failed** (was
  222 in R3): +24 R4 tests — core `relay_caps` 5, windows
  capture 9 (backend preference, all three ffmpeg argv
  builders, fail-closed start/still/cursor off-Windows),
  relay capture 3 (`capture_ready` / `start_platform_capture`
  / still on `:99`), relay platform 2, remote `lan_ipv4` 1,
  integration 4 (`relay_status_reports_capabilities`,
  `relay_server_guard_cleans_up_on_drop`,
  `relay_public_binds_lan_and_serves_viewer`,
  `relay_loopback_only_refuses_lan_connections`). All 222 R3
  tests still green.
- `cargo clippy --workspace --all-targets -- -D warnings` —
  clean, after fixing 3 `needless_return` lints (two in the
  windows capture's fail-closed cfg branches, one in the
  relay's platform dispatch).
- `cargo fmt --all -- --check` — clean (only R4 files were
  reformatted).
- `ps` after the suite: **no `luna-desktop`, ffmpeg, or
  xmessage processes remain** (the R3 flag's whole point).
  The three R3 leftover servers (pids 20955, 21040, 21303)
  were already gone when R4 started — no such processes
  were found at the start of R4 either. Old inert temp
  homes from earlier runs (`/tmp/luna-relay-*-undrained`,
  `/tmp/luna-relay-r3-*`, state files only, no processes)
  were removed during verification; the suite leaves none
  behind now.
- LAN reach, measured on this VM (`lan_ipv4()` =
  198.19.0.2): `--public` binds 0.0.0.0 and the default binds
  127.0.0.1, proven from the kernel socket table
  (`/proc/net/tcp`, new `listening_addr` helper) — see
  "Failures found" for why a same-VM HTTP GET cannot prove
  it. `relay status` on a `--public` session reports
  `public: true`, `lan_ip: "198.19.0.2"`, and a URL carrying
  the LAN IPv4; the audit log records
  `session-start … public=true lan_ip=198.19.0.2`; a watcher
  on the public relay still receives video over loopback.
- Live Linux regression (manual, home
  `/tmp/r4-live-regress`, Xvfb :0 1280x720 + XFCE): `relay
  start --port 0` → live on wss://127.0.0.1:38607,
  `relay status` active with the full capabilities table
  (linux working, windows implemented — untested-live,
  macos not-done), `relay link` issued a watch-only link
  (3600 s expiry), the viewer page served over plain HTTP
  (200, Luna Relay HTML), `doctor` relay checks
  (`relay_capture` ok, `relay_encoder` ok, `relay_viewer`
  ok, `relay_platforms` ok), `relay stop` → stopped, pids
  45057 (server) + 45060 (indicator) killed, indicator
  removed, no processes left. The video flow itself is the
  integration test's proof (6 s of real H.264, ffprobe
  h264 1280x720) — see the suite run above.

### Failures found and fixed during verification (not hidden)

- The two new LAN tests first failed, and the failures
  taught something about this environment: the egress
  gateway intercepts non-loopback TCP from this VM — a
  `connect()` to the LAN IP "succeeds" (the gateway accepts
  it) and an HTTP GET to the LAN IP is answered with the
  gateway's policy message ("Other TCP connections is
  turned off for this assistant"), not by the relay. So a
  same-VM HTTP GET to the LAN IP cannot prove LAN reach
  here, in either direction. Fixed in the tests, not by
  pretending: the bind is now proven from `/proc/net/tcp`
  (0.0.0.0 for `--public`, 127.0.0.1 by default), and the
  tests say so. A real second-machine check — a watcher on
  another host on the LAN opening the viewer — is NOT DONE.
- `cargo test --workspace --no-run` first failed on two
  `ActiveInfo` initialisers in `crates/relay/src/
  session.rs` tests missing the new `public` / `lan_ip`
  fields; fixed in the tests (the round-trip test now
  asserts the new fields survive, with `public: true` and
  a LAN IP).
- `WindowsCapture::start(...).unwrap_err()` in a test does
  not compile — the type holds a `Child` and a thread
  handle, so it is not `Debug`. Fixed in the test (a match,
  not `unwrap_err`).

### What is NOT done / not verified

- **The cross-machine live test is NOT DONE.** This is the
  plan's R4 exit test (Luna here drives Tillie's Windows
  desktop on a real task while she watches live, pauses it,
  and stops it, with the whole run in the audit log), and it
  cannot be done from here: no Windows live rig exists in
  this environment, Tillie's Windows device was not
  contacted (the Clideos tools are read-only — no installs,
  shell, or file writes — and the task forbids contacting
  it), and no Windows frame has ever been captured through
  the R4 code. The Windows row stays "implemented —
  untested-live" until that test runs on a real Windows
  machine.
- **The relay crate's own Windows cross-check is blocked.**
  `cargo check -p luna-desktop-relay --target
  x86_64-pc-windows-gnu` fails in `aws-lc-sys` (rustls's
  crypto backend), whose build script needs
  `x86_64-w64-mingw32-gcc` — not installed, and installing
  it is a system package (outside home), so it was not
  installed in R4. The failure is in a third-party C build
  script, before the relay crate itself is compiled. The
  `windows` crate — which holds all the WinRT code —
  cross-checks clean (above). The relay crate's small
  `cfg(windows)` call sites (`start_platform_capture`,
  `capture_still`, cursor, indicator, taskkill) are reviewed
  against the windows crate's public API but are NOT
  compile-verified for the Windows target. A MinGW cross
  compiler (or a real Windows host) is what unblocks this.
- No real browser watched the viewer in R4 (same as R3):
  MSE/viewer behaviour is verified by serving the page + a
  real WSS client + decoding frames, not by a browser
  rendering it.
- A strict TLS client verifying the LAN IP as the server
  name will fail on a `--public` session until the relay
  certificate carries the LAN IP as a SAN (the cert only
  names `localhost` / `127.0.0.1`); a browser watcher
  clicks through the same self-signed warning as on
  loopback. Recorded in docs/PARITY.md as R5 work.
- `cargo build --release` was not run. File-size aim (≤400
  lines): `crates/windows/src/capture.rs` is 982 lines
  (WinRT session + ffmpeg routes + tests); `crates/relay/
  src/control.rs` (670 lines) and `crates/remote/src/
  server.rs` (1,010 lines) remain over aim from R3. A
  split/cleanup pass is still owed.

---

## R5 — recording, polish, Luna 1.1 release (2026-12-01)

Final relay phase. Baseline at start: 246 tests passed, 0
failed (R4, commit 4a357dc on 1.0.0 cde4e2b). All work
uncommitted, as instructed — leave the tree for the
coordinator.

### What was built

**1. Relay cert LAN SAN (R4's known limit — fixed).**
`crates/remote/src/cert.rs`: new `ensure_cert_with_sans(root,
extra_sans)`; `ensure_cert` delegates with no extras. SANs
recorded in `<root>/remote/cert-sans.json`. A cert already
covering the requested SANs is reused; one that does not
(including pre-R5 certs with no marker) is regenerated **only
when extra SANs are requested**, announced on stderr. rcgen
0.14.10's `generate_simple_self_signed` parses IP strings
into IP SANs (verified in the registry source). `serve_with_relay`
in `crates/remote/src/server.rs` computes the LAN IP when
`public` and passes it as an extra SAN; plain `serve()` is
unchanged. Exported from `crates/remote/src/lib.rs`.

**2. Recording + replay in sync.** New `crates/relay/src/
record.rs`: `RelayRecorder` writes `<root>/relay/recordings/
<name>/` with `video-NNN.mp4` segments (one per capture run,
since a ladder restart emits a new init segment), `events.jsonl`
(timestamped sync/point/mask/restart/still lines, epoch ms,
redacted as JSON via `redact_json` Standard — `redact_text`
does not redact inside JSON with no spaces), `manifest.json`
(rewritten every ~5 s so a killed server still leaves a
readable manifest; `finalized: false` until a clean stop,
`true` on finalize). Refuses duplicate/bad names. Claim-once
per session (first watcher stream claims the recorder).
`probe_video` uses ffprobe (h264 + size + duration; honest
false with a note when ffprobe is missing or the file is bad).
Wired into `crates/relay/src/stream.rs` (`start_with_recorder`;
`start` delegates with an empty slot): `begin_segment()` per
capture run, `append_video()` per chunk (before push, so the
recording holds what was captured even if live drain drops
it), `note_restart()` on ladder moves, `end_segment()` on exit;
still loop logs `note_still()`; sync thread logs sync/point/
mask events. `crates/relay/src/serve.rs`: `RelayOptions.record`,
`serve_relay` creates the recorder before binding (bad name
fails fast), audits `recording-start`, prints an stderr notice.
`ActiveInfo.recording` in `session.rs`; `status_relay` reports
it. `crates/core/src/record.rs`: `record_step` injects
`recorded_at_ms` (epoch ms, same clock as the recording
timeline) into every recorded step; old scripts still replay
(TaskStep has no `deny_unknown_fields`).
CLI (`src/relay_cli.rs`, `src/main.rs`): `relay start --record
<name>`; `relay recordings` / `relay recordings show <name>`;
`relay replay <name> [--dry-run]` — verifies video first, then
replays the linked action script via the new shared
`phase6_cli::replay_script_report` (extracted from
`replay_command`; same policy choke point as a live run), plus
a sync table per step: `video_offset_ms` + nearest sync
(latest sample at most 1.5 s after the step — the sync thread
ticks once a second, so the snapshot's sync lands up to ~1 s
after fast mock steps; the earlier "nearest within 5 s" rule
was wrong because it picked a stale null sync 13 ms before the
steps over the real snapshot sync ~969 ms after). Video-only
replay (no linked script) exits 0 if the video verifies.

**3. Polish.** `cargo fmt --all -- --check` and `cargo clippy
--workspace --all-targets -- -D warnings` are clean (fixed a
`collapsible_if` in record.rs `append_video` and tests/relay.rs
`poll_manifest`, and a `question_mark` in serve.rs recorder
creation). File-size debt was **not** split: the biggest relay
files (`crates/remote/src/server.rs` ~1010 lines,
`crates/relay/src/control.rs` ~670, `crates/relay/src/serve.rs`
~615, `crates/relay/src/capture.rs` ~608,
`crates/windows/src/capture.rs` 982) stay as they are — a
mechanical split this late risks breaking verified behaviour
for no user-facing gain. Recorded as known debt for a 1.2
cleanup in docs/RELEASE.md and docs/RELAY_DECISIONS.md.

**4. Docs + migration.** New `docs/RELAY.md` (start/watch/
pause/stop/grant control/record/replay, policy settings,
viewer modes table, platform support, what is NOT verified).
`docs/MIGRATION.md` gained a 1.0 → 1.1 section (what changed,
what stayed the same, relay settings in policy.toml,
checklist). `docs/RELEASE.md` rewritten for 1.1 (see below).
`docs/PARITY.md` relay rows updated (LAN cert limit fixed,
recording added, R4 → R5). `docs/RELAY_DECISIONS.md` gained
an R5 note. README status → 1.1-ready. `docs/USAGE.md`
gained a Luna Relay pointer section; `skills/desktop.md`
stale "No live screen relay in this phase" line updated.

**5. Local 1.1 release.** Version bumped 1.0.0 → 1.1.0 in
`Cargo.toml` (workspace version + all path deps),
`crates/core/src/error.rs` `LUNA_VERSION`, `src/main.rs`
HELP, `sdks/python/pyproject.toml`,
`sdks/typescript/package.json` (+ `package-lock.json`).
Release binaries built, checksums generated and verified
(see below). Nothing published.

### Verification — exact commands + actual output

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/workspace/luna-desktop
cargo build --workspace --offline        # ok
cargo test --workspace --offline         # 254 passed, 0 failed
cargo clippy --workspace --all-targets --offline -- -D warnings   # clean
cargo fmt --all -- --check               # clean
```

New tests (+8 over R4's 246): 2 cert LAN SAN
(`lan_san_verifies_for_that_ip_and_not_for_another` — real
rustls handshake over loopback TCP with
`ServerName::IpAddress(198.19.0.2)` succeeds, `198.19.0.3`
fails, `localhost` still verifies;
`cert_regenerates_when_lan_san_missing_and_reuses_when_covered`),
4 recording unit (segments/events/manifest, duplicate/bad
name, secret redaction in events, probe honesty), 1 stream
recording (`recorded_stream_writes_playable_segment_and_manifest`
— manifest finalized, 1 segment, ffprobe h264 1280x720,
duration ≥ 2 s), 1 relay integration
(`relay_recording_replays_video_and_actions_in_sync` — record
start + relay `--record` + WSS watch + mock sample task while
watching + watcher disconnect → finalize → `recordings show`
video_verified + dry-run replay with 7-step sync table,
offsets non-decreasing, ≥5 steps with a snapshot + full replay
in a fresh home with recording+script copied, 7/7 steps pass).

### Measured performance (live demo, real test desktop)

Xvfb :0 1280x720, XFCE. Relay port 41211, recording
`r5video`, action recording `r5demo`. Node probe
(`/tmp/r5-measure.mjs`, ephemeral): two probe bugs found and
fixed in the probe itself, not the product — pair/watch replies
live at `msg.data.paired` / `msg.data.watching`, not
`msg.paired`; Node WebSocket delivers binary as Blob by
default (`ws.binaryType = 'arraybuffer'` needed). First demo
run's partial recording (33,527 bytes, 2 frames) was discarded;
demo restarted fresh.

- Picture delay (watch → first video chunk): **426 ms**;
  watch confirmed in 200 ms.
- 20.41 s watch: 121 binary messages, 3,662,412 video bytes =
  **172,082 bytes/s** (~168 KB/s, ~1.34 Mbit/s); 8 sync
  messages, 1 cursor message; ffprobe on saved stream: **h264,
  1280x720, 15/1 fps, 20.0 s**.
- Quality stats at end: frames 122, bytes 3,695,180, dropped 0,
  restarts 0, mode full, avg/max lag 0 ms.
- Control: take ok, viewer mouse-click round trips **[41, 3, 6]
  ms** (`input_path: relay-xtest`).
- Mock sample task while relaying: 7/7 steps ok. `relay pause`
  → mock click refused `ACTION_FAILED` ("Luna is paused
  (paused by host)"); `relay resume` → click works
  (`delivered_verified` on the correct snapshot
  `s3eq9hnevuorrx:e1` — an earlier click failed with
  `SNAPSHOT_NOT_FOUND` because the stale first-run id
  `s3km2prmy85sab` was used; my error, not a product bug).
- Undrained ladder (8 s, drain stalled): `QualityStats {
  frames: 5, bytes: 131831, dropped: 69, restarts: 3, stills: 0,
  mode: "still", avg_lag_ms: 100.0, max_lag_ms: 100, samples: 69 }`.
- `relay stop` → killed [68161, 68165]; `record stop` → 8 steps.
  `relay recordings show r5video`: video_verified true, h264
  1280x720, 20.6 s, events 10 (8 sync, 2 mask), action_script
  `r5demo`, finalized true.
- Dry-run replay: 8/8 steps, sync offsets 13733–13748 ms (task)
  and 47273 ms (post-resume click). Full replay in a fresh home:
  8/8 pass. Replay with FixtureApp denied: step 0
  `POLICY_DENIED` ("app FixtureApp is denied by the policy
  file"), stopped_at 0.
- `--public` session: binds 0.0.0.0, LAN IPv4 198.19.0.2, URL
  carries the LAN IP, `relay status` shows `public: true,
  lan_ip: 198.19.0.2`; `openssl x509` on the live cert:
  `DNS:localhost, IP Address:127.0.0.1, IP Address:198.19.0.2`.
  No relay/ffmpeg processes left afterwards.

### Release build + smoke (release binary)

```sh
cargo build --release --offline -p luna-desktop
# Finished `release` profile in 1m 02s
cargo build --profile release-ffi --offline -p luna-desktop-ffi
# Finished `release-ffi` profile in 18.17s
./target/release/luna-desktop --version   # luna-desktop 1.1.0
```

Checksums (`release/checksums.txt`, `sha256sum -c` → all OK):

```
160aca203e8806b23bf3baaa3ef98e5b678c409c381837cef163ac36055e46b2  target/release/luna-desktop
4dc160e40f3a81d54829a34be481101adb8765151eb56d55689e467a5907c170  target/release/luna-desktop-daemon
15fa9327d80493b2f76d41aa2667ff4af250ed342ac4ce4f66c08fc3c715281a  target/release-ffi/libluna_desktop_ffi.so
```

Release smoke (state roots `/tmp/luna-r5-rel-smoke*`,
`LUNA_DESKTOP_MOCK=1` unless noted): `--version` →
`luna-desktop 1.1.0`; `version` → envelope 1.0, 1.1.0, ABI 1;
`status` → accessibility denied, dbus absent; `doctor` →
overall `fail`, 15 checks. Mock flow: snapshot → click →
`delivered_verified` → `get` shows `element.activated: true`
(note: `activated` is nested under `data.element`, not
`data`). MCP v1 and v2: 75 tools each
(`desktop_snapshot` … `desktop_skills_search`).
Record → replay: sample task 7/7 in a fresh home, `record
stop` 12 steps, replay in a fresh home 12/12; `replay
--dry-run` ok. Skills generate `--app FixtureApp --version
1.0` → `skills/FixtureApp/1.0.md` (+ `latest.md`) with the
policy sentence. Daemon: start pid 76925, `key-down shift`
→ ok, held, `daemon status` held `['shift']`, stop ok, no
daemon left (without the mock env the real adapter honestly
refuses `key-down` with `PLATFORM_NOT_SUPPORTED`).
FFI (C driver `/tmp/ffi_smoke.c`): `ld_init(1)=0`,
`ld_init(2)=-1`, `ld_abi_major=1`, `version=1.1.0`, `status`
envelope ok, `ld_snapshot_exact` → `ACTION_NOT_SUPPORTED`,
`last_error` matches.
Relay on the release binary: `relay start` on the real test
desktop → serving, loopback, watch-only (ports 36001, 42397);
`relay status` → `active: true`, correct URL; `relay stop`
→ killed server + indicator (+ ffmpeg), no relay/ffmpeg
process left. `relay replay r5video --dry-run` in a fresh
home: ok, video verified, 8 steps, same sync offsets as the
debug run.

Two smoke-test methodology notes (not product bugs):
- Replaying a recording in the *same* home as the run that
  made it fails honestly: the mock tree is already mutated,
  so `type` appends "Tillie" onto "Tillie" and the verify
  step refuses it. Replaying in a fresh home passes 12/12.
- After a `relay start` foreground process is killed
  externally (`timeout 20`), `relay status` reports
  `active: false` while the spawned server is still alive
  (the liveness check follows the parent pid); `relay stop`
  still finds and kills the server. On a normal start →
  status → stop the status is correct. Recorded in
  docs/RELEASE.md as an observation, not a blocker.

### What is NOT done / NOT verified

- **macOS relay:** NOT DONE — no macOS test machine.
- **Windows live / cross-machine test (the plan's exit
  test):** NOT DONE — no Windows live rig; Tillie's device
  eac9466e352f was not contacted; nothing faked. Windows
  capture is implemented but has never captured a frame.
- **Real browser viewer:** NOT DONE — the page is served,
  the fMP4 stream is real and decodes, the page's JS is
  asserted by string in tests, but no browser rendered it
  or clicked its buttons here.
- **Live LAN watch:** NOT DONE — a same-VM TCP connection
  to the LAN IP is intercepted by this environment's egress
  gateway. The LAN SAN is verified by cert inspection +
  rustls handshake test, not by a live LAN watch.
- **File-size debt:** not split (see above) — recorded as
  known debt for a 1.2 cleanup.
- **No real published release:** nothing was published to
  npm or GitHub, and no signing key exists. 1.1.0 marks the
  code state, not a publication.

## Windows build — 2026-12-01 (Luna Desktop 1.1.0, first Windows package)

Target: x86_64-pc-windows-gnu, cross-compiled on this Linux VM.
Deliverable: ~/workspace/your_files/luna-desktop-windows/luna-desktop-1.1.0-windows-x86_64.zip (80 MB).

### Route used
- `rustup target list --installed` already had x86_64-pc-windows-gnu.
- No MinGW gcc on the VM, so installed it: `sudo apt-get update && sudo apt-get install -y gcc-mingw-w64-x86-64` (gcc-mingw-w64 13.2.0, x86_64-w64-mingw32-gcc 13-win32). That was the blocker named in the R4 notes.
- No MSVC available here, so the MSVC target was not attempted.

### Blocker found and fixed (committed)
- First `cargo build --release --target x86_64-pc-windows-gnu --bins` failed: the relay build script `crates/relay/build.rs` used `#[cfg(target_os = "linux")]`, but a build script is compiled for the *host*, so cross-compiling tried to build the X11 helpers (xpointer.c, needs X11/Xlib.h) with the MinGW compiler. Fixed by deciding the target from the `TARGET` env var instead (`if target.contains("linux")`). Linux build unaffected: `cargo test --workspace --offline` afterwards still 254 passed, 0 failed.

### Commands and results
- `cargo build --release --target x86_64-pc-windows-gnu --bins` → OK (warnings only, pre-existing). luna-desktop.exe 2.7 MB, luna-desktop-daemon.exe 387 KB.
- `cargo build --profile release-ffi --target x86_64-pc-windows-gnu -p luna-desktop-ffi` → OK. The plain release profile fails for FFI by design (crate requires panic="unwind"; use the release-ffi profile). luna_desktop_ffi.dll 2.2 MB.
- `file` on all three: PE32+ executable (console) x86-64 (DLL for the FFI). `file` on ffmpeg.exe/ffprobe.exe: PE32+ x86-64.
- ffmpeg bundled: FFmpeg 9.1 essentials build from www.gyan.dev (`ffmpeg-release-essentials.zip`, 114 MB), SHA-256 verified against the published hash b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd (matched exactly). ffmpeg.exe + ffprobe.exe included (106 MB each).
- Zip: `luna-desktop-1.1.0-windows-x86_64.zip`, 80 MB, contains luna-desktop.exe, luna-desktop-daemon.exe, luna_desktop_ffi.dll, ffmpeg.exe, ffprobe.exe, README-WINDOWS.txt, checksums.txt.
- Verification: fresh extract of the zip, `sha256sum -c checksums.txt` → all 6 files OK; `file` on all 5 binaries → PE32+ x86-64.
- Wine: not installed; not installed for this (per task). No Windows run was attempted here.

### What remains unverified — honest
- These .exe files were cross-compiled on Linux and have NEVER run on Windows. Tillie's test is the first live Windows run. Windows capture (GraphicsCapture/DXGI/GDI) has never captured a frame; the relay viewer has never been opened in a real browser on Windows; `doctor` on Windows has never been run.
- Nothing published, nothing signed. Tillie's Windows device eac9466e352f was not contacted; she runs the test herself.
