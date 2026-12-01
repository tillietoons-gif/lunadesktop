# Luna Desktop 1.1 — release checklist (local release, NOT published)

Version 1.1.0, 2026-12-01. This is a **local release only**:
no npm publish, no GitHub release, no signing with a real
key, no signed installers, no package-manager coverage
(Scoop / Homebrew / winget). No signing key was generated
at all — not even a test-only one — so there is nothing to
mistake for a real release signature. The asserted assets
below are the built binaries in this repo; anyone
rebuilding from the same commit should reproduce them
(modulo build timestamps).

1.1 adds Luna Relay to 1.0: live screen watching over the
same encrypted WebSocket remote (H.264 fMP4, viewer page
Luna serves itself), watch-only by default with separate
timed control grants, host pause/stop, and recording/replay
of picture + actions in sync. Everything in 1.0 works the
same: 61 commands, 75 MCP tools, envelope 1.0, FFI ABI 1,
same state root, same policy format. See `docs/RELAY.md`
and `docs/MIGRATION.md` (1.0 → 1.1 section).

## Asserted assets + checksums

`release/checksums.txt` (SHA-256, verified with
`sha256sum -c release/checksums.txt` from the repo root):

```
160aca203e8806b23bf3baaa3ef98e5b678c409c381837cef163ac36055e46b2  target/release/luna-desktop
4dc160e40f3a81d54829a34be481101adb8765151eb56d55689e467a5907c170  target/release/luna-desktop-daemon
15fa9327d80493b2f76d41aa2667ff4af250ed342ac4ce4f66c08fc3c715281a  target/release-ffi/libluna_desktop_ffi.so
```

Built with:

```sh
cargo build --release --offline -p luna-desktop
cargo build --profile release-ffi --offline -p luna-desktop-ffi
```

## What was verified

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **254 passed, 0 failed**
  (246 at R4; +8 new R5 tests: 2 cert LAN SAN, 4 recording
  unit, 1 stream recording, 1 relay integration
  recording/replay sync).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean.
- `cargo fmt --all -- --check` — clean.
- Python SDK: `python3 -m unittest discover -s sdks/python/tests`
  — 9 passed. TypeScript SDK: `npm test` — 8 passed.
- Release CLI smoke (state root `/tmp/luna-r5-rel-smoke`,
  `LUNA_DESKTOP_MOCK=1`): `--version` → `luna-desktop 1.1.0`;
  `version` → envelope 1.0, `luna-desktop 1.1.0`, ABI 1;
  `status` → accessibility denied, dbus absent; `doctor` →
  overall `fail` (15 checks: display, D-Bus, AT-SPI fail
  honestly on this headless VM).
- Release daemon smoke: `daemon start` → running (pid 76925);
  `key-down shift` via the daemon → ok, held
  (`delivered_unverified`); `daemon status` → held `['shift']`;
  `daemon stop` → stopped; no `luna-desktop-daemon` process
  left running afterwards. (Without `LUNA_DESKTOP_MOCK=1`
  the real adapter honestly refuses `key-down` with
  `PLATFORM_NOT_SUPPORTED` — no AT-SPI on this VM.)
