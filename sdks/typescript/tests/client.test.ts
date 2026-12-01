/**
 * TypeScript SDK tests: unit tests against a mock daemon server (no
 * real desktop), plus MCP v2 tests against the real binary when it
 * is built (skipped otherwise). Run with `npm test` (node:test).
 */

import assert from "node:assert/strict";
import { mkdtemp, rm, readFile, readdir } from "node:fs/promises";
import * as net from "node:net";
import * as os from "node:os";
import * as path from "node:path";
import test from "node:test";

import { DaemonClient, LunaDesktopError, McpV2Client } from "../src/index.js";

const REPO = path.resolve(import.meta.dirname, "../../../..");
const BIN = process.env["LUNA_DESKTOP_BIN"] ?? path.join(REPO, "target/debug/luna-desktop");
const BIN_EXISTS = await import("node:fs").then((fs) => fs.existsSync(BIN));

type ScriptEntry = [(req: Record<string, unknown>) => boolean, (req: Record<string, unknown>) => Record<string, unknown>];

function okEnvelope(command: string, data: Record<string, unknown>) {
  return { version: "1.0", ok: true, command, data };
}

function errEnvelope(command: string, code: string, message: string, details?: Record<string, unknown>, retry = "safe") {
  const error: Record<string, unknown> = {
    code,
    message,
    disposition: { delivery: "not_delivered", retry },
  };
  if (details) error["details"] = details;
  return { version: "1.0", ok: false, command, error };
}

/** A mock daemon server: one JSON line in, one envelope line out. */
async function mockDaemon(script: ScriptEntry[]): Promise<{ home: string; socketPath: string; close: () => Promise<void> }> {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-test-"));
  const socketPath = path.join(home, "daemon.sock");
  const server = net.createServer((socket) => {
    let buffer = "";
    socket.on("data", (chunk) => {
      buffer += chunk.toString();
      if (!buffer.includes("\n")) return;
      const request = JSON.parse(buffer.trim()) as Record<string, unknown>;
      for (const [predicate, reply] of script) {
        if (predicate(request)) {
          socket.write(`${JSON.stringify(reply(request))}\n`);
          return;
        }
      }
      socket.write(`${JSON.stringify(errEnvelope(String(request["command"]), "INTERNAL", "no scripted reply"))}\n`);
    });
  });
  await new Promise<void>((resolve) => server.listen(socketPath, resolve));
  return {
    home,
    socketPath,
    close: async () => {
      await new Promise<void>((resolve) => server.close(() => resolve()));
      await rm(home, { recursive: true, force: true });
    },
  };
}

test("daemon client: snapshot/click helpers over the socket", async () => {
  const daemon = await mockDaemon([
    [(r) => r["command"] === "snapshot", () => okEnvelope("snapshot", { snapshot_id: "s1", windows: [] })],
    [(r) => r["command"] === "click", () => okEnvelope("click", { delivery: "delivered_verified" })],
  ]);
  try {
    const client = new DaemonClient(daemon.home);
    assert.equal(await client.running(), true);
    assert.deepEqual(await client.snapshot("FixtureApp"), { snapshot_id: "s1", windows: [] });
    assert.deepEqual(await client.click("@s1:e1"), { delivery: "delivered_verified" });
  } finally {
    await daemon.close();
  }
});

test("daemon client: error codes raise with disposition", async () => {
  const daemon = await mockDaemon([
    [() => true, () => errEnvelope("click", "STALE_REF", "ref is stale", undefined, "unsafe")],
  ]);
  try {
    const client = new DaemonClient(daemon.home);
    await assert.rejects(() => client.click("@stale:e1"), (err: unknown) => {
      assert.ok(err instanceof LunaDesktopError);
      assert.equal(err.code, "STALE_REF");
      assert.equal(err.retryable, false);
      return true;
    });
  } finally {
    await daemon.close();
  }
});

