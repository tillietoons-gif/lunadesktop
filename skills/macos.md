# Luna Desktop — macOS skill

macOS adapter: Accessibility (AX) API with batched attribute reads,
CGWindowList for windows, CGEvent for physical input, and native
capture (never shell out to `screencapture`).

- The macOS adapter has a real permission prompt and guide flow:
  accessibility and screen-recording permission must be granted in
  System Settings before observation works. `luna-desktop
  permissions` reports the current state.
- Element tokens are retained so refs resolve strictly.
- Sandbox providers run on macOS (VM provider).

Status in Phase 1: the macOS adapter is a fail-closed scaffold.
No macOS live rig exists in this environment, so macOS behaviour is
not verified live here.
