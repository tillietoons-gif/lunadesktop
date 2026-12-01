# Luna Desktop

Computer use for AI agents: see and operate desktop apps on macOS,
Windows, and Linux through the OS accessibility tree — with a vision
fallback when an app has no tree.

This is our own implementation, built from the reverse-engineering
report on vercel-labs/agent-desktop (source commit e3d65c25, shipped
binary v1.3.1) and the plan in
`~/workspace/your_files/agent-desktop-clone-plan/agent-desktop-clone-plan.pdf`.
It is not a copy of that code: the design, the ref/identity model, the
JSON envelope and the fail-closed rules are kept, the implementation is
written from scratch.

- **See:** accessibility tree as JSON, snapshot-qualified refs
  (`@s8f3k2p9:e5`), vision fallback with labelled vision refs.
- **Act:** 61 commands, headless by default, `--headed` only with
  explicit permission, held input via the daemon.
- **Verify:** every action is re-read after it runs; results are
  `delivered_verified` / `delivered_unverified` / `not_delivered`,
  never an unconditional success flag.
- **Safe:** policy engine (allowlist, risk tiers, approvals), value-based
  redaction, audit log, cross-platform sandbox. No high-risk action
  completes without approval on any surface.

## Status

**1.1-ready (2026-12-01)** — Luna Desktop 1.1.0: everything
in 1.0, plus Luna Relay — live screen watching over the same
encrypted WebSocket remote (H.264 fMP4, viewer page Luna
serves itself), watch-only by default with separate timed
control grants, host pause/stop, and recording/replay of
picture + actions in sync. 61 commands, 75 MCP tools (v1 +
in-process v2), FFI ABI 1, policy engine with approvals and
redaction, daemon with held input and task loop, vision
fallback, encrypted WebSocket remote, Linux namespace
sandbox, multi-agent leases, recorder / replay, per-app
skills generation, and `doctor`. See `DECISIONS.md`,
`docs/SPEC.md`, `docs/USAGE.md`, `docs/RELAY.md`,
`docs/MIGRATION.md`, `docs/ROADMAP.md`, `docs/RELEASE.md`,
`docs/PARITY.md`, and `BUILD_LOG.md`.

Honest caveats: this release was built and verified on a
headless Linux VM against a mock adapter and the real Xvfb
test desktop — there are no live macOS / Windows runs, no
real OCR run, no real-browser viewer test, and no remote
Windows desktop driven. The relay was live-tested on the
test desktop with a real WSS client and decoded frames, and
a `--public` session's certificate was verified to carry the
LAN IPv4 as a SAN, but the cross-machine test (Luna here
driving Tillie's Windows desktop while she watches) is NOT
DONE. The release is local and NOT published: no npm
publish, no GitHub release, no signed installers yet.
`doctor` reports the headless VM honestly (accessibility
denied, no D-Bus bus). See `docs/RELEASE.md` for exactly
what was and was
not verified.

## Quick start (Linux, 1.1)

```sh
cargo build --release -p luna-desktop
./target/release/luna-desktop status
./target/release/luna-desktop doctor
./target/release/luna-desktop skills get desktop
./target/release/luna-desktop snapshot --app <App> -i
./target/release/luna-desktop click @s8f3k2p9:e5
```

## Layout

- `crates/core` — platform-neutral core: adapter trait, refs/snapshots,
  commands, sessions, trace, error envelope.
- `crates/linux` / `crates/macos` / `crates/windows` — platform adapters.
- `crates/daemon` — long-lived daemon, built-in task loop, held input.
- `crates/policy` — policy engine, approvals, redaction, audit log.
- `crates/vision` — OCR + grounding fallback, vision refs.
- `crates/ffi` — C ABI, `libluna_desktop_ffi`.
- `crates/remote` — encrypted WebSocket (WSS) host and client.
- `src/` — the `luna-desktop` CLI binary.
- `sdks/` — Python and TypeScript SDKs (Phase 5).
- `tests/` — conformance, live-desktop, parity, policy-bypass tests.

## Licence

Apache-2.0.
