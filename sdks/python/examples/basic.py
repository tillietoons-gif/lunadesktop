#!/usr/bin/env python3
"""Example: drive the FixtureApp mock desktop through the real
luna-desktop daemon, using the Python SDK.

Starts `luna-desktop daemon start` in a throwaway state root with
the mock adapter, snapshots, clicks Submit, types a name, and stops
the daemon. No real desktop is touched.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from luna_desktop import DaemonClient, LunaDesktopError  # noqa: E402

BIN = os.environ.get("LUNA_DESKTOP_BIN") or str(
    Path(__file__).resolve().parents[3] / "target" / "debug" / "luna-desktop"
)


def main() -> int:
    home = Path(tempfile.mkdtemp(prefix="luna-py-example-"))
    env = dict(os.environ)
    env["LUNA_DESKTOP_HOME"] = str(home)
    env["LUNA_DESKTOP_MOCK"] = "1"
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    print(f"state root: {home}")
    start = subprocess.run(
        [BIN, "daemon", "start"], env=env, capture_output=True, text=True
    )
    print("daemon start:", start.stdout.strip())
    if start.returncode != 0:
        print(start.stderr, file=sys.stderr)
        return 1
    try:
        client = DaemonClient(home=home, mock=True)
        for _ in range(50):
            if client.running:
                break
            time.sleep(0.1)
        snap = client.snapshot(app="FixtureApp")
        snap_id = snap["snapshot_id"]
        print(f"snapshot {snap_id}: {len(snap['windows'][0]['root']['children'])} elements")
        clicked = client.click(f"@{snap_id}:e1")
        print("click Submit:", clicked)
        typed = client.type_text(f"@{snap_id}:e2", "Tillie")
        print("type Name:", typed)
        got = client.get(f"@{snap_id}:e2")
        print("Name value:", got["element"].get("value"))
        print("status:", client.status()["accessibility"])
        try:
            client.click("@stale:e1")
        except LunaDesktopError as err:
            print(f"expected error: {err.code} (retryable={err.retryable})")
    finally:
        stop = subprocess.run(
            [BIN, "daemon", "stop"], env=env, capture_output=True, text=True
        )
        print("daemon stop:", stop.stdout.strip())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
