# Luna Desktop — usage guide (1.0)

Computer use for AI agents: see and operate desktop apps
through the OS accessibility tree, with a vision fallback
when an app has no tree. Every command prints one JSON
envelope; exit 0 is success, 1 is a structured error, 2 is
an argument error. There is no `--json` flag — JSON is the
only output.

```sh
cargo build --release -p luna-desktop
./target/release/luna-desktop status
./target/release/luna-desktop version
```

State lives under `~/.luna-desktop` (or
`$LUNA_DESKTOP_HOME`). Use `LUNA_DESKTOP_MOCK=1` to drive
the built-in FixtureApp mock adapter instead of a real
desktop — that is how every example in this guide can be
tried on a headless machine.

## The loop: observe, act, verify

```sh
export LUNA_DESKTOP_MOCK=1

# 1. Observe: snapshot the app. Refs are qualified with the
#    snapshot id; a bare @e1 is rejected.
./target/debug/luna-desktop snapshot --app FixtureApp -i
# {"ok":true,"command":"snapshot","data":{"snapshot_id":"s...","refs":3,...}}

# 2. Act on a ref.
./target/debug/luna-desktop click @s...:e1
# {"ok":true,"command":"click","data":{"delivery":"delivered_verified",...}}

# 3. Verify: re-read the element. Every state-changing action
#    already re-reads it after acting and reports
#    delivered_verified / delivered_unverified / not_delivered —
#    never an unconditional success flag.
./target/debug/luna-desktop get @s...:e1
# {"ok":true,"command":"get","data":{"element":{"activated":true,...}}}
```

If the element changed between snapshot and action, the
ref goes stale (`STALE_REF`, not retryable); if two
elements match the saved identity, the target is ambiguous
(`AMBIGUOUS_TARGET`). Take a fresh snapshot and try again —
never guess a ref.

Other observations: `find --text Submit` (cross-window
search, refs stored so results are actionable), `is
@...:e3 --checked`, `screenshot`, `list-surfaces`,
`list-apps`, `list-windows`, `list-displays`,
`list-notifications`.

### Snapshot extras (Phase 4)

```sh
# Only what changed since a snapshot (same app only).
luna-desktop snapshot --app FixtureApp --since s...
# Limit a snapshot; a filtered snapshot honestly reports complete:false.
luna-desktop snapshot --app FixtureApp --depth 2 --role button
# Vision fallback when the tree is empty or broken.
luna-desktop snapshot --app CanvasApp --vision
# Vision refs look like @s...:v1, carry a confidence score,
# refuse below --min-confidence (default 0.7), and need
# --headed below 0.9.
```

## Acting

```sh
luna-desktop type @s...:e2 --value Tillie
luna-desktop check @s...:e3
luna-desktop toggle @s...:e3
luna-desktop press Enter
luna-desktop wait --wait-for @s...:e1
```

Headless by default. Physical-only commands
(`double-click`, `triple-click`, `hover`, `drag`,
`mouse-click`, `mouse-move`, `mouse-wheel`) and clipboard
write need `--headed`. Held input (`key-down`, `key-up`,
`mouse-down`, `mouse-up`) refuses in stateless mode and
works via the daemon.

```sh
# Dry-run any single action: what would be observed,
# targeted, and changed — without acting. A denied action
# reports denied, not "would succeed".
luna-desktop --dry-run click @s...:e1
```

Values for `type`, `set-value`, and `clipboard-set` come
from `--value`, `--text`, or `--stdin` (≤128 KiB, UTF-8,
no NUL). They are never echoed back in JSON.

## Policy, approvals, redaction

Policy lives in `~/.luna-desktop/policy.toml` (created with
a commented default on first run). Default tiers: observe =
low, act = medium, delete / send / purchase / system = high
(needs approval). `clipboard-set`, `open-system-surface`,
and `sandbox exec` are high-risk.

```sh
# High-risk without approval: POLICY_DENIED + approval id.
luna-desktop --headed clipboard-set --value hello
# {"ok":false,"error":{"code":"POLICY_DENIED",...,"details":{"approval_required":true,"approval_id":"ap-..."}}}
# Second call with the id (or answer the terminal prompt).
luna-desktop --headed --approval-id ap-... clipboard-set --value hello
```

Pre-approve in `policy.toml` (deny wins over allow;
remembered `[[approve]]` entries are written only on an
explicit "always" answer). `session start --read-only`
starts a read-only session. Every decision is written to
`audit.log` (and the session's `audit.log` when one is
active), redacted before it is written. Values are
redacted by value — secret-shaped strings, JWTs,
Luhn-valid card numbers — under innocent key names too.
`--redact off` shows raw values (explicit, local only).

## Sessions, trace, daemon

```sh
luna-desktop session start --id run-1
luna-desktop --session run-1 snapshot --app FixtureApp
luna-desktop trace show            # JSONL trace + metrics
luna-desktop trace export          # export.html (redacted)

luna-desktop daemon start          # long-lived daemon
luna-desktop daemon status         # held keys/buttons, active session
luna-desktop key-down shift        # held input, via the daemon
luna-desktop daemon stop           # releases held input
```

