# Luna Relay — R0 decisions

Locked 2026-11-30 (Phase R0: Decisions + real test desktop). These are
the five decisions the Luna Relay plan (`~/workspace/your_files/luna-relay-plan/luna-relay-plan.pdf`,
p. 14) required R0 to lock, plus the test-desktop setup that supports
them. Nothing in this document claims anything is built: the relay
itself (capture, encoder, viewer, control) is R1–R5 work and is not
built yet. Where a decision was verified by a live test, the test and
its numbers are recorded; where it is a policy choice, the reason is
recorded.

## (a) Video codec: H.264 (libx264 via ffmpeg subprocess), MJPEG fallback

**Decision:** the relay encodes with **H.264, via libx264 through an
ffmpeg subprocess**. The transport framing (fragmented MP4 vs Annex B
over WSS) is decided in R1; the codec decision is H.264. **MJPEG/JPEG
frames are the documented fallback** for slow links — and, per the
plan, the sharp-still fallback (a still image refreshed on every Luna
action) for very slow links.

**Why — measured, not assumed.** On 2026-11-30, against the real R0
test desktop below (Xvfb :0, 1280x720, an xfce4-terminal window open):

```sh
ffmpeg -f x11grab -video_size 1280x720 -framerate 15 -i :0 -t 5 \
  -c:v libx264 -preset veryfast -pix_fmt yuv420p /tmp/relay-h264-test.mp4
ffprobe /tmp/relay-h264-test.mp4
```

Result: `codec_name=h264`, 1280x720, 15/1 fps, duration 5.000000 s,
57,564 bytes, 88.19 kb/s (1 I-frame, 19 P, 55 B). The file was decoded
back to a 1280x720 PNG to prove it plays. ffmpeg here is 8.1.2 with
libx264, libx265, libvpx/VP9 and mjpeg encoders all listed.

Fallback test, same desktop:

```sh
ffmpeg -f x11grab -video_size 1280x720 -framerate 10 -i :0 -t 3 \
  -c:v mjpeg -q:v 5 /tmp/relay-mjpeg-test.avi
```

Result: `codec_name=mjpeg`, 1280x720, 10/1 fps, duration 3.000000 s,
3,150,706 bytes — about **55× larger than the H.264 capture** for a
shorter clip. That size gap is the reason MJPEG is the fallback, not
the primary: on a slow link it is the thing that eats the connection
the plan warns about. H.264 also plays natively in every browser, so
the viewer needs no install — the plan's codec criterion.

**Scope note:** the R0 test used ffmpeg's x11grab as a *test rig* to
prove the codec works on a real desktop. The R1 capture path is
Luna's own (per the plan: platform adapters, never a shell-out to a
screenshot tool); whether R1 keeps an ffmpeg-subprocess encoder or
moves to a native encoder is an R1 decision, but the codec stays
H.264 unless a capture test proves otherwise.

## (b) Default link expiry: 1 hour

**Decision:** watch and control links expire by default **1 hour**
after issue. A link is **renewable during a live session** (the host
renews it; expiry never silently extends itself), and the default is
**settable in `policy.toml`** (relay settings live in the same TOML
policy file as everything else in Luna). After expiry the link is
dead; a leaked link cannot start a new session (pairing is a separate
step, R2).

**Why:** the old screen-relay tunnel is the cautionary tale — one
public link, no expiry, full control for whoever held it. One hour is
long enough to watch a real task and short enough that a leaked link
dies on its own. Renewable-while-live avoids killing a session
mid-task; settable-in-policy keeps the host in control of the default.

## (c) Public reachability: off by default

**Decision:** the relay starts reachable only locally (loopback / local
network / through Luna remote). Making it reachable from the public
internet is a **deliberate, per-session, host-approved choice**, never
the silent default, and while it is on the host indicator shows it.

**Why:** same lesson as (b). A public viewer link is a standing
invitation to watch (and, if control is ever granted, to act on) a
real desktop. It must be a choice the host makes for one session,
visible on the real desktop while it lasts — not a default, not
inherited from a previous session.

