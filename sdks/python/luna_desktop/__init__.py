"""Luna Desktop Python SDK: typed client over the daemon API (local
socket) and over MCP v2 (stdio).

Same error codes as the CLI: a failed envelope raises
:class:`LunaDesktopError` with the CLI's ``code`` and
``disposition``. Policy denials surface as errors; approvals are
handled by a callback the caller supplies.
"""

from .client import DaemonClient, McpV2Client, connect_daemon
from .errors import LunaDesktopError

__all__ = ["DaemonClient", "McpV2Client", "LunaDesktopError", "connect_daemon"]
__version__ = "0.1.0"
