"""Clients: :class:`DaemonClient` over the local daemon socket and
:class:`McpV2Client` over MCP v2 stdio.

Both speak the same JSON envelope as the CLI and raise
:class:`LunaDesktopError` on failure. Policy denials surface as
errors; pass ``approve`` (a callback receiving the pending approval
request dict and returning an approval id, or ``None`` to decline)
and the client re-sends the call once with that id.
"""

from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import threading
from pathlib import Path
from typing import Any, Callable, Optional

from .errors import LunaDesktopError

ApproveCallback = Callable[[dict], Optional[str]]

DEFAULT_HOME = Path.home() / ".luna-desktop"


def _state_root(home: Optional[str | Path] = None) -> Path:
    if home is not None:
        return Path(home)
    env = os.environ.get("LUNA_DESKTOP_HOME")
    return Path(env) if env else DEFAULT_HOME


def _check(envelope: dict) -> dict:
    """Return ``envelope["data"]`` or raise for a failed envelope."""
    if envelope.get("ok"):
        return envelope.get("data") or {}
    raise LunaDesktopError.from_envelope(envelope)


class DaemonClient:
    """Typed client over the daemon's local Unix socket.

    The daemon must already be running (``luna-desktop daemon
    start``). One socket connection per request, like the CLI's own
    delegation path.
    """

    def __init__(
        self,
        home: Optional[str | Path] = None,
        *,
        session: Optional[str] = None,
        agent_id: Optional[str] = None,
        headed: bool = False,
        mock: Optional[bool] = None,
        approve: Optional[ApproveCallback] = None,
        timeout: float = 120.0,
    ) -> None:
        self.root = _state_root(home)
        self.session = session or os.environ.get("LUNA_DESKTOP_SESSION")
        self.agent_id = agent_id or os.environ.get("LUNA_DESKTOP_AGENT_ID")
        self.headed = headed
        if mock is None:
            mock = os.environ.get("LUNA_DESKTOP_MOCK") == "1"
        self.mock = mock
        self.approve = approve
        self.timeout = timeout

    @property
    def socket_path(self) -> Path:
        return self.root / "daemon.sock"

    @property
    def running(self) -> bool:
        """Whether a daemon answers on the socket right now."""
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            sock.settimeout(2.0)
            sock.connect(str(self.socket_path))
            return True
        except OSError:
            return False
        finally:
            sock.close()

    def call(
        self,
        command: str,
        args: Optional[list[str]] = None,
        *,
        session: Optional[str] = None,
        dry_run: bool = False,
        approval_id: Optional[str] = None,
    ) -> dict:
        """Run one command; returns the envelope ``data``."""
        request: dict[str, Any] = {
            "command": command,
            "args": list(args or []),
            "session": session if session is not None else self.session,
            "headed": self.headed,
            "mock": self.mock,
            "dry_run": dry_run,
            "agent_id": self.agent_id,
        }
        if approval_id:
            request["approval_id"] = approval_id
        envelope = self._send(request)
        if not envelope.get("ok"):
            error = LunaDesktopError.from_envelope(envelope)
            pending = error.approval_id
            if pending and self.approve is not None:
                approved = self.approve(
                    {
                        "approval_id": pending,
                        "command": command,
                        "app": error.details.get("app", "*"),
                        "tier": error.details.get("tier"),
                        "reason": error.details.get("reason", ""),
                    }
                )
                if approved:
                    request["approval_id"] = approved
                    envelope = self._send(request)
                    return _check(envelope)
            raise error
        return _check(envelope)

    def _send(self, request: dict) -> dict:
        line = json.dumps(request).encode() + b"\n"
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(self.timeout)
        try:
            sock.connect(str(self.socket_path))
            sock.sendall(line)
            chunks: list[bytes] = []
            while True:
                chunk = sock.recv(65536)
                if not chunk:
                    break
                chunks.append(chunk)
                if b"\n" in chunk:
                    break
            raw = b"".join(chunks).decode().strip()
        finally:
            sock.close()
        try:
            return json.loads(raw)
        except (ValueError, TypeError) as exc:
            raise LunaDesktopError("INTERNAL", f"daemon returned invalid JSON: {exc}")

    # -- convenience helpers -------------------------------------

    def snapshot(self, app: Optional[str] = None) -> dict:
        """Snapshot the desktop (optionally one app)."""
        args: list[str] = []
        if app:
            args += ["--app", app]
        return self.call("snapshot", args)

    def click(self, ref: str) -> dict:
        return self.call("click", [ref])

    def type_text(self, ref: str, value: str, *, secret: bool = False) -> dict:
        """Type into a ref. With ``secret=True`` the value travels
        the MCP v2 secret path when using :class:`McpV2Client`; over
        the daemon socket it is sent as a ``--value`` argument and
        redacted from returned output by the daemon."""
        return self.call("type", [ref, "--value", value])

    def get(self, ref: str) -> dict:
        return self.call("get", [ref])

    def wait(self, *, wait_for: Optional[str] = None, wait_for_gone: Optional[str] = None,
             timeout_ms: int = 30_000) -> dict:
        args: list[str] = []
        if wait_for:
            args += ["--wait-for", wait_for]
        if wait_for_gone:
            args += ["--wait-for-gone", wait_for_gone]
        args += ["--wait-timeout", str(timeout_ms)]
        return self.call("wait", args)

    def list_windows(self) -> dict:
        return self.call("list-windows")

    def status(self) -> dict:
        return self.call("status")

    def start_session(self, session_id: Optional[str] = None) -> dict:
        """Start a session and activate it for later calls."""
        args: list[str] = []
        if session_id:
            args += ["--id", session_id]
        data = self.call("session", ["start"] + args)
        started = (data.get("session") or {}).get("id")
        if started:
            self.session = started
        return data

    def events(self, limit: int = 100) -> dict:
        """The shared redacted event stream (N8)."""
        return self.call("daemon", ["events", "--limit", str(limit)])


