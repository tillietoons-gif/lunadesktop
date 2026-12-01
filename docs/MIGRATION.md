# Migrating from agent-desktop to Luna Desktop

Luna Desktop 1.0 is a from-scratch reimplementation of
vercel-labs/agent-desktop (source commit e3d65c25, shipped
binary v1.3.1), built from the reverse-engineering report and
the plan in `agent-desktop-clone-plan.pdf`. It keeps the
original's behaviour where it matters — the same 61 commands,
the same 75 MCP tools, the same envelope shape and error
codes — and adds the safety, daemon, vision, remote, and
productivity layers the original does not have. Nothing was
copied from the original's code: the design and the
ref/identity model are kept, the implementation is new.

## At a glance

| | agent-desktop | Luna Desktop 1.0 |
|---|---|---|
| Binary | `agent-desktop` | `luna-desktop` |
| Commands | 61 commands | 61 commands, same names |
| MCP tools | 75 `desktop_*` tools | 75 `desktop_*` tools, same names |
| Envelope version | 2.6 (shipped v1.3.1) / 2.7 (source) | 1.0 (a new product, not a continuation) |
| State root | `~/.agent-desktop` | `~/.luna-desktop` |
| C library | `libagent_desktop_ffi`, `ad_*`, ABI 7 | `libluna_desktop_ffi`, `ld_*`, ABI 1 |
| Skills | 6 built-in skills | 6 built-in skills, rewritten for Luna Desktop |
| Policy | none (no allowlist) | TOML policy engine, approvals, redaction, audit log |
| Daemon / held input | none (4 commands refuse in stateless mode) | daemon enables all 61 commands |
| Vision fallback | none | local OCR first, labelled vision refs |
| Remote | not supported | encrypted WebSocket, host-side policy |
| Sandbox | macOS VM only | Linux namespace + Windows Sandbox + macOS VM |
| Recorder / replay | none | `record` / `replay`, scripts under `recordings/` |
| App skills | none | `skills generate --app <App>` |
| Doctor | none | `luna-desktop doctor` |

## Command mapping

All 61 commands have the same names and the same argument
shapes in both tools. There is no rename to learn:

- Observe (6): `snapshot`, `find`, `get`, `is`, `screenshot`,
  `list-surfaces`
- Act on a ref (16): `click`, `double-click`, `triple-click`,
  `right-click`, `type`, `set-value`, `clear`, `focus`,
  `select`, `toggle`, `check`, `uncheck`, `expand`,
  `collapse`, `scroll`, `scroll-to`
- Keyboard & mouse (10): `press`, `hover`, `drag`,
  `mouse-move`, `mouse-click`, `mouse-wheel`, `key-down`,
  `key-up`, `mouse-down`, `mouse-up`
- Apps & windows (12): `launch`, `close-app`, `list-apps`,
  `list-windows`, `list-displays`, `focus-window`,
  `resize-window`, `move-window`, `minimize`, `maximize`,
  `restore`, `open-system-surface`
- Notifications (4): `list-notifications`,
  `dismiss-notification`, `dismiss-all-notifications`,
  `notification-action`
- Clipboard (3): `clipboard-get`, `clipboard-set`,
  `clipboard-clear`
- Wait (1): `wait`
- Sessions (3): `session`, `trace`, `cursor-overlay`
- Sandboxes (1): `sandbox`
- System (5): `status`, `permissions`, `version`, `batch`,
  `skills`

The 4 held-input commands (`key-down`, `key-up`,
`mouse-down`, `mouse-up`) refused in the original's
stateless mode with "unavailable in stateless mode". In Luna
Desktop they still refuse in stateless mode — and work once
the daemon is running (`luna-desktop daemon start`). That is
how all 61 commands become operational.

The 11 original global flags work the same
(`--trace`, `--trace-strict`, `--session`, `--agent-id`,
`--headed`, `--wait-for`, `--wait-for-gone`,
`--wait-timeout`, `-v`/`--verbose`, `--debug`,
`--screenshot`). Luna Desktop adds `--dry-run` and
`--approval-id` (Phase 3). The environment variables
`LUNA_DESKTOP_SESSION`, `LUNA_DESKTOP_AGENT_ID`, and
`LUNA_DESKTOP_HOME` replace the original's equivalents
under the new name.

