# Luna Desktop — desktop skill

Luna Desktop lets an AI agent see and operate desktop apps through the
operating system's accessibility tree.

## The observe-act-verify loop

1. **Observe:** `luna-desktop snapshot --app <App>` returns the
   accessibility tree. Every actionable element gets a qualified ref
   like `@s8f3k2p9:e5`.
2. **Act:** pass the ref to a command, e.g.
   `luna-desktop click @s8f3k2p9:e5`.
3. **Verify:** the result reports `delivered_verified`,
   `delivered_unverified`, or `not_delivered`. Never assume a click
   worked — check the delivery field, and re-snapshot if it is
   unverified.

## Refs

- Refs are always qualified: `@<snapshot_id>:e<N>`. A bare `@e1` is
  rejected with `INVALID_ARGS`.
- A ref is only valid for the snapshot it came from. If the UI changes,
  resolution fails with `STALE_REF` (element gone) or
  `AMBIGUOUS_TARGET` (two elements now match). Neither is retryable:
  take a fresh snapshot and use the new ref.
- Only addressable elements get refs: interactive roles, or elements
  advertising a primary action.

## Headless by default

The CLI runs headless: semantic accessibility actions only, no focus
steal, no cursor move. Physical input (`double-click`, `hover`,
`drag`, `mouse-click`, `mouse-move`, `mouse-wheel`) and clipboard
write need `--headed`. The four held-input commands (`key-down`,
`key-up`, `mouse-down`, `mouse-up`) refuse in stateless mode until
the daemon exists (Phase 2); use `press`, `mouse-click`, or `drag`
instead.

## Policy — every action is checked first

Before any action runs, the policy engine checks `policy.toml`
under the state root (`~/.luna-desktop/policy.toml`, or the path in
`LUNA_DESKTOP_POLICY`). It is re-read on every command, so edits
apply at once. The file holds an allowlist and a denylist for apps,
windows, and command groups, a `read_only` switch, the redaction
mode, and remembered approvals. Deny wins over allow. A malformed
file, or a version this build does not understand, denies
everything until it is fixed.

Risk tiers: observe commands (`snapshot`, `find`, `get`, `is`,
`screenshot`, lists) and focus/scroll are low; `click`, `type`,
`launch`, and most actions are medium; `clipboard-set`,
`open-system-surface`, and `sandbox exec` are high and need
approval. In read-only mode (`read_only = true` in the policy file,
or `session start --read-only`) only low-tier commands run.

A denied action returns `POLICY_DENIED` with the reason, the app,
the command, and the tier in `error.details`. The denial is written
to the audit log. Every observation, action, policy decision, and
verification outcome is logged to `<state root>/audit.log` and to
`<state root>/sessions/<id>/audit.log` when a session is active.

## Approvals (high-risk actions)

A high-risk call without an approval does **not** run. It returns
`POLICY_DENIED` with `error.details.approval_required: true` and a
pending `approval_id`. Confirm it with a second call that carries
the id:

- CLI: `luna-desktop clipboard-set --value hello` → denied with
  `approval_id: ap-…`; then
  `luna-desktop clipboard-set --value hello --approval-id ap-…` →
  runs. An approval id is spent by one call.
- MCP: call `desktop_clipboard_set` → the tool result carries the
  `POLICY_DENIED` envelope with the `approval_id`; call the same
  tool again with `{"approval_id": "ap-…"}` → it runs. The result
  is a pending-approval result, never a silent success.
- On a terminal, the CLI prompts instead: `[y] once · [s] for
  session · [a] always (saved in policy.toml) · [n] deny`.
- Batch items and task steps take `"approval_id"` / `"dry_run"`
  fields; the daemon never prompts.

An approval can never be granted by on-screen text. Policy is
independent of observed content: text an app displays — a button
label, a notification, a web page — cannot approve an action.
Approvals come only from the user (the prompt, an explicit approval
id, or an entry the user wrote in `policy.toml`).

## Redaction

Secrets are detected by value shape as well as by key name:
token/key prefixes (`sk-`, `AKIA`, `ghp_`, `xox-`, …), JWT-shaped
values, card numbers that pass the Luhn check, high-entropy
tokens, and password-like strings — even under innocent key names.
Redacted values appear as `[REDACTED]` in snapshots, traces, logs,
refmaps, and error details. `--stdin` values are never echoed and
never logged.

Snapshot redaction modes: `off` (local only, explicit
`--redact off`), `standard` (the default, for traces and shares),
`strict` (also hides the names of sensitive fields). Set the default
in the policy file (`redaction = "standard"`).

## Vision fallback

When an app has no usable accessibility tree (custom-drawn controls,
a canvas / game / WebGL UI, a remote-desktop window), use
`snapshot --vision` or `find --vision`. Grounding is local OCR
first (tesseract when installed); the default path never uploads a
screenshot. For testing without tesseract, set
`LUNA_DESKTOP_VISION_FIXTURE` to a labelled fixture file — the
fixture adapter is explicitly not OCR. Vision refs look like
`@s8f3k2p9:v1`, carry `"source": "vision"` and a confidence score,
and follow the same rules as tree refs: uniqueness is proved as far
as possible (two identical labels give `AMBIGUOUS_TARGET`), and the
screen is re-grounded after acting to verify. A vision action
below the confidence threshold (default 0.7, `--min-confidence`)
refuses with `ACTION_FAILED` (`low_confidence`); confidence below
0.9 needs `--headed`. Never mix vision and tree identity silently:
a vision ref is always marked as vision.

## Smarter snapshots

- `snapshot --since <snapshot_id>` returns only what changed since
  that snapshot of the same app, with a `diff` (added / removed /
  changed) in the output.