The CLI delegates to the daemon when it is running
(`LUNA_DESKTOP_DAEMON=1` requires it, `=0` disables it,
unset auto-detects). The daemon holds one adapter, so the
mock tree, sessions, held input, and metrics persist
across invocations. If the daemon is killed, the next
start recovers: held keys/buttons are released, in-flight
actions are reported `unknown` in `daemon/recovery.json`,
and the active session resumes.

## Tasks, recording, replay

```sh
# A task file is observe-act-verify steps (see
# fixtures/sample-task.json). The loop retries only when
# retry is "safe", re-snapshots + re-resolves by identity
# on STALE_REF, and stops with the full trace on failure.
luna-desktop task run --steps fixtures/sample-task.json

# Record a session into an editable JSON script. Actions
# are stored by stable identity (role/name/description/
# window/app), never by snapshot ref; waits and assertions
# are stored too. Secret-shaped typed values are not stored.
luna-desktop record start --name checkout --app MyApp
luna-desktop snapshot --app MyApp
luna-desktop click @s...:e1
luna-desktop record stop            # -> recordings/checkout.json
luna-desktop record list
luna-desktop record show checkout

# Replay as a test, with pass/fail per step. Replay goes
# through the same policy choke point and the same
# ref-action pipeline as a live command — a high-risk step
# without an approval is denied, and a step against a
# changed UI fails honestly on that step.
luna-desktop replay checkout
luna-desktop replay --dry-run checkout   # report without acting
```

Replay assumes the app starts from the state the script
was recorded against. Replaying against an already-acted-on
UI fails honestly (for example, typing "Tillie" twice gives
"TillieTillie" and the verify step reports the mismatch).
That failure is the regression signal, not a bug: replay
the script against a fresh app state, or against a new app
version to catch UI regressions.

## App skills

```sh
# Learn a per-app skill from a snapshot: main flows (one
# per window), stable element descriptions, known dialogs,
# shortcuts (honestly "none observed" — the tree does not
# report them). Stored versioned per app version.
luna-desktop skills generate --app FixtureApp --version 1.0
# -> skills/FixtureApp/1.0.md (+ latest.md)
luna-desktop skills list   # built-in skills + generated app skills
```

A generated skill is markdown you can edit and share by
copying the file. It never bypasses policy or identity
proof; it only guides observation.

## Doctor

```sh
luna-desktop doctor
# {"overall":"fail","summary":{"ok":4,"warn":3,"fail":3},
#  "checks":[{"id":"accessibility","status":"fail",
#             "detail":"...","fix":"..."}, ...]}
```

Checks permissions, display, D-Bus bus, AT-SPI
availability, sandbox readiness, daemon status, policy
file validity, remote certificate presence, and vision
adapter availability — each ok/warn/fail with a suggested
fix. On a headless machine it honestly reports denied /
no-bus instead of faking ok.

## MCP

```sh
# v1: child-process model, 75 desktop_* tools.
luna-desktop mcp
# v2: in-process, streaming progress, per-call timeout_ms,
# real sessions, secret_value arguments never logged/traced.
luna-desktop mcp --v2
```

Both serve the same 75 tool names. `skills generate` is
CLI-only and is not an MCP tool, so the tool count is
unchanged. `sandbox exec` output is passed through
verbatim. See `skills/desktop.md` for the full MCP surface,
including the approval flow (`approval_id` argument).

## SDKs, remote, sandbox, leases

```sh
# Python / TypeScript SDKs in sdks/ (daemon socket + MCP v2).
python3 sdks/python/examples/basic.py
npm --prefix sdks/typescript run example

# Remote: encrypted WebSocket, host-side policy, active
# indicator, host-side stop. Plain ws:// is refused; the
# host cert must be trusted explicitly.
luna-desktop remote serve --port 0
luna-desktop remote connect wss://127.0.0.1:PORT snapshot --app FixtureApp
luna-desktop remote stop

# Sandbox: honest per-provider capabilities.
luna-desktop sandbox install
luna-desktop sandbox create --provider linux-namespace --network isolated
luna-desktop sandbox exec <id> -- <command>   # high-risk: needs approval

# Leases: one named agent owns a window's input.
luna-desktop --agent-id agent-a lease acquire --window "FixtureApp — Main"
```

## Batch

```sh
# Sequential, same dispatch; nested batch, sandbox, and
# cursor-overlay are rejected inside batch.
luna-desktop batch --file batch.json
```

## FFI

`libluna_desktop_ffi`, ABI major 1, `ld_*` names.
`ld_init(1)` succeeds; any other major fails. Build with
`cargo build --profile release-ffi -p luna-desktop-ffi`
(`panic = "unwind"`). See `skills/ffi.md`.

## Luna Relay (1.1)

Live screen watching over the same encrypted WebSocket
remote, watch-only by default. `relay start` streams H.264
fMP4 and serves a viewer page; watchers pair once and get a
1-hour watch link; control is a separate timed host grant
(`relay grant`), never bundled with a watch link. Host
pause/stop: `relay pause` / `relay resume` / `relay stop`.
Recording (off by default): `relay start --record <name>`;
replay picture + actions in sync: `relay replay <name>`.
Full guide: `docs/RELAY.md`. Migration 1.0 → 1.1:
`docs/MIGRATION.md`.