- Release FFI smoke (C driver `/tmp/ffi_smoke.c` against
  `target/release-ffi/libluna_desktop_ffi.so`):
  `ld_init(1)=0`, `ld_init(2)=-1`, `ld_abi_major=1`,
  `version=1.1.0`, `status` envelope ok (accessibility
  denied, dbus absent), `ld_snapshot_exact` →
  `ACTION_NOT_SUPPORTED` ("a C caller cannot supply capture
  proof"), `last_error` matches.
- Mock flow on the release binary: snapshot → click →
  `delivered_verified` → `get` shows `activated: true`.
- MCP v1 and v2 still return 75 tools (`desktop_snapshot`
  … `desktop_skills_search`); `desktop_status` ok on both.
- Record → replay round trip on the mock adapter (release
  binary, fresh homes): the sample task recorded as `r5rel`
  runs 7/7, `record stop` reports 12 steps (task steps +
  snapshots), and the replay in a fresh home passes 12/12
  (replaying in the *same* home fails honestly — the mock
  tree is already mutated, so `type` appends "Tillie" onto
  "Tillie" and the verify step refuses it; that is the mock
  adapter being honest, not a replay bug). Replay against a
  changed tree (Subscribe removed) fails honestly at step 3
  with `ELEMENT_NOT_FOUND`; replay with FixtureApp denied
  in `policy.toml` fails at step 0 with `POLICY_DENIED`
  (no side door); `replay --dry-run` reports without acting.
- Skills generation for FixtureApp produces
  `skills/FixtureApp/1.0.md` (+ `latest.md`) with the main
  flow, stable element descriptions, and the policy sentence.
- Migration guide accuracy is asserted by
  `tests/phase6.rs::migration_guide_counts_match_code`
  (61 commands, 75 MCP tools, envelope 2.6/2.7 vs 1.0,
  `~/.agent-desktop` vs `~/.luna-desktop`, `ad_` vs `ld_`).

### Relay — live demo on the real test desktop (debug binary, R5)

Xvfb :0 1280x720, XFCE, `scripts/test-desktop.sh`. Relay
port 41211, recording `r5video`, action recording `r5demo`:

- Picture delay (watch → first video chunk) **426 ms**;
  watch confirmed in 200 ms.
- 20.41 s watch: 121 binary messages, 3,662,412 video bytes
  = **172,082 bytes/s** (~1.34 Mbit/s); 8 sync messages,
  1 cursor message; ffprobe on the saved stream: **h264,
  1280x720, 15 fps, 20.0 s**. Quality stats at end: 122
  frames, 3,695,180 bytes, 0 dropped, 0 restarts, mode Full,
  avg/max drain lag 0 ms.
- Control: take ok, viewer mouse-click round trips
  **[41, 3, 6] ms** via the relay XTest driver
  (`input_path: relay-xtest`).
- Mock sample task ran while relaying: 7/7 steps ok.
  `relay pause` → mock click refused `ACTION_FAILED`
  ("Luna is paused"); `relay resume` → click works
  (`delivered_verified`).
- Undrained ladder (8 s, drain stalled): mode stepped to
  Still on its own — 5 frames, 131,831 bytes, 69 dropped,
  3 restarts, avg/max lag 100 ms.
- Recording: finalized, 1 segment, 122 frames, 10 events
  (8 sync, 2 mask), action script `r5demo`,
  `video_verified` true (h264 1280x720, 20.6 s). Dry-run
  replay: 8/8 steps with a sync table (offsets
  13733–13748 ms for the task, 47273 ms for a post-resume
  click). Full replay in a fresh home: 8/8 pass. Replay with
  FixtureApp denied: step 0 `POLICY_DENIED`.

### Relay — release binary smoke

- `relay start` on the real test desktop → serving, loopback,
  watch-only, port 36001 then 42397; `relay status` →
  `active: true`, correct URL; `relay stop` → killed server +
  indicator (+ ffmpeg when one was running), no relay or
  ffmpeg process left.
- `relay replay r5video --dry-run` on the release binary in
  a fresh home: ok, video verified, 8 steps, same sync
  offsets as the debug run.
- `--public` session (debug binary): binds 0.0.0.0, LAN IPv4
  198.19.0.2, URL carries the LAN IP, `relay status` shows
  `public: true, lan_ip: 198.19.0.2`; `openssl x509` on the
  live cert shows `DNS:localhost, IP Address:127.0.0.1, IP
  Address:198.19.0.2` — the LAN SAN is a real IP SAN.
  The rustls handshake test proves a strict client verifying
  that IP succeeds, another IP fails, and `localhost` still
  verifies.

### One observation, not a blocker

After a `relay start` foreground process is killed externally
(`timeout 20` in the smoke), `relay status` reports
`active: false` while the spawned server is still alive —
the liveness check follows the parent pid. `relay stop`
still finds and kills the server. On a normal start →
status → stop the status is correct.

## What was NOT verified / NOT done

- **macOS / Windows live:** no rigs exist here. No macOS or
  Windows behaviour was run or faked. Real AX / UIA adapters,
  Windows Sandbox, macOS VM sandbox, and the macOS/Windows
  daemon transports are code + capability reporting only.
  Windows capture (WinRT GraphicsCapture / DXGI / GDI) is
  implemented but has never captured a frame; the relay
  crate's own Windows cross-check is blocked by its
  dependency `aws-lc-sys` needing MinGW `gcc` (not
  installed) — the `windows` crate cross-checks clean.
- **Cross-machine live test (the plan's exit test):** NOT
  DONE. No Windows live rig exists, Tillie's device was not
  contacted, and no Luna-here-driving-Windows-while-she-
  watches run happened. A same-VM TCP connection to the LAN
  IP is intercepted by this environment's egress gateway, so
  even a live LAN watch from another machine is NOT DONE —
  the LAN SAN is verified by cert inspection + handshake
  test, not by a live LAN watch.
- **Real browser viewer:** the viewer page is served (HTTP +
  HTTPS), the fMP4 stream it consumes is real and decodes,
  and the page's JS is asserted by string in tests — but no
  browser rendered the page or clicked its buttons here.
- **Real AT-SPI on Linux:** not implemented; the real adapter
  fails closed with `PERM_DENIED` (no D-Bus session bus).
- **Real OCR:** tesseract is not installed on this VM and
  was not installed. The tesseract adapter's TSV parsing is
  unit-tested; no real OCR run happened. Vision was verified
  only with the labelled fixture adapter.
- **Live desktop first-task test:** the plan's 1.0 exit
  criteria that need live rigs (a recorded flow replaying
  as a passing test on all three OSes; an agent on one OS
  driving a desktop on another; a canvas/no-tree task via
  vision on a real desktop) are **not met** on this VM
  and are not claimed here.
- **File-size debt:** the biggest relay files
  (`crates/remote/src/server.rs` ~1010 lines,
  `crates/relay/src/control.rs` ~670,
  `crates/relay/src/serve.rs` ~615,
  `crates/relay/src/capture.rs` ~608,
  `crates/windows/src/capture.rs` 982) were not split in R5
  — a mechanical split this late risks breaking verified
  behaviour for no user-facing gain. Recorded as known debt
  for a 1.2 cleanup.
- **Signed installers / package managers / verified
  auto-update with rollback:** not built. The doctor
  command is the N10 deliverable in this release; the
  installer half of N10 is 1.x work.
- **No real published release:** nothing was published to
  npm or GitHub, and no signing key exists. The version
  number 1.1.0 marks the code state, not a publication.

## Releasing for real (later, not done here)

1. Stand up macOS / Windows / Linux live test rigs and run
   the live first-task test per OS, including a recorded
   flow replaying green on all three.
2. Run a real OCR pass and a real no-tree task via vision.
3. Drive a real remote desktop (Linux → Windows) with the
   host watching and stopping it — the plan's exit test.
4. Watch the viewer in a real browser and click its buttons.
5. Build signed installers + Scoop / Homebrew / winget
   coverage with verified auto-update and rollback.
6. Only then publish (npm, GitHub release) with provenance
   and the checksums above regenerated from the release
   commit.
