# Luna Desktop — Python SDK

Typed client over the daemon API (local Unix socket) and over MCP v2
(stdio). Same error codes as the CLI: a failed envelope raises
`LunaDesktopError` with the CLI's `code` and delivery/retry
`disposition`. Policy denials surface as errors; approvals go through
a callback you supply.

No third-party dependencies — Python 3.10+ standard library only.
Not published to PyPI; use it from this checkout.

## Install

```sh
pip install -e sdks/python
```

## Daemon client

```python
from luna_desktop import DaemonClient, LunaDesktopError

# The daemon must be running: luna-desktop daemon start
client = DaemonClient()
snap = client.snapshot(app="FixtureApp")
ref = f"@{snap['snapshot_id']}:e1"
print(client.click(ref))          # {'delivery': 'delivered_verified', ...}
print(client.type_text(f"@{snap['snapshot_id']}:e2", "Tillie"))
```

With an approval callback (high-risk actions ask once, then re-run
with the approval id):

```python
def approve(request):
    print("approval needed:", request["command"], request["reason"])
    return input("approval id (blank to decline): ") or None

client = DaemonClient(approve=approve)
client.call("clipboard-set", ["--value", "hello"])  # may prompt via approve
```

## MCP v2 client

```python
from luna_desktop import McpV2Client

with McpV2Client() as mcp:
    print(mcp.status())
    snap = mcp.snapshot(app="FixtureApp")
    ref = f"@{snap['snapshot_id']}:e2"
    # Secret-typed: redacted end to end, never in a trace.
    mcp.type_text(ref, "sk-live-...", secret=True)
```

## Errors

```python
from luna_desktop import LunaDesktopError

try:
    client.click("@stale:e1")
except LunaDesktopError as err:
    print(err.code)          # STALE_REF
    print(err.retryable)     # False
    print(err.disposition)   # {'delivery': 'not_delivered', 'retry': 'safe'|'unsafe'}
    print(err.approval_id)   # pending approval id, for POLICY_DENIED
```

## Example

`examples/basic.py` runs the full flow against a mock daemon (the
real `luna-desktop` daemon binary with the FixtureApp mock adapter)
in a throwaway state root:

```sh
python3 sdks/python/examples/basic.py
```

## Tests

```sh
python3 -m unittest discover -s sdks/python/tests -v
```

Unit tests run against a mock daemon server (no real desktop). The
MCP v2 tests spawn the real `luna-desktop` binary when it is built
(`LUNA_DESKTOP_BIN`, else `target/debug/luna-desktop`); they skip
when no binary is found.