def connect_daemon(home: Optional[str | Path] = None, **kwargs: Any) -> DaemonClient:
    """Build a :class:`DaemonClient` for a state root."""
    return DaemonClient(home, **kwargs)


class McpV2Client:
    """Typed client over MCP v2 stdio: spawns
    ``luna-desktop mcp --v2`` and drives the same 75 tools
    in-process on the server side.

    Sessions: :meth:`start_session` activates the session for later
    calls. Secrets: pass ``secret_value`` to :meth:`type_text` (or
    ``secret=True`` with a plain value) and the value travels the
    MCP v2 secret path — never in a child argv, never in a trace.
    """

    def __init__(
        self,
        binary: Optional[str] = None,
        *,
        home: Optional[str | Path] = None,
        approve: Optional[ApproveCallback] = None,
        timeout_ms: int = 30_000,
        mock: Optional[bool] = None,
    ) -> None:
        self.binary = binary or _find_binary()
        self.root = _state_root(home)
        self.approve = approve
        self.timeout_ms = timeout_ms
        if mock is None:
            mock = os.environ.get("LUNA_DESKTOP_MOCK") == "1"
        self.mock = mock
        self.session: Optional[str] = None
        self._next_id = 1
        self._proc: Optional[subprocess.Popen] = None
        self._lock = threading.Lock()
        self._buffer = b""

    def __enter__(self) -> "McpV2Client":
        self.start()
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def start(self) -> None:
        env = dict(os.environ)
        env["LUNA_DESKTOP_HOME"] = str(self.root)
        env["LUNA_DESKTOP_MOCK"] = "1" if self.mock else "0"
        self._proc = subprocess.Popen(
            [self.binary, "mcp", "--v2"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            env=env,
        )
        self._request("initialize", {})

    def close(self) -> None:
        if self._proc is not None:
            try:
                self._proc.stdin.close()  # type: ignore[union-attr]
            except (BrokenPipeError, OSError):
                pass
            try:
                self._proc.stdout.close()  # type: ignore[union-attr]
            except (BrokenPipeError, OSError):
                pass
            try:
                self._proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self._proc.kill()
            self._proc = None

    def _request(self, method: str, params: dict) -> dict:
        assert self._proc is not None and self._proc.stdout is not None
        request_id = self._next_id
        self._next_id += 1
        line = json.dumps(
            {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
        ).encode() + b"\n"
        with self._lock:
            self._proc.stdin.write(line)  # type: ignore[union-attr]
            self._proc.stdin.flush()  # type: ignore[union-attr]
            while True:
                raw = self._proc.stdout.readline()
                if not raw:
                    raise LunaDesktopError("INTERNAL", "MCP v2 server closed the stream")
                message = json.loads(raw.decode())
                if message.get("method") == "notifications/progress":
                    continue
                if message.get("id") == request_id:
                    return message
        raise AssertionError("unreachable")

    def call_tool(self, name: str, arguments: Optional[dict] = None) -> dict:
        """Call one ``desktop_*`` tool; returns the envelope data."""
        arguments = dict(arguments or {})
        if self.session is not None and "session" not in arguments:
            arguments["session"] = self.session
        if "timeout_ms" not in arguments:
            arguments["timeout_ms"] = self.timeout_ms
        response = self._request("tools/call", {"name": name, "arguments": arguments})
        result = response.get("result") or {}
        content = (result.get("content") or [{}])[0]
        text = content.get("text", "")
        try:
            envelope = json.loads(text)
        except ValueError:
            raise LunaDesktopError("INTERNAL", f"MCP v2 tool {name} returned non-envelope text")
        if not envelope.get("ok"):
            error = LunaDesktopError.from_envelope(envelope)
            pending = error.approval_id
            if pending and self.approve is not None:
                approved = self.approve(
                    {
                        "approval_id": pending,
                        "command": name,
                        "app": error.details.get("app", "*"),
                        "tier": error.details.get("tier"),
                        "reason": error.details.get("reason", ""),
                    }
                )
                if approved:
                    arguments["approval_id"] = approved
                    return self.call_tool(name, arguments)
            raise error
        return _check(envelope)

    def tools(self) -> list[dict]:
        response = self._request("tools/list", {})
        return response.get("result", {}).get("tools", [])

    # -- convenience helpers -------------------------------------

    def snapshot(self, app: Optional[str] = None) -> dict:
        arguments: dict[str, Any] = {}
        if app:
            arguments["app"] = app
        return self.call_tool("desktop_snapshot", arguments)

    def click(self, ref: str) -> dict:
        return self.call_tool("desktop_click", {"ref": ref})

    def type_text(self, ref: str, value: str, *, secret: bool = False) -> dict:
        if secret:
            return self.call_tool("desktop_type", {"ref": ref, "secret_value": value})
        return self.call_tool("desktop_type", {"ref": ref, "value": value})

    def get(self, ref: str) -> dict:
        return self.call_tool("desktop_get", {"ref": ref})

    def status(self) -> dict:
        return self.call_tool("desktop_status", {})

    def start_session(self, session_id: Optional[str] = None) -> dict:
        arguments: dict[str, Any] = {}
        if session_id:
            arguments["id"] = session_id
        data = self.call_tool("desktop_session_start", arguments)
        started = (data.get("session") or {}).get("id")
        if started:
            self.session = started
        return data


def _find_binary() -> str:
    """Locate the luna-desktop binary: env, PATH, or the repo build."""
    env = os.environ.get("LUNA_DESKTOP_BIN")
    if env:
        return env
    found = shutil.which("luna-desktop")
    if found:
        return found
    here = Path(__file__).resolve()
    for candidate in [
        here.parents[3] / "target" / "debug" / "luna-desktop",
        here.parents[3] / "target" / "release" / "luna-desktop",
    ]:
        if candidate.exists():
            return str(candidate)
    return "luna-desktop"
