# Luna Desktop — platform skill

Luna Desktop runs on macOS, Windows, and Linux behind one
`PlatformAdapter` trait. Core never imports a platform crate, and
platform crates never import each other. Every adapter method
defaults to `PLATFORM_NOT_SUPPORTED`, so an adapter implements only
what it truly supports and fails closed on the rest.

## Platform notes

- **macOS:** Accessibility (AX) API, batched attribute reads, native
  capture, permission prompt / guide flow, retained element tokens.
- **Windows:** UI Automation, SendInput, GraphicsCapture with a GDI
  fallback, retained element tokens.
- **Linux:** AT-SPI over D-Bus (direct D-Bus, no libatspi), X11 XTest
  input, portal screenshots. Wayland input and cursor overlay arrive
  in Phase 2.

## On this machine (headless Linux VM)

There is no D-Bus session bus and no AT-SPI here, so the real Linux
adapter returns `PERM_DENIED` ("No D-Bus session bus is reachable").
That is the correct live behaviour, not a bug. Use
`LUNA_DESKTOP_MOCK=1` to run against the built-in FixtureApp mock
adapter for testing observe-act-verify flows without a desktop.

## Fail closed

If a capability is missing on a platform, the command returns a
structured error naming the gap. Never fake a platform's behaviour
in a test, and never claim a macOS/Windows live test ran on a machine
that does not exist.
