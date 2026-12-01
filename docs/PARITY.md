# Luna Desktop — parity matrix (Phases 2–6, E2)

Every command group crossed with macOS / Windows / Linux.

Statuses: `supported`, `headed-only`, `not-supported`,
`untested-here`. A macOS/Windows cell that says `supported` still
carries `untested-here` until a live rig runs it — "supported"
there means "implemented from the spec", not "verified live".
Linux cells distinguish the mock adapter (verified on this VM)
from the real adapter (fails closed on this headless VM: no D-Bus
session bus, no AT-SPI, no Wayland session).

This file must match the table in `crates/core/src/parity.rs`;
`tests/parity.rs` asserts that.

| Group | macOS | Windows | Linux |
|---|---|---|---|
| Observe (snapshot, find, get, is, screenshot, list-surfaces) | supported — untested-here | supported — untested-here | supported (mock); denied on headless VM |
| Act on a ref (click, type, set-value, check, toggle, focus, ...) | supported — untested-here | supported — untested-here | supported (mock); denied on headless VM |
| Keyboard & mouse (press, hover, drag, mouse-move, mouse-click, mouse-wheel) | headed-only — untested-here | headed-only — untested-here | headed-only; mock supports press/mouse-click |
| Held input (key-down, key-up, mouse-down, mouse-up) | supported via daemon — untested-here | supported via daemon — untested-here | supported via daemon (mock verified) |
| Apps & windows (launch, list-apps, list-windows, focus, resize, ...) | supported — untested-here | supported — untested-here | supported (mock); denied on headless VM |
| Notifications (list, dismiss, action) | supported — untested-here | supported — untested-here | supported (mock); denied on headless VM |
| Clipboard (get, set, clear) | headed-only for write — untested-here | headed-only for write — untested-here | supported (mock); write needs --headed |
| Wait (wait-for, wait-for-gone) | supported — untested-here | supported — untested-here | supported (mock polling); D-Bus signals untested |
| Sessions (session start/list/end/show, daemon activation) | supported — untested-here | supported — untested-here | supported (daemon verified) |
| Trace & cursor overlay | supported — untested-here | supported — untested-here | supported (trace); Wayland overlay not live-tested |
| Sandboxes (create, list, start, stop, exec, destroy, show, status) | not-supported | not-supported | supported (namespace tier); mock verified |
| System (status, permissions, version, batch, skills) | supported — untested-here | supported — untested-here | supported |

## Luna Relay — per-platform capabilities (R5)

The same rows `doctor` (`relay_platforms`) and `relay status`
(`capabilities`) report — the single source is
`crates/core/src/relay_caps.rs`, so this table, doctor, and
status cannot drift apart. "Implemented — untested-live" means
the code exists and compiles for that target but has never run
on a real machine of that platform here.

| Platform | Capture | Encoder | Status |
|---|---|---|---|
| Linux | ffmpeg x11grab (X11) | ffmpeg + libx264 (H.264 fMP4) | working — live-tested on the R0 test desktop (R1–R5) |
| Windows | WinRT GraphicsCapture (Direct3D11 frame pool) — primary; DXGI duplication via ffmpeg `ddagrab` — fallback; GDI via ffmpeg `gdigrab` — last resort | ffmpeg + libx264 (H.264 fMP4) | implemented — untested-live (R4) |
| macOS | not implemented | ffmpeg + libx264 (would apply) | not-done |

Relay serving (WSS host, pairing, links, policy choke point,
audit log, viewer control) is platform-neutral code and is the
same on Linux and Windows: on Windows the relay session is
driven through the same `serve_relay` + `RelayStream`, with the
capture swapped behind the `VideoCapture` trait
(`crates/relay/src/capture.rs`) and the host indicator as a
Win32 message box instead of xmessage. The Windows indicator
has no Stop button in R4 (informational only); the host stops
the relay with `relay stop` / `relay takeover`.

LAN reach (`--public`, R4): binds 0.0.0.0, URLs carry the LAN
IPv4, the bind is audited and shown on the indicator; watching
still needs pairing + a live token, and no public tunnel is
ever created. Default is still loopback-only. **R5 fix:** the relay certificate now carries the LAN IPv4
as an IP SAN (`ensure_cert_with_sans`, marker in
`remote/cert-sans.json`), so a strict TLS client verifying
the LAN IP succeeds — verified by a rustls handshake test
and `openssl x509` on a live `--public` session. The cert is
regenerated (loudly, on stderr) when a `--public` session
asks for a LAN SAN the current cert does not carry; loopback
sessions never trigger a regeneration. A same-VM TCP
connection to the LAN IP is still intercepted by this
environment's egress gateway, so a live LAN watch from
another machine is NOT DONE.

