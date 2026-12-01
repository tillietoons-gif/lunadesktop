# Luna Desktop 1.0 — release checklist (local release, NOT published)

Version 1.0.0, 2026-11-29. This is a **local release only**:
no npm publish, no GitHub release, no signing with a real
key, no signed installers, no package-manager coverage
(Scoop / Homebrew / winget). No signing key was generated
at all — not even a test-only one — so there is nothing to
mistake for a real release signature. The asserted assets
below are the built binaries in this repo; anyone
rebuilding from the same commit should reproduce them
(modulo build timestamps).

## Asserted assets + checksums

`release/checksums.txt` (SHA-256, verified with
`sha256sum -c release/checksums.txt` from the repo root):

```
f1bb24e6b3ca18f6fe82b89b4fc33c4d3375952c47e2b2f23973c6683dff8826  target/release/luna-desktop
f921063a6b649f4f4ed8f226a0078aeb15e56c18375a539a9f94fce7a55e0b64  target/release/luna-desktop-daemon
113db9705fac0a099f07db75e03db662c4f87bfe94087be833bab5a503b2c200  target/release-ffi/libluna_desktop_ffi.so
```

Built with:

```sh
cargo build --release --offline -p luna-desktop
cargo build --profile release-ffi --offline -p luna-desktop-ffi
```

## What was verified

- `cargo build --workspace --offline` — ok.
- `cargo test --workspace --offline` — **147 passed, 0 failed**
  (was 140 at Phase 5; +7 new Phase 6 tests in `tests/phase6.rs`).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`
  — clean.
- `cargo fmt --all -- --check` — clean.
- Python SDK: `python3 -m unittest discover -s sdks/python/tests`
  — 9 passed. TypeScript SDK: `npm test` — 8 passed.
- Release CLI smoke (state root `/tmp/luna-p6-rel-smoke`,
  `LUNA_DESKTOP_MOCK=1`): `--version` → `luna-desktop 1.0.0`;
  `version` → envelope 1.0, `luna-desktop 1.0.0`, ABI 1;
  `status` → accessibility denied, dbus absent; `doctor` →
  overall `fail` (3 fail / 4 ok / 3 warn: display, D-Bus,
  AT-SPI fail honestly on this headless VM).
- Release daemon smoke: `daemon start` → running (pid 21991);
  `daemon status` → running, no held input; `key-down shift`
  via the daemon → ok, held; `daemon stop` → stopped; no
  `luna-desktop-daemon` process left running afterwards.
- Release FFI smoke (C driver `/tmp/ffi_smoke.c` against
  `target/release-ffi/libluna_desktop_ffi.so`):
  `ld_init(1)=0`, `ld_init(2)=-1`, `ld_abi_major=1`,
  `version=1.0.0`, `status` envelope ok (accessibility
  denied, dbus absent), `ld_snapshot_exact` →
  `ACTION_NOT_SUPPORTED` ("a C caller cannot supply capture
  proof"), `last_error` matches.
- Mock flow on the release binary: snapshot → click →
  `delivered_verified` → `get` shows `activated: true`.
- MCP v1 and v2 still return 75 tools (`desktop_snapshot`
  … `desktop_skills_search`); `desktop_status` ok on both.
- Record → replay round trip on the mock adapter: the
  sample task recorded as `fixtures/recorded-sample-task.json`
  replays 7/7 green on a fresh mock tree; replay against a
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

## What was NOT verified / NOT done

- **macOS / Windows live:** no rigs exist here. No macOS or
  Windows behaviour was run or faked. Real AX / UIA adapters,
  Windows Sandbox, macOS VM sandbox, and the macOS/Windows
  daemon transports are code + capability reporting only.
- **Real AT-SPI on Linux:** not implemented; the real adapter
  fails closed with `PERM_DENIED` (no D-Bus session bus).
- **Real OCR:** tesseract is not installed on this VM and
  was not installed. The tesseract adapter's TSV parsing is
  unit-tested; no real OCR run happened. Vision was verified
  only with the labelled fixture adapter.
- **Remote Windows desktop:** no remote desktop was
  contacted. Remote mode was verified loopback-only against
  the mock adapter in Phase 5; there is no live screen
  relay and no Windows desktop was ever driven.
- **Live desktop first-task test:** the plan's 1.0 exit
  criteria that need live rigs (a recorded flow replaying
  as a passing test on all three OSes; an agent on one OS
  driving a desktop on another; a canvas/no-tree task via
  vision on a real desktop) are **not met** on this VM
  and are not claimed here.
- **Signed installers / package managers / verified
  auto-update with rollback:** not built. The doctor
  command is the N10 deliverable in this release; the
  installer half of N10 is 1.x work.
- **No real published release:** nothing was published to
  npm or GitHub, and no signing key exists. The version
  number 1.0.0 marks the code state, not a publication.

## Releasing for real (later, not done here)

1. Stand up macOS / Windows / Linux live test rigs and run
   the live first-task test per OS, including a recorded
   flow replaying green on all three.
2. Run a real OCR pass and a real no-tree task via vision.
3. Drive a real remote desktop (Linux → Windows) with the
   host watching and stopping it.
4. Build signed installers + Scoop / Homebrew / winget
   coverage with verified auto-update and rollback.
5. Only then publish (npm, GitHub release) with provenance
   and the checksums above regenerated from the release
   commit.
