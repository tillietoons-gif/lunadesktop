# scripts/

Helper scripts for Luna Desktop development and testing.

## test-desktop.sh — the R0 real test desktop (Luna Relay)

A real X desktop (Xvfb + XFCE) on `:0` at 1280x720, used as the
capture target for Luna Relay tests. It is a **test rig only**: it
serves no public viewer and must never be tunnelled.

```sh
scripts/test-desktop.sh start    # start Xvfb :0 + XFCE, leave running
scripts/test-desktop.sh status   # show Xvfb / XFCE / socket state
scripts/test-desktop.sh stop     # clean shutdown
scripts/test-desktop.sh restart  # stop, then start
```

State (pid files, session env, logs) lives in
`~/.luna-desktop/test-desktop/`. The session env file there
(`env`) holds `DISPLAY=:0` and `DBUS_SESSION_BUS_ADDRESS` for the
running session — source it before running X clients by hand:

```sh
set -a; . ~/.luna-desktop/test-desktop/env; set +a
DISPLAY=:0 xfce4-terminal &
```

### Restoring after a VM replacement

The script itself lives under the home directory (`~/workspace/...`)
and survives a replacement. The system packages it needs do **not**:
Xvfb, XFCE, D-Bus and ffmpeg are installed outside home and are
lost when the VM is replaced. To restore:

1. Reinstall the system packages, e.g.
   `sudo apt install -y xvfb xfce4 xfce4-terminal dbus-x11 ffmpeg`
   (verify with `which Xvfb startxfce4 dbus-run-session ffmpeg`).
2. Re-run `scripts/test-desktop.sh start`.
3. Confirm with `scripts/test-desktop.sh status` and a frame grab:
   `ffmpeg -f x11grab -video_size 1280x720 -i :0 -frames:v 1 /tmp/frame.png`.

### Codec test (R0)

With the desktop running and a window open, the R0 capture test was:

```sh
DISPLAY=:0 xfce4-terminal &
ffmpeg -f x11grab -video_size 1280x720 -framerate 15 -i :0 \
  -t 5 -c:v libx264 -pix_fmt yuv420p /tmp/relay-h264-test.mp4
ffprobe /tmp/relay-h264-test.mp4   # must report h264, 1280x720
```

Fallback (MJPEG, for slow links) was tested the same way with
`-c:v mjpeg`. Full commands and output are in `BUILD_LOG.md`
(R0 section) and `docs/RELAY_DECISIONS.md`.