## (d) Control grant: never bundled with a watch link

**Decision:** a watch link lets someone **look** (and pause/stop Luna,
which every mode allows). Control — clicking or typing from the viewer
— is a **separate, timed grant the host approves**, never bundled with
a watch link, revocable instantly by the host, and always routed
through Luna's policy check, redaction and audit log like any other
action. There is no side door for the viewer.

**Why:** watching and controlling are two different permissions, and
confusing them is exactly how the old tunnel failed (anyone with the
link could control the desktop). A viewer who only needs to watch
must never silently hold control, and a control grant must have an
expiry so it cannot outlive the session it was granted for.

## (e) Recording: off unless the host turns it on

**Decision:** relay recording is **off by default**. The host turns it
on for a session if they want it, and recordings follow **Luna's
redaction rules** (value-based redaction, audit-logged). A relay
session can then be recorded as video lined up with Luna's action
trace and replayed as a test (R5).

**Why:** a recording is a permanent copy of a live desktop — secrets
on screen, not just in logs. The host decides per session whether
that copy exists at all, and when it does, the same redaction that
protects Luna's logs protects the recording.

## Test desktop (R0 rig)

The relay is tested against a real desktop, not the headless session
and not only the mock adapter.

- **What:** Xvfb `:0` at 1280x720x24 + XFCE session under
  `dbus-run-session`, managed by `scripts/test-desktop.sh`
  (`start` / `stop` / `status` / `restart`). State (pid files,
  session env, logs) in `~/.luna-desktop/test-desktop/`.
- **Verified 2026-11-30:** Xvfb pid 6992, xfce4-session pid 7001,
  xfwm4 pid 7036, X socket `/tmp/.X11-unix/X0` present, an
  xfce4-terminal window open (confirmed in the `xwininfo -root -tree`
  listing), and a single-frame x11grab producing a 1280x720 PNG
  (143,417 bytes). The desktop was **left running** at the end of R0.
- **Restore after a VM replacement:** the script lives under home
  (`~/workspace/luna-desktop/scripts/`) and survives a replacement;
  the system packages do not. Reinstall them first
  (`sudo apt install -y xvfb xfce4 xfce4-terminal dbus-x11 ffmpeg`),
  then re-run `scripts/test-desktop.sh start` and confirm with
  `scripts/test-desktop.sh status`. Full steps in `scripts/README.md`.
- **Two fixes found while standing it up (recorded, not hidden):**
  1. `startxfce4` tries to start its own X server via `xinit`
     (missing here) and exits — so the script launches
     `xfce4-session` directly under the already-running Xvfb.
  2. `DISPLAY` was not exported into the dbus-run-session child
     (`xfce4-session: Cannot open display: .`) — the script now
     exports `DISPLAY=:0` before exec.
- **Limits:** this is a virtual (Xvfb) desktop, not a physical one.
  It proves capture, encoding and window management on a real X
  session; it does not prove anything about a physical display, a
  Wayland session, Windows, or macOS. Those need their own rigs in
  R1/R4/R5. No public tunnel was created for it, and it must never
  be tunnelled.

## Doctor relay checks (R0)

`luna-desktop doctor` gained four relay checks
(`crates/core/src/doctor.rs`), added as failing checks first:

| Check | Honest state in R0 |
|---|---|
| `relay_capture` | fail with no DISPLAY; warn when a display is reachable but Luna capture (R1) is not built |
| `relay_encoder` | ok — ffmpeg + libx264 verified present (the R0 codec test) |
| `relay_viewer` | fail — no relay session is active; the viewer is R1 work |
| `relay_test_desktop` | ok when the R0 test desktop is running (pid + X socket), fail otherwise |

One new integration test (`doctor_reports_relay_checks_honestly` in
`tests/phase6.rs`) locks those statuses in the headless test env.

## R1 note — transport framing: fragmented MP4 over WSS (2026-11-30)

