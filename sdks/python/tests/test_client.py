"""Python SDK tests: unit tests against a mock daemon server (no
real desktop), plus MCP v2 tests against the real binary when it
is built (skipped otherwise).
"""

from __future__ import annotations

import json
import os
import socket
import socketserver
import sys
import tempfile
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from luna_desktop import DaemonClient, LunaDesktopError, McpV2Client  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
BIN = os.environ.get("LUNA_DESKTOP_BIN") or str(REPO / "target" / "debug" / "luna-desktop")
BIN_EXISTS = Path(BIN).exists()


class MockDaemonHandler(socketserver.BaseRequestHandler):
    """Speaks the daemon socket protocol: one JSON line in, one
    envelope line out. Behaviour is scripted per test via the
    server's ``script`` list of (predicate, envelope) pairs."""

    def handle(self) -> None:
        data = b""
        while not data.endswith(b"\n"):
            chunk = self.request.recv(4096)
            if not chunk:
                return
            data += chunk
        request = json.loads(data.decode())
        for predicate, envelope in self.server.script:  # type: ignore[attr-defined]
            if predicate(request):
                if callable(envelope):
                    try:
                        reply = envelope(request)
                    except TypeError:
                        reply = envelope()
                else:
                    reply = envelope
                self.request.sendall((json.dumps(reply) + "\n").encode())
                return
        self.request.sendall(
            (json.dumps({"version": "1.0", "ok": False, "command": request.get("command"),
                         "error": {"code": "INTERNAL", "message": "no scripted reply",
                                   "disposition": {"delivery": "unknown", "retry": "unknown"}}}) + "\n").encode()
        )


class MockDaemon(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, path: str, script):
        self.script = script
        super().__init__(path, MockDaemonHandler)


def ok_envelope(command: str, data: dict) -> dict:
    return {"version": "1.0", "ok": True, "command": command, "data": data}


def err_envelope(command: str, code: str, message: str, details=None, retry: str = "safe") -> dict:
    error: dict = {
        "code": code,
        "message": message,
        "disposition": {"delivery": "not_delivered", "retry": retry},
    }
    if details:
        error["details"] = details
    return {"version": "1.0", "ok": False, "command": command, "error": error}


class DaemonClientTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="luna-py-test-")
        self.home = Path(self.tmp.name)
        self.socket_path = str(self.home / "daemon.sock")

    def tearDown(self):
        self.tmp.cleanup()

    def run_server(self, script):
        server = MockDaemon(self.socket_path, script)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.shutdown)
        self.addCleanup(server.server_close)
        return server

    def test_snapshot_click_helpers(self):
        snap_data = {"snapshot_id": "s1", "windows": []}
        self.run_server([
            (lambda r: r["command"] == "snapshot",
             lambda: ok_envelope("snapshot", snap_data)),
            (lambda r: r["command"] == "click",
             lambda: ok_envelope("click", {"delivery": "delivered_verified"})),
        ])
        client = DaemonClient(home=self.home)
        self.assertTrue(client.running)
        self.assertEqual(client.snapshot(app="FixtureApp"), snap_data)
        self.assertEqual(
            client.click("@s1:e1"), {"delivery": "delivered_verified"}
        )

    def test_error_codes_raise_with_disposition(self):
        self.run_server([
            (lambda r: True,
             lambda: err_envelope("click", "STALE_REF", "ref is stale", retry="unsafe")),
        ])
        client = DaemonClient(home=self.home)
        with self.assertRaises(LunaDesktopError) as ctx:
            client.click("@stale:e1")
        self.assertEqual(ctx.exception.code, "STALE_REF")
        self.assertFalse(ctx.exception.retryable)

    def test_approval_callback_resends_with_id(self):
        calls: list[dict] = []

        def script(request):
            calls.append(request)
            if "approval_id" not in request:
                return err_envelope(
                    "clipboard-set", "POLICY_DENIED", "needs approval",
                    {"approval_required": True, "approval_id": "ap-test-1",
                     "app": "*", "tier": "high"},
                )
            return ok_envelope("clipboard-set", {"delivery": "delivered_unverified"})

        self.run_server([(lambda r: True, script)])
        seen: list[dict] = []
        client = DaemonClient(home=self.home, approve=lambda req: seen.append(req) or "ap-test-1")
        self.assertEqual(
            client.call("clipboard-set", ["--value", "hello"]),
            {"delivery": "delivered_unverified"},
        )
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[1].get("approval_id"), "ap-test-1")
        self.assertEqual(seen[0]["approval_id"], "ap-test-1")

    def test_approval_declined_raises(self):
        self.run_server([
            (lambda r: True,
             lambda: err_envelope(
                 "clipboard-set", "POLICY_DENIED", "needs approval",
                 {"approval_required": True, "approval_id": "ap-test-2"})),
        ])
        client = DaemonClient(home=self.home, approve=lambda req: None)
        with self.assertRaises(LunaDesktopError) as ctx:
            client.call("clipboard-set", ["--value", "hello"])
        self.assertEqual(ctx.exception.approval_id, "ap-test-2")

    def test_session_activation(self):
        self.run_server([
            (lambda r: r["command"] == "session",
             lambda: ok_envelope("session", {"session": {"id": "run-123"}})),
            (lambda r: r["command"] == "status",
             lambda: ok_envelope("status", {"accessibility": "denied"})),
        ])
        client = DaemonClient(home=self.home)
        client.start_session("run-123")
        self.assertEqual(client.session, "run-123")

    def test_daemon_not_running(self):
        client = DaemonClient(home=self.home)
        self.assertFalse(client.running)
        with self.assertRaises(OSError):
            client.status()


@unittest.skipUnless(BIN_EXISTS, "luna-desktop binary not built")
class McpV2ClientTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="luna-py-mcp2-")
        self.home = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def test_status_snapshot_click_type_flow(self):
        with McpV2Client(binary=BIN, home=self.home, mock=True) as mcp:
            tools = mcp.tools()
            self.assertEqual(len(tools), 75)
            self.assertEqual(mcp.status()["accessibility"], "denied")
            snap = mcp.snapshot(app="FixtureApp")
            snap_id = snap["snapshot_id"]
            self.assertEqual(
                mcp.click(f"@{snap_id}:e1")["delivery"], "delivered_verified"
            )
            mcp.type_text(f"@{snap_id}:e2", "Tillie")
            got = mcp.get(f"@{snap_id}:e2")
            self.assertEqual(got["element"]["value"], "Tillie")

    def test_secret_type_is_redacted_on_disk(self):
        with McpV2Client(binary=BIN, home=self.home, mock=True) as mcp:
            snap = mcp.snapshot(app="FixtureApp")
            snap_id = snap["snapshot_id"]
            mcp.type_text(f"@{snap_id}:e2", "sk-live-pythonsdk1", secret=True)
        secret = b"sk-live-pythonsdk1"
        for path in self.home.rglob("*"):
            if path.is_file():
                self.assertNotIn(secret, path.read_bytes(), f"secret in {path}")

    def test_stale_ref_error(self):
        with McpV2Client(binary=BIN, home=self.home, mock=True) as mcp:
            with self.assertRaises(LunaDesktopError) as ctx:
                mcp.click("@stale:e1")
            self.assertIn(ctx.exception.code, ("STALE_REF", "ELEMENT_NOT_FOUND", "INVALID_ARGS", "SNAPSHOT_NOT_FOUND"))


if __name__ == "__main__":
    unittest.main()
