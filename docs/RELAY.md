# Luna Relay — user guide (1.1)

Luna Relay streams a live desktop as H.264 video over Luna's
existing encrypted WebSocket remote, with a viewer page Luna
serves itself. It is the Luna 1.1 addition to Luna Desktop 1.0:
everything in 1.0 works the same, and the relay is off unless
the host starts it.

**The one rule that governs the whole feature:** watch-only by
default. A watch link lets someone look (and pause/stop Luna,
which every mode allows). Control — clicking or typing from the
viewer — is a separate, timed grant the host approves, never
bundled with a watch link, revocable instantly by the host, and
always routed through Luna's policy check, redaction, and audit
log like any other action. There is no side door for the viewer.

## Quick start (Linux, X11 test desktop)

On the host (the machine whose desktop is watched):

```sh
# Start a relay on loopback only (the default). The host gets a
# one-time 6-character pairing code on stderr.
luna-desktop relay start --port 0

# Watchers pair with that code once, then get a watch token:
#   {"command": "relay.pair", "code": "<code>", "device_id": "<their id>"}
#   {"command": "relay.watch", "token": "<token>"}
# Or the host issues a watch link (1 hour by default):
luna-desktop relay link

# Stop it any time:
luna-desktop relay stop
```

The viewer page is served on the same port (plain HTTP on
loopback, HTTPS with the same self-signed cert as remote). The
viewer shows LIVE / FROZEN (no frame for > 2 s) / PAUSED /
ENDED, a cursor dot, and a highlight box over the element Luna
is working on (from the latest snapshot; a dashed amber box +
"STALE" when a newer snapshot exists).

## Starting: options

```sh
luna-desktop relay start [--port N] [--display :0] [--size WxH]
  [--fps N] [--window <id>] [--slow] [--public] [--record <name>]
```

| Flag | Meaning |
|---|---|
| `--port N` | Port to bind (`0` = any free port). Default `0`. |
| `--display :0` | X display to capture (Linux). Defaults to `$DISPLAY`. |
| `--size WxH` | Capture size. Default `1280x720`. |
| `--fps N` | Capture frame rate, 1–60. Default `15`. |
| `--window <id>` | Capture one window (decimal or `0x` hex X id) instead of the whole screen. Odd sizes are rounded down to even (libx264 needs even dimensions). |
| `--slow` | Start already degraded (Reduced rung) — for exercising adaptive quality without a slow network. |
| `--public` | Bind 0.0.0.0 (LAN) for this session only. The viewer URL then carries the LAN IPv4, the bind is audited and shown on the host indicator, and watching still needs pairing + a live token. Default is loopback-only. There is no public tunnel, ever. |
| `--record <name>` | Record this session (see below). Off by default. |

While a session is live the host sees it three ways: the
on-screen indicator window on the real desktop (Linux:
xmessage with a "Stop relay" button; Windows: an informational
message box — stop with `relay stop`), `<root>/relay/active.json`,
and `relay status`. `relay status` also reports pause state,
live control, adaptive-quality stats, platform capabilities,
and the recording name when one is active.

`relay start` refuses to bind on a platform with no capture
route (macOS today) before anything binds, with a plain reason.

## Watching: pairing and links

Watching always needs two things: pairing, then a live token.

1. **Pair.** The host gives the watcher the one-time pairing
   code printed when the session started. The watcher sends
   `relay.pair {code, device_id}` and gets a 24-character watch
   token. A wrong code is refused; a pairing code is never
   written to the audit log.
2. **Watch.** `relay.watch {token}` starts the stream (one
   ffmpeg capture per watcher). An unknown or expired token is
   refused and the connection closes.

**Links.** `luna-desktop relay link` issues a watch link: the
viewer URL carrying a token. Links expire 1 hour after issue by
default (`[relay] link_expiry_secs` in `policy.toml`), are
renewable while the session is live (`relay link --renew
<token>`), and dead afterwards — an expired link cannot be
renewed, and a leaked link dies on its own. A watch link is
never a control link.

## Viewer modes