**Decision (R1):** video travels as **fragmented MP4 (fMP4) over the
existing encrypted WebSocket**, one binary message per ffmpeg stdout
read. ffmpeg emits `-f mp4 -movflags
frag_keyframe+empty_moov+default_base_moof`, so the init segment
(ftyp + moov) goes out first and every keyframe (1 s GOP at 15 fps)
starts a new fragment.

**Why, over Annex B:** fMP4 is what a browser's Media Source
Extensions accepts directly — the viewer plays H.264 live with
`MediaSource` + `SourceBuffer` and no install, which is the plan's
codec criterion. Annex B would have needed a remuxer (or a
`<video>` element fed a stream it cannot take) before MSE could
play it. The R1 viewer was verified receiving fMP4 over a real WSS
connection and decoding it with ffprobe (h264 1280x720); Annex B
was not built, so there is no A/B measurement to report — the
choice rests on MSE compatibility, not on a size comparison.

**What R1 also decided, while building:**

- **One capture per watcher.** The relay factory spawns one ffmpeg
  per `relay.watch` client. Fan-out (one capture, many viewers) is
  later work; with one viewer at a time this is correct, just
  wasteful if many watch at once.
- **Cursor position is a real XQueryPointer read** (tiny C helper
  in the relay crate, libX11), polled every 500 ms and sent as
  `relay.cursor` JSON only when it moves. On non-Linux, or when the
  display cannot be opened, the position is "unknown" — never
  invented. x11grab also draws the real cursor into the video
  itself, so the picture and the overlay agree.
- **Viewer page on the same port, two ways in.** The relay server
  peeks at the first byte: TLS (0x16) goes through the rustls
  handshake and then dispatches WebSocket-upgrade vs plain GET
  (HTTPS viewer); anything else is served as plain HTTP on
  loopback. The video is always WSS; the page itself is static.
  A first visit needs the self-signed cert trusted, same as
  `remote` (the browser will warn).
- **Window capture works, with one gotcha found live:** x11grab
  `-window_id` grabs the window fine, but libx264/yuv420p refuses
  odd sizes ("width not divisible by 2") — the demo terminal was
  817x485. R1 rounds window sizes down to even (xwininfo, 816x484
  here) and forces `-vf scale=trunc(iw/2)*2:trunc(ih/2)*2` on every
  capture, so odd windows encode instead of failing silently.
- **Indicator text must be plain ASCII, manually wrapped.**
  xmessage under the C locale renders the UTF-8 em-dash as mojibake
  (`â\200\224`) and does not wrap long lines (they are cut off).
  The R1 indicator text is ASCII with explicit newlines; verified
  readable in a streamed frame.
- **Host stop from the indicator is exit code 101.** xmessage's
  single button is "Stop relay:101"; the server watches the child
  and, on 101, removes the active indicator and exits 0. Any other
  close of the window is logged and the relay keeps running — the
  active indicator file remains the source of truth.
- **What R1 did not change:** R0 decisions (a)–(e) stand untouched.
  No pairing or links (R2), no control channel at all (a viewer
  sends no binary the server acts on; `relay.watch` is the only
  relay command), no recording, no public reachability, 1-hour
  link expiry still an R2 concern (there are no links yet).

## R4 note — Windows capture, LAN reach, test teardown (2026-12-01)

- **Windows capture (primary: WinRT GraphicsCapture).**
  `crates/windows/src/capture.rs`: a `GraphicsCaptureItem`
  for the primary monitor (or one HWND, when `--window` gives
  one) via `IGraphicsCaptureItemInterop` (`CreateForMonitor` /
  `CreateForWindow`), a `Direct3D11CaptureFramePool` (2
  buffers, BGRA), each frame read back through a staging
  texture to CPU BGRA and piped to the same ffmpeg + libx264
  fMP4 encoder Linux uses (`-f rawvideo -pix_fmt bgra` in),
  so the transport is identical on both platforms. Fallbacks,
  same shape as the Linux capture: DXGI Desktop Duplication
  via ffmpeg `ddagrab`, then GDI via `gdigrab`. The relay
  drives it behind a new `VideoCapture` trait
  (`crates/relay/src/capture.rs`: `start_platform_capture`,
  `capture_ready`); `RelayStream`, the WSS host, pairing,
  links, policy choke point and audit log are unchanged and
  platform-blind. `relay start` on a platform with no route
  (macOS) fails closed before binding. Cursor: real
  `GetCursorPos` on Windows. Indicator: Win32 message box
  (informational in R4 — no Stop button; stop via `relay stop`
  / `relay takeover`). `relay stop` kills pids with taskkill
  on Windows, `kill` elsewhere.
