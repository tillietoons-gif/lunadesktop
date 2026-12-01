# Luna Desktop — Windows skill

Windows adapter: UI Automation, SendInput for physical input,
GraphicsCapture with D3D11 plus a GDI fallback for screenshots.

- Refs use retained element tokens, so resolution is strict like
  macOS and Linux.
- Unresponsive windows are reported as `APP_UNRESPONSIVE`.
- Permissions are a probe-only guide flow: `luna-desktop
  permissions` tells you what to enable.

Status in Phase 1: the Windows adapter is a fail-closed scaffold.
No Windows live rig exists in this environment, so Windows behaviour
is not verified live here.