| Mode | What the viewer can do |
|---|---|
| **Watch-only** (default) | Look at the live picture, see the cursor + snapshot highlight, pause Luna, stop the session. Point at a spot (a marker, never an action) with `relay.point` — needs no grant. |
| **Co-pilot** (control grant held) | Everything watch-only can do, plus click/type through `relay.control` while the grant lasts. The viewer holds the input lease visibly as `viewer:<device>`; Luna waits while the viewer holds control and resumes where it stopped on hand-back / take-over / expiry. |
| **Host** | Everything, including `relay stop`, `relay takeover` (instant), `relay grant`, `relay revoke`, and `relay pause` / `relay resume`. |

While a viewer holds control, Luna's own actions are refused
("Luna is paused") and the task loop blocks before its next
step — the holder's own actions are exempt from that pause so
they can act. Hand-back and take-over restore the pause Luna
had *before* the viewer took control (a pre-existing host pause
is put back, not silently cleared). Control expires on its own
when the grant runs out, and the expiry is audited.

## Viewer control: the host grants it

```sh
# Grant control to one paired device, timed (default 300 s):
luna-desktop relay grant --device <id> [--secs N] [--window <title>]

# List grants, revoke one, take control back instantly:
luna-desktop relay grants
luna-desktop relay revoke --device <id>
luna-desktop relay takeover
```

The viewer takes the grant with `relay.control-take` and hands
back with `relay.control-handback`. Viewer actions go through
`relay.control` only — ref actions (click/type/…) and
dispatch-only actions (clipboard-set, open-system-surface,
close-app, launch) run through Luna's normal dispatch with the
viewer as the named agent (same policy choke point, same
approval store); coordinate actions (mouse-move/click/wheel,
press) try dispatch first and fall back to the relay's own
XTest driver only when the adapter honestly cannot do the
action — a `POLICY_DENIED` never falls back. High-risk actions
still need an approval: without one the viewer gets
`POLICY_DENIED` + `approval_required` + a pending approval id,
and the action does not run. A raw Luna command (`{"command":
"click"}`) over a relay socket is refused — viewer actions go
through `relay.control` or not at all.

**Pointing is not control:** a paired watcher may point with
no grant, because a point never acts.

**Masking is not hiding:** the video shows what the screen
shows. The stream carries `relay.mask` bounds for password
fields the accessibility tree identifies, and the viewer draws
opaque boxes over them. Where there is no tree the viewer is
told masking is unavailable — nothing is guessed from pixels,
and a password box the tree does not identify is out of scope
by design.

## Pause and stop (every mode)

```sh
luna-desktop relay pause    # freeze Luna mid-task (task loop blocks, actions refused)
luna-desktop relay resume   # resume where it stopped
luna-desktop relay stop     # end the task and the stream at once
```

The viewer has Pause / Resume / Stop buttons for the same
actions. Observations (snapshot, find, get, …) keep working
while paused, so the viewer can still see the desktop; only
actions are refused. Stop ends the task and the stream at once.

## Adaptive quality

The stream adapts to the drain before it lags behind Luna's
actions: Full (15 fps, crf 23) → Reduced (8 fps, crf 30) →
Low (5 fps, crf 33) → Still (one sharp JPEG per Luna action,
no video). The viewer is told with `relay.restart` and rebuilds
its MediaSource at each rung; a fast drain steps back up.
Measurements live in `<root>/relay/stats.json` (frames, bytes,
dropped, restarts, stills, mode, avg/max lag), written every
~5 s so they survive a killed server. `--slow` /
`LUNA_RELAY_FORCE_SLOW=1` starts already degraded.

Measured on loopback, 1280x720 at 15 fps (R5, real test
desktop — see `BUILD_LOG.md` for the exact runs): picture delay
(watch → first video chunk) **426 ms**; **172,082 bytes/s**
(~1.34 Mbit/s) sustained; 15 fps achieved; 0 dropped chunks, 0
restarts, mode stayed Full, avg/max drain lag 0 ms. A viewer
click answered in **3–41 ms** (XTest path on the real desktop).
With the drain stalled completely for 8 s the ladder stepped
Full → Reduced → Low → Still on its own (3 restarts, 69 dropped
chunks, avg/max lag 100 ms).

## Recording and replay

Recording is **off by default**. The host turns it on for one
session:

```sh
luna-desktop relay start --record <name>
```

What lands under `<root>/relay/recordings/<name>/`:

