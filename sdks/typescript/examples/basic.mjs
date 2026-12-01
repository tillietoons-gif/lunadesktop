/**
 * Example: drive the FixtureApp mock desktop through the real
 * luna-desktop daemon, using the TypeScript SDK.
 *
 * Starts `luna-desktop daemon start` in a throwaway state root with
 * the mock adapter, snapshots, clicks Submit, types a name, and
 * stops the daemon. No real desktop is touched.
 */

import { execFile } from "node:child_process";
import { mkdtemp } from "node:fs/promises";
import * as os from "node:os";
import * as path from "node:path";
import { promisify } from "node:util";

import { DaemonClient, LunaDesktopError } from "../dist/src/index.js";

const run = promisify(execFile);
const BIN =
  process.env["LUNA_DESKTOP_BIN"] ??
  path.resolve(import.meta.dirname, "../../../target/debug/luna-desktop");

async function main() {
  const home = await mkdtemp(path.join(os.tmpdir(), "luna-ts-example-"));
  const env = { ...process.env, LUNA_DESKTOP_HOME: home, LUNA_DESKTOP_MOCK: "1" };
  delete env["DBUS_SESSION_BUS_ADDRESS"];
  console.log(`state root: ${home}`);
  console.log("daemon start:", (await run(BIN, ["daemon", "start"], { env })).stdout.trim());
  try {
    const client = new DaemonClient(home, { mock: true });
    for (let i = 0; i < 50 && !(await client.running()); i++) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    const snap = await client.snapshot("FixtureApp");
    const id = snap["snapshot_id"];
    console.log(`snapshot ${id}`);
    console.log("click Submit:", await client.click(`@${id}:e1`));
    console.log("type Name:", await client.typeText(`@${id}:e2`, "Tillie"));
    const got = await client.get(`@${id}:e2`);
    console.log("Name value:", got["element"].value);
    console.log("status:", (await client.status())["accessibility"]);
    try {
      await client.click("@stale:e1");
    } catch (err) {
      if (err instanceof LunaDesktopError) {
        console.log(`expected error: ${err.code} (retryable=${err.retryable})`);
      } else {
        throw err;
      }
    }
  } finally {
    console.log("daemon stop:", (await run(BIN, ["daemon", "stop"], { env })).stdout.trim());
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