test("daemon client: approval callback resends with the id", async () => {
  const calls: Array<Record<string, unknown>> = [];
  const daemon = await mockDaemon([
    [
      () => true,
      (req) => {
        calls.push(req);
        if (!("approval_id" in req)) {
          return errEnvelope("clipboard-set", "POLICY_DENIED", "needs approval", {
            approval_required: true,
            approval_id: "ap-test-1",
            app: "*",
            tier: "high",
          });
        }
        return okEnvelope("clipboard-set", { delivery: "delivered_unverified" });
      },
    ],
  ]);
  try {
    const seen: Array<Record<string, unknown>> = [];
    const client = new DaemonClient(daemon.home, {
      approve: (req) => {
        seen.push(req as unknown as Record<string, unknown>);
        return "ap-test-1";
      },
    });
    assert.deepEqual(await client.call("clipboard-set", ["--value", "hello"]), {
      delivery: "delivered_unverified",
    });
    assert.equal(calls.length, 2);
    assert.equal(calls[1]?.["approval_id"], "ap-test-1");
    assert.equal(seen[0]?.["approval_id"], "ap-test-1");
  } finally {
    await daemon.close();
  }
});

test("daemon client: session activation", async () => {
  const daemon = await mockDaemon([
    [(r) => r["command"] === "session", () => okEnvelope("session", { session: { id: "run-123" } })],
  ]);
  try {
    const client = new DaemonClient(daemon.home);
    await client.startSession("run-123");
    assert.equal(client.session, "run-123");
  } finally {
    await daemon.close();
  }
});

test("daemon client: not running rejects", async () => {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-test-"));
  try {
    const client = new DaemonClient(home);
    assert.equal(await client.running(), false);
    await assert.rejects(() => client.status());
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("mcp v2 client: status/snapshot/click/type flow", { skip: !BIN_EXISTS }, async () => {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-mcp2-"));
  try {
    const mcp = new McpV2Client(BIN, { home, mock: true });
    mcp.start();
    try {
      const tools = await mcp.tools();
      assert.equal(tools.length, 75);
      assert.equal((await mcp.status())["accessibility"], "denied");
      const snap = await mcp.snapshot("FixtureApp");
      const snapId = String(snap["snapshot_id"]);
      assert.equal((await mcp.click(`@${snapId}:e1`))["delivery"], "delivered_verified");
      await mcp.typeText(`@${snapId}:e2`, "Tillie");
      const got = await mcp.get(`@${snapId}:e2`);
      const element = got["element"] as Record<string, unknown>;
      assert.equal(element["value"], "Tillie");
    } finally {
      await mcp.close();
    }
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("mcp v2 client: secret type is redacted on disk", { skip: !BIN_EXISTS }, async () => {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-mcp2-"));
  try {
    const mcp = new McpV2Client(BIN, { home, mock: true });
    mcp.start();
    try {
      const snap = await mcp.snapshot("FixtureApp");
      const snapId = String(snap["snapshot_id"]);
      await mcp.typeText(`@${snapId}:e2`, "sk-live-typescriptsdk1", { secret: true });
    } finally {
      await mcp.close();
    }
    async function walk(dir: string): Promise<string[]> {
      const out: string[] = [];
      for (const entry of await readdir(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) out.push(...(await walk(full)));
        else out.push(full);
      }
      return out;
    }
    for (const file of await walk(home)) {
      const bytes = await readFile(file);
      assert.ok(!bytes.includes(Buffer.from("sk-live-typescriptsdk1")), `secret in ${file}`);
    }
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("mcp v2 client: stale ref error", { skip: !BIN_EXISTS }, async () => {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-mcp2-"));
  try {
    const mcp = new McpV2Client(BIN, { home, mock: true });
    mcp.start();
    try {
      await assert.rejects(() => mcp.click("@stale:e1"), (err: unknown) => {
        assert.ok(err instanceof LunaDesktopError);
        assert.ok(["STALE_REF", "ELEMENT_NOT_FOUND", "INVALID_ARGS", "SNAPSHOT_NOT_FOUND"].includes(err.code));
        return true;
      });
    } finally {
      await mcp.close();
    }
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});
