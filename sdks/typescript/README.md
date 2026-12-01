# Luna Desktop — TypeScript SDK

Typed client over the daemon API (local Unix socket) and over MCP v2
(stdio). Same error codes as the CLI: a failed envelope throws
`LunaDesktopError` with the CLI's `code` and delivery/retry
`disposition`. Policy denials surface as errors; approvals go through
a callback you supply.

No runtime dependencies — Node 18+ standard library only. TypeScript
is a devDependency for building. Not published to npm; use it from
this checkout.

## Install

```sh
cd sdks/typescript
npm install   # installs typescript (devDependency) only
npm run build
```

## Daemon client

```ts
import { DaemonClient, LunaDesktopError } from "@luna-desktop/sdk";

// The daemon must be running: luna-desktop daemon start
const client = new DaemonClient();
const snap = await client.snapshot("FixtureApp");
const id = snap.snapshot_id as string;
console.log(await client.click(`@${id}:e1`)); // { delivery: "delivered_verified", ... }
console.log(await client.typeText(`@${id}:e2`, "Tillie"));
```

With an approval callback:

```ts
const client = new DaemonClient(undefined, {
  approve: (req) => {
    console.log("approval needed:", req.command, req.reason);
    return undefined; // decline; return an id to approve
  },
});
```

## MCP v2 client

```ts
import { McpV2Client } from "@luna-desktop/sdk";

const mcp = new McpV2Client();
mcp.start();
try {
  console.log(await mcp.status());
  const snap = await mcp.snapshot("FixtureApp");
  const id = snap.snapshot_id as string;
  // Secret-typed: redacted end to end, never in a trace.
  await mcp.typeText(`@${id}:e2`, "sk-live-...", { secret: true });
} finally {
  await mcp.close();
}
```

## Errors

```ts
import { LunaDesktopError } from "@luna-desktop/sdk";

try {
  await client.click("@stale:e1");
} catch (err) {
  if (err instanceof LunaDesktopError) {
    console.log(err.code); // STALE_REF
    console.log(err.retryable); // false
    console.log(err.approvalId); // pending approval id, for POLICY_DENIED
  }
}
```

## Example

`examples/basic.mjs` runs the full flow against a mock daemon (the
real `luna-desktop` daemon binary with the FixtureApp mock adapter)
in a throwaway state root:

```sh
npm run example
```

## Tests

```sh
npm test
```

Unit tests run against a mock daemon server (no real desktop). The
MCP v2 tests spawn the real `luna-desktop` binary when it is built
(`LUNA_DESKTOP_BIN`, else `target/debug/luna-desktop`); they skip
when no binary is found. Tests use the Node built-in test runner
(`node:test`); no test framework is installed.
