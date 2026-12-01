# Luna Desktop — Linux skill

Linux adapter: AT-SPI over D-Bus (direct D-Bus, no libatspi library),
X11 input via XTest, portal screenshots with exact-window capture,
and a D-Bus signal subscription for `wait`.

- A D-Bus session bus must be reachable (`DBUS_SESSION_BUS_ADDRESS`
  or the session bus socket under `XDG_RUNTIME_DIR`). Without it,
  observation returns `PERM_DENIED` with "No D-Bus session bus is
  reachable".
- On X11, input uses XTest. On Wayland, input goes through GNOME
  Mutter RemoteDesktop (Phase 2 adds libei and KDE RemoteDesktop),
  and exact-window screenshots are refused on Wayland in Phase 1.
- Clipboard needs X11 selections or `wl-copy` / `wl-paste`.
- `wait` subscribes to D-Bus signals instead of polling.

For testing without a desktop, set `LUNA_DESKTOP_MOCK=1` to use the
built-in FixtureApp mock adapter.
