# Luna Desktop — roadmap: what each phase actually delivered

The plan (`agent-desktop-clone-plan.pdf`) set out Phases 0–6.
This file records what each phase really built, with the
honest gaps. `BUILD_LOG.md` is the per-phase evidence
(commands run, actual output, failures found and fixed).

## Phase 0 — Foundations (done 2026-11-29)

Decisions locked in `DECISIONS.md`: Luna Desktop, binary
`luna-desktop`, Apache-2.0, remote = encrypted WebSocket,
vision = local OCR first with pluggable grounding, policy =
TOML at `~/.luna-desktop/policy.toml`, basic remote stays
in 1.0. Build spec written (`docs/SPEC.md`). Honest gap
recorded up front: this VM is headless Linux (no D-Bus
session bus, no AT-SPI, no tesseract); macOS/Windows live
rigs do not exist here.

## Phase 1 — Parity MVP (done 2026-11-29)

61 commands, 75 MCP tools (child-process model), FFI
(`libluna_desktop_ffi`, ABI 1, `ld_*`), envelope 1.0 with
all 17 error codes, snapshot-qualified refs with capture
proof (Unique / Twins / Unproven), strict resolution
(`STALE_REF` / `AMBIGUOUS_TARGET` / `TIMEOUT`), sessions,
trace, headless/headed policy, mock FixtureApp adapter.
19 tests. Gap: daemon, policy engine, vision not built;
macOS/Windows scaffolds only; real AT-SPI not implemented.

## Phase 2 — Daemon + platform parity (done 2026-11-29)

Daemon (`luna-desktop-daemon`, Unix socket, crash
recovery), held input via the daemon (all 61 commands
operational), session activation for daemon/MCP, built-in
task loop (observe-act-verify, safe retry, stale-ref
recovery), trace metrics, Windows retained element tokens,
Linux Wayland capability paths + portal capture, macOS
native ScreenCaptureKit path (no `screencapture`
shell-out), parity matrix (`docs/PARITY.md`, tested).
48 tests. Gap: no live macOS/Windows/AT-SPI/Wayland runs;
a 20+ step task run was not done (sample task is 7 steps).

## Phase 3 — Safety (done 2026-11-29)

Policy engine (TOML, tiers, allow/deny, remembered and
session approvals, read-only mode), the single policy
choke point every surface goes through, interactive
approval prompts, value-based redaction, audit log,
`--dry-run` for single actions. 97 tests. Gap: policy
checked only against the mock adapter and the headless
Linux adapter; approval TTL/adversarial guessing not
tested.

## Phase 4 — Vision + smart snapshots (done 2026-11-29)

Vision refs (`@s...:v<N>`, confidence, thresholds 0.7 /
0.9 headed), tesseract adapter (fails closed when
absent) + labelled fixture adapter, snapshot diffs
(`--since`), semantic grouping, cross-window `find`,
token budgets (`--depth` / `--region` / `--role`), tree
health (N9), vision metrics, trace export diff view.
125 tests. Gap: no real OCR run (tesseract not installed
here, deliberately); vision on a real desktop unverified;
no-tree fixture task not run end to end.

## Phase 5 — Ecosystem (done 2026-11-29)

MCP v2 (in-process, streaming, per-call timeout, real
sessions, safe secrets — same 75 tool names), Python and
TypeScript SDKs, encrypted WebSocket remote mode
(host-side policy, active indicator, host stop), Linux
namespace sandbox tier + Windows Sandbox / macOS VM
capability reporting, multi-agent input leases, shared
redacted event stream, secret-leak fix in mock persistence.
140 tests. Gap: no live screen relay; remote is
loopback-only request/response; the Phase 5 exit criterion
(an agent on Linux driving a Windows desktop, host
watching and stopping it) is not met — no Windows rig,
no screen relay; MCP v2 timeout cannot interrupt a
dispatch already in progress.

## Phase 6 — Productise, release 1.0 (done 2026-11-29)

- **Recorder / replay / dry-run (N4):** `record
  start|stop|list|show` records a session into an editable
  JSON script (actions by stable identity, waits,
  assertions; secret-shaped values are never stored);
  `replay <script>` replays it as a test with pass/fail per
  step through the same policy choke point and ref-action
  pipeline; `replay --dry-run` and single-action
  `--dry-run` report without acting. The sample task
  (`fixtures/sample-task.json`) is recorded as
  `fixtures/recorded-sample-task.json` and replays 7/7
  green on a fresh mock tree; replay against a changed
  tree fails honestly at the changed step.
- **App skills generation (N7):** `skills generate --app
  <App>` learns a per-app skill from a snapshot (flows,
  stable element descriptions, known dialogs, shortcuts),
  stored versioned per app version under
  `skills/<app>/`, user-editable, shareable as markdown. A
  skill never bypasses policy or identity proof — stated
  in every generated skill and enforced in code.
- **Doctor (N10):** `luna-desktop doctor` checks
  permissions, display, D-Bus, AT-SPI, sandbox, daemon,
  policy file, remote cert, and vision — each ok/warn/fail
  with a fix. On this headless VM it honestly reports
  fail (accessibility denied, no bus, no display).
- **Docs + migration guide:** `docs/USAGE.md`,
  `docs/MIGRATION.md` (agent-desktop → Luna Desktop:
  command mapping, envelope 2.6/2.7 vs 1.0, binary and
  state-root renames, FFI `ad_*`/ABI 7 vs `ld_*`/ABI 1,
  identical MCP tool names, policy prompts as the only
  new visible behaviour, pre-approval in `policy.toml`),
  `docs/PARITY.md` updated for Phases 3–6,
  `docs/RELEASE.md`, `README.md` at 1.0-ready.
- **Release 1.0 (local, NOT published):** version 1.0.0,
  release CLI + release-ffi builds, asserted asset list
  with SHA-256 checksums (`release/checksums.txt`),
  smoke runs on every built binary. No npm publish, no
  GitHub release, no signing with a real key — and no
  signed installers or package-manager coverage yet.
- **Cleanup:** `dispatch.rs`, `server.rs`, `task.rs`
  split where safe; `cargo fmt` clean; all tests green.
  See `BUILD_LOG.md` Phase 6 for exactly what was split
  and what remains over 400 lines.

## 1.x (not in 1.0)

From the plan's scope discipline and the gaps above:
live screen relay for remote mode; signed installers and
Scoop / Homebrew / winget coverage with verified
auto-update and rollback (the rest of N10); remote host
reachable from another machine (beyond loopback); live
macOS / Windows / AT-SPI test rigs and the live first-task
test per OS; real-OCR vision runs; clipboard image/file
support; a 20+ step task run; MCP v2 timeout that can
interrupt a dispatch in progress. The plan's 1.0 exit
criteria that need live rigs — a recorded flow replaying
as a passing test on all three OSes, an agent on one OS
driving a desktop on another, a canvas/no-tree task via
vision on a real desktop — are not met on this VM and are
not claimed here.