## Envelope version: 2.6 / 2.7 vs 1.0

Every command returns one JSON envelope:

```json
{"version": "1.0", "ok": true, "command": "snapshot", "data": {...}}
```

The original shipped envelope version 2.6 (2.7 in source);
Luna Desktop uses 1.0 because it is a new product, not a
continuation of the original's version line. **Check
`envelope.version == "1.0"`**, not `>= 2.6`. Everything else
about the envelope is the same: exit 0 success, 1 structured
error, 2 argument/parse error; the same 17 error codes
(`PERM_DENIED`, `ELEMENT_NOT_FOUND`, `APP_NOT_FOUND`,
`ACTION_FAILED`, `ACTION_NOT_SUPPORTED`, `STALE_REF`,
`AMBIGUOUS_TARGET`, `WINDOW_NOT_FOUND`,
`PLATFORM_NOT_SUPPORTED`, `TIMEOUT`, `INVALID_ARGS`,
`NOTIFICATION_NOT_FOUND`, `SNAPSHOT_NOT_FOUND`,
`SANDBOX_NOT_FOUND`, `POLICY_DENIED`, `APP_UNRESPONSIVE`,
`INTERNAL`); the same delivery/retry disposition
(`delivered_verified` / `delivered_unverified` /
`not_delivered`, retry `safe` / `unsafe`); refs are still
`@<snapshot_id>:e<N>`, bare `@e1` is still rejected, and
there is still never an unconditional success flag.

## State root: ~/.agent-desktop vs ~/.luna-desktop

State lives under `~/.luna-desktop` by default
(`LUNA_DESKTOP_HOME` relocates it), where the original used
`~/.agent-desktop`. The layout inside is the same shape:
`snapshots/<id>/refmap.json` (1 MiB cap, newest 128 kept,
pruned to 96), `sessions/<id>/`, trace files, and the same
0600-file / 0700-directory hygiene with atomic writes.

To migrate: **do not copy `~/.agent-desktop` over
`~/.luna-desktop`**. Snapshot refs from the old tool point
at old snapshot ids and are stale by construction; take
fresh snapshots with Luna Desktop. Copy nothing except, if
you want it, your own notes. The new files are
`policy.toml` (the policy file — see below),
`audit.log`, `approvals.json`, `recordings/`,
`skills/<app>/`, `daemon/`, `remote/`, and `leases.json`.

## FFI: ad_* vs ld_*, ABI 7 vs 1

The C library is `libluna_desktop_ffi`, ABI major **1**,
with the `ld_` prefix — not `ad_`, not ABI 7. `ld_init(1)`
succeeds; `ld_init(7)` (or any other major) fails, by
design: the two libraries are not interchangeable, and a
caller built against one must not silently load the other.
Function names are renamed `ad_*` → `ld_*` (`ld_version`,
`ld_status`, `ld_snapshot`, `ld_click`, `ld_type_text`,
`ld_clipboard_get` / `ld_clipboard_set`, `ld_list_apps`,
`ld_list_windows`, `ld_screenshot`, `ld_wait`,
`ld_list_notifications`, `ld_last_error`,
`ld_free_string`, `ld_handle_open` / `get` / `close`).
The two "exact" entry points (`ld_snapshot_exact`,
`ld_click_exact`) deliberately refuse with
`ACTION_NOT_SUPPORTED`: a C caller cannot supply capture
proof. Build the FFI with the `release-ffi` profile
(`panic = "unwind"`); it refuses to build under
`panic = "abort"`.

## MCP tool names: identical

All 75 MCP tool names are identical: `desktop_snapshot`,
`desktop_click`, … `desktop_skills_search`. A client that
listed 75 tools against agent-desktop lists the same 75
against Luna Desktop's `luna-desktop mcp` (child-process
model, as the original) and against `luna-desktop mcp --v2`
(in-process, with streaming progress, per-call
`timeout_ms`, real sessions, and `secret_value` arguments
that are never logged or traced). The v2 additions are
additive fields in the tool schemas; no tool was renamed
or removed.