- `video-NNN.mp4` — the fMP4 bytes in order. One capture run
  is one segment; a quality-ladder restart starts a new segment
  file (each segment is a valid fMP4 file on its own — a second
  init segment mid-file would break playback). Still-mode JPEGs
  are logged, not appended to the video.
- `events.jsonl` — one timestamped line per sync / point /
  mask / restart / still event, in epoch ms — the same clock
  Luna's action trace uses, so picture and actions line up.
  Every line is redacted before it is written; no tokens,
  pairing codes, or secret-shaped values land here.
- `manifest.json` — session metadata, segment list, counters,
  and the name of the action recording (`record start`) that
  was active while the session ran, if any. Rewritten every few
  seconds while recording, so a killed server still leaves a
  readable manifest (`finalized: false`); a clean stop — the
  watcher leaving, which drops the stream — writes the final
  one (`finalized: true`).

Masks are viewer overlays, not burned into the video: the
recorded picture is what the watcher saw, and the manifest
says so. A recording is claimed by the first watcher stream;
later watchers stream live but do not record (one capture per
watcher already — a second watcher would write a second,
interleaved copy into the same files).

```sh
# List recordings / show one (manifest + per-segment ffprobe):
luna-desktop relay recordings
luna-desktop relay recordings show <name>

# Replay: verify the video decodes, then replay the linked
# action script through the same policy choke point as a live
# run, with each step lined up against the video timeline.
luna-desktop relay replay <name> [--dry-run]
```

The replay report's `sync_table` shows, per step, the video
offset (`video_offset_ms`) and the snapshot/ref Luna was
working from at that moment — picture + actions in sync. A
replay against a denied app fails at step 0 with
`POLICY_DENIED`, exactly as a live run would; a replay is
never a side door. A recording with no linked action script
replays video-only (verification + timeline, no actions).

## Policy settings (`policy.toml`)

```toml
[relay]
link_expiry_secs = 3600   # watch-link lifetime (default 1 hour)
control_grant_secs = 300  # viewer-control grant lifetime (default 5 minutes)
```

Recording has no policy default: it is a per-session host
choice (`--record`), off unless the host turns it on. The
relay's audit lines (session-start/end, link-issued/renewed,
pair / pair-refused, watcher-join/leave/refused, pause,
resume, stop, control-granted/taken/handed-back/taken-over/
revoked/expired, recording-start) go to Luna's existing
`<root>/audit.log` in the existing format — tokens and pairing
codes are never written to the log.

## Platform support

| Platform | Capture | Status |
|---|---|---|
| Linux | ffmpeg x11grab (X11) | working — live-tested on the R0 test desktop |
| Windows | WinRT GraphicsCapture (primary); DXGI `ddagrab`; GDI `gdigrab` | implemented — untested-live (no Windows live rig here) |
| macOS | not implemented | not-done (`relay start` fails closed) |

LAN reach (`--public`): the relay certificate now carries the
LAN IPv4 as an IP subject alt name (R5), so a strict TLS client
verifying the LAN IP succeeds — verified with a rustls
handshake test and `openssl x509` on a live `--public`
session. The cert is regenerated (loudly, on stderr) when a
`--public` session asks for a LAN SAN the current cert does
not carry; loopback-only sessions never trigger a regeneration,
and clients trusting an old cert must trust the new one. A
same-VM TCP connection to the LAN IP is still intercepted by
this environment's egress gateway, so a live LAN watch from
another machine is NOT DONE (see `docs/RELEASE.md`).

## What is NOT verified

- No real browser watched the viewer: the page is served
  (HTTP + HTTPS), the fMP4 stream it consumes is real and
  decodes, and the page's JS is asserted by string in tests —
  but no browser rendered it or clicked its buttons here.
- No Windows live rig: no Windows frame has ever been captured
  through the Windows code, and the cross-machine test (Luna
  here driving Tillie's Windows desktop while she watches) is
  NOT DONE. Tillie's device was not contacted.
- No macOS test machine: macOS relay stays NOT DONE.
- The relay crate's own Windows cross-check is blocked by its
  dependency `aws-lc-sys` needing MinGW `gcc` (not installed);
  the `windows` crate cross-checks clean.