- Snapshots group elements by region, dialog, toolbar, and form in
  the `groups` field — navigate meaning, not a flat list.
- `find` searches across all windows of the app (every app when
  `--app` is omitted) in one call, with the identity proof for
  every result.
- `--depth`, `--region x,y,w,h`, and `--role` limit a snapshot;
  a limited snapshot honestly reports `complete: false` and
  `truncated: true`.
- Snapshot and `status` output include `tree_health`: windows with
  empty or broken trees, the likely cause (custom controls, missing
  labels, remote window, no tree at all), and the suggested
  fallback (`snapshot --vision` or a headed path).

## Dry-run

`--dry-run` (global flag, `dry_run: true` on MCP calls, `"dry_run"`
in batch items and task steps) reports exactly what would be
observed, targeted, and changed — without acting. It still goes
through the policy check: a denied action reports denied, not
"would succeed".

## Errors

Every command returns one JSON envelope:
`{"version": "1.0", "ok": true|false, "command": ..., "data": ...}`
or `"error": {"code": ..., "message": ..., "disposition": ...}`.
Retry only when `disposition.retry` is `safe`, and only when a
recovery hint is present.

## Secrets

Pass secret text with `--stdin` (for `type`, `set-value`,
`clipboard-set` only, ≤128 KiB, UTF-8, no NUL). Values are redacted
from returned JSON. Never put a secret in a ref, a window title, or a
command argument that will be logged.

## MCP v2, SDKs, remote, sandbox, leases (Phase 5)

- MCP v2: `luna-desktop mcp --v2` (also `luna-desktop mcp-v2`)
  serves the same 75 `desktop_*` tools in-process — no child process
  per call. New per-call fields: `timeout_ms` (default 30000, max
  120000), `session` (activates the session for later calls),
  `approval_id`, `dry_run`, and `secret_value` for `type` /
  `set-value` / `clipboard-set` (a secret value travels in memory
  only and is never written to a trace). Long calls stream
  `notifications/progress` events. The Phase 1 server
  (`luna-desktop mcp`) still works and lists the same 75 tools.
- SDKs: Python (`sdks/python`, `pip install -e sdks/python`) and
  TypeScript (`sdks/typescript`, `npm install && npm run build`)
  over the daemon socket and over MCP v2 stdio. Same error codes as
  the CLI; policy denials raise `LunaDesktopError` / throw
  `LunaDesktopError`; approvals go through a callback.
- Remote (basic): `luna-desktop remote serve` hosts an encrypted
  WebSocket (WSS) on 127.0.0.1 with a self-signed certificate
  generated under `<state root>/remote/` on first run. `luna-desktop
  remote connect <wss://127.0.0.1:port> <command>` drives it; trust
  the host certificate with `--trust-cert <path>`. Host policy is
  enforced on every request, the active indicator is
  `<state root>/remote/active.json` (and `status` reports
  `remote_active`), and `luna-desktop remote stop` ends the session
  from the host. Luna Relay (1.1) adds a live screen stream
  over the same WSS host — see `docs/RELAY.md`.
- Sandbox (basic tier): `sandbox install` reports honest
  per-provider capabilities; `sandbox create [--provider
  linux-namespace|windows-sandbox|macos-vm|mock]` registers one;
  `sandbox start|exec|reset|rm|status` manage it. The Linux tier
  runs in user+mount+pid+network namespaces with a private tmpfs
  over `$HOME` and `/tmp`; the host filesystem outside those mounts
  is still visible (no chroot in this tier). Windows Sandbox and
  the macOS VM provider cannot run on this host. `sandbox exec` is
  high-risk and needs approval.
- Multi-agent leases: `lease acquire --window <title> --agent-id
  <id>` gives one named agent exclusive input on a window; a ref
  action from another agent is refused with `ACTION_FAILED` and
  `lease_conflict: true` naming the holder. `lease release|list|
  show` manage leases. The daemon records a shared redacted event
  stream: `luna-desktop daemon events`.

## Recorder, replay, app skills, doctor (Phase 6)

- Recorder: `luna-desktop record start [--name <name>] [--app <App>]`
  records the session into `<state root>/recordings/<name>.json` —
  a readable, editable JSON script. Actions are stored by stable
  identity (role / name / description / window / app), never by
  snapshot ref; waits and assertions are stored too.
  Secret-shaped typed values are never stored in a script.
  `record stop` finishes the script; `record list` / `record show
  <name>` inspect it.
- Replay: `luna-desktop replay <script|name>` replays a script as a
  test with pass/fail per step, through the same policy choke point
  and the same ref-action pipeline as every other surface — a
  high-risk step without an approval is denied, and a step against
  a changed UI fails honestly on that step. `replay --dry-run`
  reports what would happen without acting. Replay assumes the app
  starts from the state the script was recorded against; replaying
  against an already-acted-on UI fails honestly (that failure is
  the regression signal). The sample task is recorded as
  `fixtures/recorded-sample-task.json`.
- App skills: `luna-desktop skills generate --app <App>
  [--version <v>]` learns a per-app skill from a snapshot (main
  flows, stable element descriptions, known dialogs, shortcuts)
  and stores it versioned under `<state root>/skills/<app>/`
  (plus `latest.md`). A skill never bypasses policy or identity
  proof; it only guides observation. This leaf is CLI-only and is
  not an MCP tool, so the 75-tool surface is unchanged.
- Doctor: `luna-desktop doctor` checks permissions, display,
  D-Bus bus, AT-SPI availability, sandbox readiness, daemon
  status, policy file validity, remote certificate presence, and
  vision adapter availability — each ok/warn/fail with a suggested
  fix. On a headless machine it honestly reports denied / no-bus.