## The one new visible behaviour: policy prompts

The only behaviour an existing agent will notice without
asking for it is policy. Luna Desktop has a policy engine;
agent-desktop had no allowlist at all.

- Default tiers: observe = low, act = medium, delete / send
  / purchase / system = high (needs approval). `clipboard-set`,
  `open-system-surface`, and `sandbox exec` are high-risk.
- A high-risk call without an approval returns
  `POLICY_DENIED` with `approval_required: true` and a pending
  approval id. Re-run with `--approval-id <id>` (or
  `approval_id` over MCP, batch, or a task step), or answer
  the prompt on a terminal (`[y]` once, `[s]` session,
  `[a]` always, `[n]` deny).
- Pre-approval lives in `~/.luna-desktop/policy.toml`:
  allow/deny apps, windows, and command groups (deny wins),
  `read_only` mode, and remembered `[[approve]]` entries.
  The file is created with a commented default on first run.
  A malformed file, or an unsupported version, fails closed:
  every action is denied until it is fixed.
- An approval is never grantable by on-screen text. Policy is
  independent of observed content.
- Values are redacted by value (not just by key name) in
  snapshots, traces, and the audit log, and secret-shaped
  values are never written to disk by the mock adapter.

If an existing flow suddenly gets `POLICY_DENIED`, that is
the policy engine working, not a regression: approve the
action once, for the session, or always in `policy.toml`.

## New commands (no original equivalent)

These are additions, not replacements. The 61-command list
and the 75 MCP tools are unchanged by them:

- `luna-desktop daemon start|stop|status|events|metrics|subscribe`
  — the daemon (held input, persistent sessions, task loop).
- `luna-desktop task run --steps <file>` — the built-in
  task loop (observe-act-verify, safe retry, stale-ref
  recovery).
- `luna-desktop record start|stop|list|show` and
  `luna-desktop replay <script> [--dry-run]` — record a
  session into an editable JSON script and replay it as a
  test with pass/fail per step.
- `luna-desktop skills generate --app <App> [--version <v>]`
  — generate a per-app skill from a snapshot, stored
  versioned under `skills/<app>/`. (CLI-only; not an MCP
  tool, so the 75-tool surface is unchanged.)
- `luna-desktop doctor` — one-run host check
  (permissions, display, D-Bus, AT-SPI, sandbox, daemon,
  policy, remote cert, vision).
- `luna-desktop remote serve|connect|stop` — encrypted
  WebSocket remote mode under host policy.
- `luna-desktop lease acquire|release|list|show` —
  multi-agent input leases.
- `luna-desktop mcp --v2` — in-process MCP v2.

## What does not migrate

- Snapshot ids and refs: take fresh snapshots.
- Sessions and traces under `~/.agent-desktop`: the formats
  are the same shape but the ids belong to the old tool.
- Sandbox state: the original's macOS VM sandbox does not
  transfer; Luna Desktop's sandbox registry starts empty.
- Anything that depended on the absence of policy: audit
  your flows for high-risk actions and pre-approve them in
  `policy.toml` before switching over.

## Checklist

1. Install Luna Desktop 1.0 (see `docs/RELEASE.md` — this
   release is local, not published; there are no signed
   installers yet).
2. Run `luna-desktop doctor` and fix what it reports.
3. Run `luna-desktop status` and `luna-desktop version`
   (expect envelope `1.0`, `luna-desktop 1.0.0`).
4. Take a fresh snapshot of your app; confirm the refs and
   the `delivered_verified` flow you rely on.
5. Pre-approve high-risk actions in `policy.toml` if your
   flows need them unattended.
6. Point MCP clients at `luna-desktop mcp` (or `--v2`);
   confirm `tools/list` still returns 75 tools.
7. Rebuild C callers against `libluna_desktop_ffi`, ABI 1,
   `ld_*` names.
