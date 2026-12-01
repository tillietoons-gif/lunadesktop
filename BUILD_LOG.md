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