- **LAN reach (`--public`) is real now.** It already bound
  0.0.0.0 in R2, but the URLs, the active indicator and the
  link all still said 127.0.0.1, so a LAN watcher could not
  use them. R4: the session URL / viewer URL / link carry the
  LAN IPv4 (`lan_ipv4()` in the remote crate, UDP-connect
  trick against TEST-NET-1), the bind is audited
  (`session-start … public=true lan_ip=…`) and shown on the
  host indicator ("LAN-VISIBLE THIS SESSION"), and `relay
  status` reports `public` + `lan_ip`. Pairing + a live watch
  token still gate watching; the default is still
  loopback-only; no public tunnel is ever created. Known
  limit: the relay certificate only names `localhost` /
  `127.0.0.1`, so a strict TLS client verifying the LAN IP
  will fail until the cert carries the LAN SAN (R5 work); a
  browser watcher clicks through the same self-signed warning
  as on loopback. Verified here by the kernel socket table
  (`/proc/net/tcp`: `--public` binds 0.0.0.0, default binds
  127.0.0.1) — a same-VM HTTP GET to the LAN IP cannot prove
  it in this environment because the egress gateway
  intercepts non-loopback TCP.
- **Test teardown (R3 flag, fixed).** `tests/support/mod.rs`:
  `RelayServerGuard` owns the server child and stops it on
  Drop (`relay stop`, then kill, then kill of any ffmpeg /
  indicator pids the indicator still names) — on the happy
  path, on an early return, and on a panic. All live tests in
  `tests/relay.rs` and `tests/relay_control.rs` start servers
  through it; the old `stop_server` helpers are gone. The
  three R3 leftover servers (pids 20955, 21040, 21303) were
  already gone when R4 started (no luna-desktop / ffmpeg /
  xmessage processes found), and none remain after the R4
  suite. A second wart found while verifying: `RelayStream`'s
  Drop re-writes `stats.json` at scope end, so the undrained
  test's temp home was recreated after its `remove_dir_all` —
  the test now drops the stream before removing the home.
- **Capability reporting.** `crates/core/src/relay_caps.rs`
  is the single capability table (Linux working / live-tested,
  Windows implemented — untested-live, macOS not-done);
  `doctor` reports it as `relay_platforms` (and
  `relay_capture` is now platform-aware: ok/warn/fail by
  platform) and `relay status` reports it as `capabilities`
  plus `platform`. `which()` in doctor now splits PATH on
  `;` on Windows.