Recording (R5): `relay start --record <name>` records the
session's fMP4 video (one segment per capture run) + a
redacted timestamped event timeline + a manifest under
`<root>/relay/recordings/<name>/`; `relay replay` verifies
the video decodes and replays the linked action script
through the same policy choke point as a live run, with each
step lined up against the video timeline. Recording is
host-enabled per session and off by default. Masks are viewer
overlays, not burned into the video.

**What R5 did not verify (the plan's exit test):** the
cross-machine live test — Luna here driving Tillie's Windows
desktop on a real task while she watches live, pauses it, and
stops it, with the whole run in the audit log — is NOT DONE.
No Windows live rig exists in this environment, Tillie's
Windows device was not contacted (read-only Clideos tools do
not allow installs, shell, or file writes), and no Windows
frame has ever been captured through the R4 code. The Windows
row stays "implemented — untested-live" until that test runs
on a real Windows machine.

## Reasons

- **Observe / Act on a ref / Apps & windows / Notifications / Wait /
  System (macOS, Windows):** No macOS or Windows live rig exists
  in this environment; implemented from the spec, never run live
  here.
- **Act on a ref (Windows):** Retained element tokens implemented
  and unit-tested; UIA dispatch requires a Windows host and is not
  live-verified here.
- **Keyboard & mouse (macOS, Windows):** Physical input needs
  `--headed`; no live rig exists here.
- **Keyboard & mouse (Linux):** Physical input needs `--headed`;
  mock adapter verified here, real input needs a headed session.
- **Held input (macOS, Windows):** No live rig exists here.
- **Held input (Linux):** Daemon holds keys/buttons; verified end
  to end against the mock adapter. Real-device held input needs a
  headed session.
- **Observe / Act / Apps & windows / Notifications (Linux):** Mock
  adapter verified here; real adapter fails closed on this headless
  VM (no D-Bus session bus).
- **Clipboard (macOS, Windows):** Write needs `--headed`; no live
  rig exists here.
- **Clipboard (Linux):** Mock adapter verified here; write needs
  `--headed`.
- **Wait (Linux):** Mock polling verified here; the D-Bus signal
  subscription path needs a desktop session.
- **Sessions (macOS):** Session files are platform-neutral, but the
  daemon socket transport is a Unix-socket stub on non-Linux hosts;
  not run here.
- **Sessions (Windows):** Session files are platform-neutral, but
  the daemon socket transport is a named-pipe stub on Windows; not
  run here.
- **Sessions (Linux):** Session start activates the session for
  daemon callers; crash resume verified in daemon unit tests.
- **Trace & cursor overlay (macOS, Windows):** No live rig exists
  here.
- **Trace & cursor overlay (Linux):** Trace JSONL verified here;
  Wayland cursor overlay path is implemented and gated on Wayland
  detection, but no Wayland session exists on this VM.
- **Sandboxes (all):** Phase 5 wired the Linux namespace tier
  (verified here: guest uid 0, only `lo`, files gone after
  `reset`); Windows Sandbox is a `.wsb` config generator plus
  capability reporting and the macOS VM provider is capability
  reporting only — neither was ever run here.
- **System (Linux):** `status`/`permissions` report the headless VM
  honestly (accessibility denied, no D-Bus bus); batch and skills
  verified here.

## Phase 3–6 updates

These layers are platform-neutral code exercised on this VM
against the mock adapter and the headless Linux adapter only;
no macOS/Windows live run exists for any of them.

- **Policy, approvals, redaction, audit, dry-run (Phase 3):**
  engine, tiers, and the single choke point are verified here
  (mock + headless Linux). Policy against real apps is
  unverified; approval expiry is by construction, not
  adversarially tested.
- **Vision + smart snapshots (Phase 4):** vision refs,
  confidence thresholds, diffs, grouping, cross-window
  `find`, tree health — verified here with the fixture
  adapter. Real OCR was never run (tesseract is not
  installed here); vision on a real desktop is unverified.
- **MCP v2, SDKs, remote, leases (Phase 5):** in-process MCP
  v2 (same 75 tools), Python/TypeScript SDKs, WSS remote
  with host policy, input leases — verified here against
  the mock adapter. No live screen relay; remote is
  loopback-only request/response; no Windows desktop was
  ever driven remotely.
- **Recorder / replay / app skills / doctor (Phase 6):**
  record/replay round trip and the changed-tree regression
  failure verified here on the mock adapter; skills
  generation verified against FixtureApp; doctor verified
  here (overall `fail`: accessibility denied, no D-Bus
  bus, no display — honestly reported, not faked ok).
  Recorded flows have not been replayed on macOS or
  Windows, and no live desktop was used for any of it.

## What "untested-here" means

This VM is a headless Linux box: no D-Bus session bus, no AT-SPI,
no Wayland session, no tesseract. macOS and Windows live rigs do
not exist in this environment. Nothing in the macOS/Windows
columns was run live, and this matrix says so in every cell rather
than claiming parity that was never exercised. Closing that gap
needs real Mac / Windows machines before 1.0.
