#!/usr/bin/env bash
# Luna Relay R0 test desktop — a real X desktop (Xvfb + XFCE) for
# relay capture tests. Lives under the home directory so it can be
# restored after a VM replacement by re-running this script.
#
#   scripts/test-desktop.sh start    # start Xvfb :0 1280x720 + XFCE
#   scripts/test-desktop.sh status   # show state
#   scripts/test-desktop.sh stop     # clean shutdown
#
# State (pids, env, logs) lives in ~/.luna-desktop/test-desktop/.
# The system packages this needs (Xvfb, XFCE, ffmpeg) live OUTSIDE
# the home directory and do NOT survive a VM replacement: after a
# replacement, reinstall them first (e.g. `sudo apt install -y
# xvfb xfce4 xfce4-terminal dbus-x11 ffmpeg`), then re-run
# `scripts/test-desktop.sh start`. See scripts/README.md.
#
# This is a TEST RIG only. It does not copy screen-relay.dev code,
# it serves no public viewer, and it must never be tunnelled.

set -u

STATE_DIR="${LUNA_TEST_DESKTOP_DIR:-$HOME/.luna-desktop/test-desktop}"
DISPLAY_NUM="${LUNA_TEST_DISPLAY:-0}"
RESOLUTION="${LUNA_TEST_RESOLUTION:-1280x720}"
XVFB_PID="$STATE_DIR/xvfb.pid"
SESSION_PID="$STATE_DIR/xfce.pid"
DBUS_PID="$STATE_DIR/dbus.pid"
ENV_FILE="$STATE_DIR/env"
LOG_DIR="$STATE_DIR/logs"

mkdir -p "$STATE_DIR" "$LOG_DIR"

alive() { # alive <pidfile>: pid file exists and process runs
    [ -f "$1" ] && kill -0 "$(cat "$1" 2>/dev/null)" 2>/dev/null
}

do_start() {
    if alive "$XVFB_PID" && [ -S "/tmp/.X11-unix/X$DISPLAY_NUM" ]; then
        echo "test desktop already running on :$DISPLAY_NUM (Xvfb pid $(cat "$XVFB_PID"))"
        do_status
        exit 0
    fi
    # Stale state from a dead run: clear it.
    rm -f "$XVFB_PID" "$SESSION_PID" "$DBUS_PID"

    for bin in Xvfb dbus-run-session xfce4-session; do
        command -v "$bin" >/dev/null 2>&1 || {
            echo "ERROR: $bin not found — reinstall the system packages first (see scripts/README.md)" >&2
            exit 1
        }
    done

    echo "Starting Xvfb :$DISPLAY_NUM ${RESOLUTION} ..."
    # -nolisten tcp: local X only; the relay test rig is never remote.
    setsid Xvfb ":$DISPLAY_NUM" -screen 0 "${RESOLUTION}x24" -nolisten tcp \
        >"$LOG_DIR/xvfb.log" 2>&1 < /dev/null &
    echo $! > "$XVFB_PID"

    # Wait for the X socket (up to 15 s).
    for _ in $(seq 1 30); do
        [ -S "/tmp/.X11-unix/X$DISPLAY_NUM" ] && break
        sleep 0.5
    done
    [ -S "/tmp/.X11-unix/X$DISPLAY_NUM" ] || {
        echo "ERROR: X socket /tmp/.X11-unix/X$DISPLAY_NUM did not appear; see $LOG_DIR/xvfb.log" >&2
        exit 1
    }
    # `setsid` above forks, so $! is the setsid pid, not Xvfb's:
    # the pid file must name the real Xvfb process, or `status`
    # wrongly reports "not running" while the socket works. (Found
    # 2026-12-01: pid file held a dead setsid pid, Xvfb pid 2033.)
    pgrep -x Xvfb | head -1 > "$XVFB_PID"

    echo "Starting XFCE session under dbus-run-session ..."
    # dbus-run-session exports DBUS_SESSION_BUS_ADDRESS to its child;
    # the child writes it (plus DISPLAY) to $ENV_FILE so later shells
    # and the codec test can source the same session env.
    # NOTE: do NOT use startxfce4 here — it tries to start its own X
    # server via xinit (missing on this VM) and exits. Xvfb is already
    # running above, so launch xfce4-session directly; it starts
    # xfwm4, the panel and the desktop itself.
    setsid dbus-run-session -- bash -c "
        export DISPLAY=:$DISPLAY_NUM
        printf 'DISPLAY=:%s\nDBUS_SESSION_BUS_ADDRESS=%s\n' '$DISPLAY_NUM' \"\$DBUS_SESSION_BUS_ADDRESS\" > '$ENV_FILE'
        exec xfce4-session
    " >"$LOG_DIR/xfce.log" 2>&1 < /dev/null &
    echo $! > "$SESSION_PID"

    # Wait for the XFCE session/window manager (up to 30 s).
    for _ in $(seq 1 60); do
        if pgrep -x xfce4-session >/dev/null 2>&1 || pgrep -x xfwm4 >/dev/null 2>&1; then
            break
        fi
        sleep 0.5
    done
    if pgrep -x xfce4-session >/dev/null 2>&1 || pgrep -x xfwm4 >/dev/null 2>&1; then
        echo "test desktop running: DISPLAY=:$DISPLAY_NUM ${RESOLUTION}"
    else
        echo "WARNING: Xvfb is up but no xfce4-session/xfwm4 process was seen after 30 s; see $LOG_DIR/xfce.log" >&2
    fi
    # Same setsid-pid problem as Xvfb above: record the real
    # session pid, not the setsid wrapper's.
    pgrep -x xfce4-session | head -1 > "$SESSION_PID"
    do_status
}