- **What R4 did not verify.** No Windows frame has ever been
  captured through this code and no Windows live rig exists
  here; the cross-machine live test (Luna here driving
  Tillie's Windows desktop while she watches) is NOT DONE,
  and Tillie's device was not contacted. The `windows` crate
  cross-checks clean for `x86_64-pc-windows-gnu`; the relay
  crate's own Windows cross-check is blocked by its
  dependency `aws-lc-sys`, whose build script needs
  `x86_64-w64-mingw32-gcc` (not installed; a system package,
  not installed in R4) — so the relay crate's small
  `cfg(windows)` call sites are reviewed but not
  compile-verified for Windows. No real browser watched the
  viewer in R4 either (same as R3).

## R3 note — viewer control: how it is decided, not just built (2026-12-01)

- **A watch link is never a control link, enforced in code:**
  a relay connection accepts `relay.*` commands only. A raw
  Luna command (`{"command": "click"}`) over the relay socket is
  refused — R2 left that side door open and R3 closed it.
- **Control is a second, timed, host-issued grant** (`relay
  grant`, default 300 s from `[relay] control_grant_secs`), never
  bundled with pairing or the watch token. It expires on its own;
  the host revokes it (`relay revoke`) or takes over
  (`relay takeover`) instantly.
- **While a viewer holds control, Luna waits:** the session
  pauses Luna (task loop blocks, dispatch refuses Luna's own
  actions) and the viewer holds the input lease visibly as
  `viewer:<device>`. The holder is exempt from its own pause so
  it can act. Hand-back / take-over restore the pause Luna had
  before, so a pre-existing host pause is not silently cleared.
- **Viewer actions go through Luna's policy choke point:**
  ref and dispatch-only actions through normal dispatch (same
  `authorize`, same approval store); coordinate actions through
  dispatch first, with the relay's own XTest driver only as a
  fallback when the adapter honestly cannot do the action —
  because Luna's Linux adapter implements no input ops
  (PERM_DENIED, no AT-SPI). A `POLICY_DENIED` never falls back
  to XTest. High-risk actions still need an approval.
- **Pointing is not control:** a paired watcher may point with
  no grant, because a point never acts. **Masking is not
  hiding:** the video shows what the screen shows; masks are
  viewer overlays over bounds the tree identifies, and where
  there is no tree the viewer is told masking is unavailable.

---

## R5 — recording, replay, and the LAN cert (Luna 1.1)

- **Recording is host-enabled, off by default.** `relay start
  --record <name>` records the session's fMP4 video (one
  segment file per capture run, since a ladder restart emits a
  new init segment), a redacted timestamped event timeline
  (`events.jsonl`, epoch ms — the same clock as the action
  trace, via `recorded_at_ms` on every recorded step), and a
  manifest rewritten every ~5 s so a killed server still
  leaves a readable one (`finalized: false` until a clean
  stop). The first watcher stream claims the recorder; later
  watchers stream live but do not record. Masks are viewer
  overlays, not burned into the video — the manifest says so.
- **Replay shows picture + actions in sync and goes through
  the same policy choke point as a live run.** `relay replay
  <name>` verifies the video decodes first, then replays the
  linked action script (`record start` name active during the
  session) with a per-step `video_offset_ms` sync table; a
  replay against a denied app fails at step 0 with
  `POLICY_DENIED`. A recording with no linked script replays
  video-only. The sync rule is "latest sample at most 1.5 s
  after the step" — the sync thread ticks once a second, so a
  step's snapshot sync lands up to ~1 s after a fast mock
  step; "nearest within 5 s" was wrong (it picked a stale null
  sync 13 ms before the steps over the real snapshot sync
  ~969 ms after).
- **LAN cert SAN (R4's known limit, fixed in R5).**
  `ensure_cert_with_sans(root, extra_sans)` adds the LAN IPv4
  as an IP SAN when a `--public` session asks for it, recorded
  in `remote/cert-sans.json`; a cert already covering the SANs
  is reused, one that does not is regenerated — loudly, on
  stderr — only when extra SANs are requested, so
  loopback-only sessions never trigger a regeneration and
  clients trusting an old cert must re-trust. Verified with a
  rustls handshake test (IP succeeds, another IP fails,
  `localhost` still verifies) and `openssl x509` on a live
  `--public` session.
- **File-size debt — not split.** The biggest relay files
  (`crates/remote/src/server.rs` ~1010 lines,
  `crates/relay/src/control.rs` ~670,
  `crates/relay/src/serve.rs` ~615,
  `crates/relay/src/capture.rs` ~608,
  `crates/windows/src/capture.rs` 982) were not split in R5:
  a mechanical split this late in the release risks breaking
  the verified behaviour for no user-facing gain. Recorded
  as a known debt for a 1.2 cleanup, not as done.
- **Measured on loopback, 1280x720 @ 15 fps (R5 live demo):**
  picture delay 426 ms; 172,082 bytes/s (~1.34 Mbit/s); 0
  dropped, 0 restarts, mode Full, 0 ms drain lag over 20 s;
  viewer click round trips 3–41 ms; stalled drain steps the
  ladder Full → Reduced → Low → Still on its own.