do_stop() {
    echo "Stopping test desktop ..."
    if [ -f "$SESSION_PID" ]; then
        kill "$(cat "$SESSION_PID" 2>/dev/null)" 2>/dev/null || true
    fi
    # Ask the session to exit cleanly, then kill leftovers.
    if command -v xfce4-session-logout >/dev/null 2>&1 && [ -f "$ENV_FILE" ]; then
        # shellcheck disable=SC1090
        ( . "$ENV_FILE"; xfce4-session-logout --logout >/dev/null 2>&1 || true ) &
        sleep 2
    fi
    pkill -x xfce4-session 2>/dev/null || true
    pkill -x xfwm4 2>/dev/null || true
    sleep 1
    if [ -f "$XVFB_PID" ]; then
        kill "$(cat "$XVFB_PID" 2>/dev/null)" 2>/dev/null || true
    fi
    pkill -x Xvfb 2>/dev/null || true
    sleep 1
    rm -f "$XVFB_PID" "$SESSION_PID" "$DBUS_PID"
    if [ -S "/tmp/.X11-unix/X$DISPLAY_NUM" ]; then
        echo "WARNING: X socket /tmp/.X11-unix/X$DISPLAY_NUM still present" >&2
    else
        echo "test desktop stopped"
    fi
}

do_status() {
    echo "state dir: $STATE_DIR"
    if alive "$XVFB_PID"; then
        echo "Xvfb: running (pid $(cat "$XVFB_PID"))"
    else
        echo "Xvfb: not running"
    fi
    if [ -S "/tmp/.X11-unix/X$DISPLAY_NUM" ]; then
        echo "X socket: /tmp/.X11-unix/X$DISPLAY_NUM present"
    else
        echo "X socket: absent"
    fi
    if pgrep -x xfce4-session >/dev/null 2>&1; then
        echo "xfce4-session: running (pid $(pgrep -x xfce4-session | head -1))"
    else
        echo "xfce4-session: not running"
    fi
    if pgrep -x xfwm4 >/dev/null 2>&1; then
        echo "xfwm4: running (pid $(pgrep -x xfwm4 | head -1))"
    else
        echo "xfwm4: not running"
    fi
    if [ -f "$ENV_FILE" ]; then
        echo "session env ($ENV_FILE):"
        sed 's/^/  /' "$ENV_FILE"
    fi
}

case "${1:-status}" in
    start)   do_start ;;
    stop)    do_stop ;;
    status)  do_status ;;
    restart) do_stop; sleep 1; do_start ;;
    *) echo "usage: $0 {start|stop|status|restart}" >&2; exit 2 ;;
esac
