/**
 * Clients: {@link DaemonClient} over the local daemon socket and
 * {@link McpV2Client} over MCP v2 stdio.
 *
 * Both speak the same JSON envelope as the CLI and throw
 * {@link LunaDesktopError} on failure. Policy denials surface as
 * errors; pass `approve` (a callback receiving the pending approval
 * request and returning an approval id, or `undefined` to decline)
 * and the client re-sends the call once with that id.
 */

import { spawn, type ChildProcessByStdio } from "node:child_process";
import * as fs from "node:fs";
import * as net from "node:net";
import * as os from "node:os";
import * as path from "node:path";
import type { Readable, Writable } from "node:stream";

import { LunaDesktopError, type Envelope } from "./errors.js";

export type ApproveCallback = (request: {
  approval_id: string;
  command: string;
  app: string;
  tier?: string;
  reason: string;
}) => string | undefined | Promise<string | undefined>;

const DEFAULT_HOME = path.join(os.homedir(), ".luna-desktop");

function stateRoot(home?: string): string {
  return home ?? process.env["LUNA_DESKTOP_HOME"] ?? DEFAULT_HOME;
}

function check(envelope: Envelope): Record<string, unknown> {
  if (envelope.ok) {
    return envelope.data ?? {};
  }
  throw LunaDesktopError.fromEnvelope(envelope);
}

function approvalRequest(error: LunaDesktopError, command: string) {
  return {
    approval_id: error.approvalId ?? "",
    command,
    app: String(error.details["app"] ?? "*"),
    tier: typeof error.details["tier"] === "string" ? error.details["tier"] : undefined,
    reason: String(error.details["reason"] ?? ""),
  };
}

export interface ClientOptions {
  session?: string;
  agentId?: string;
  headed?: boolean;
  mock?: boolean;
  approve?: ApproveCallback;
  timeoutMs?: number;
}

/** Typed client over the daemon's local Unix socket. */
export class DaemonClient {
  readonly root: string;
  session: string | undefined;
  readonly agentId: string | undefined;
  readonly headed: boolean;
  readonly mock: boolean;
  readonly approve?: ApproveCallback;
  readonly timeoutMs: number;

  constructor(home?: string, options: ClientOptions = {}) {
    this.root = stateRoot(home);
    this.session = options.session ?? process.env["LUNA_DESKTOP_SESSION"];
    this.agentId = options.agentId ?? process.env["LUNA_DESKTOP_AGENT_ID"];
    this.headed = options.headed ?? false;
    this.mock = options.mock ?? process.env["LUNA_DESKTOP_MOCK"] === "1";
    this.approve = options.approve;
    this.timeoutMs = options.timeoutMs ?? 120_000;
  }

  get socketPath(): string {
    return path.join(this.root, "daemon.sock");
  }

  /** Whether a daemon answers on the socket right now. */
  async running(): Promise<boolean> {
    return new Promise((resolve) => {
      const socket = net.connect(this.socketPath);
      socket.once("connect", () => {
        socket.end();
        resolve(true);
      });
      socket.once("error", () => resolve(false));
    });
  }

  async call(
    command: string,
    args: string[] = [],
    options: { session?: string; dryRun?: boolean; approvalId?: string } = {},
  ): Promise<Record<string, unknown>> {
    const request: Record<string, unknown> = {
      command,
      args,
      session: options.session ?? this.session ?? null,
      headed: this.headed,
      mock: this.mock,
      dry_run: options.dryRun ?? false,
      agent_id: this.agentId ?? null,
    };
    if (options.approvalId) {
      request["approval_id"] = options.approvalId;
    }
    let envelope = await this.send(request);
    if (!envelope.ok) {
      const error = LunaDesktopError.fromEnvelope(envelope);
      const pending = error.approvalId;
      if (pending && this.approve) {
        const approved = await this.approve(approvalRequest(error, command));
        if (approved) {
          envelope = await this.send({ ...request, approval_id: approved });
          return check(envelope);
        }
      }
      throw error;
    }
    return check(envelope);
  }

  private send(request: Record<string, unknown>): Promise<Envelope> {
    return new Promise((resolve, reject) => {
      const socket = net.connect(this.socketPath);
      const timer = setTimeout(() => {
        socket.destroy(new Error("daemon request timed out"));
      }, this.timeoutMs);
      let buffer = "";
      socket.once("error", (err) => {
        clearTimeout(timer);
        reject(err);
      });
      socket.on("data", (chunk) => {
        buffer += chunk.toString();
        if (buffer.includes("\n")) {
          clearTimeout(timer);
          socket.end();
          try {
            resolve(JSON.parse(buffer.trim()) as Envelope);
          } catch (err) {
            reject(
              new LunaDesktopError("INTERNAL", `daemon returned invalid JSON: ${String(err)}`),
            );
          }
        }
      });
      socket.write(`${JSON.stringify(request)}\n`);
    });
  }

  // -- convenience helpers -------------------------------------

  snapshot(app?: string): Promise<Record<string, unknown>> {
    return this.call("snapshot", app ? ["--app", app] : []);
  }

  click(ref: string): Promise<Record<string, unknown>> {
    return this.call("click", [ref]);
  }

  typeText(ref: string, value: string): Promise<Record<string, unknown>> {
    return this.call("type", [ref, "--value", value]);
  }

  get(ref: string): Promise<Record<string, unknown>> {
    return this.call("get", [ref]);
  }

  wait(options: {
    waitFor?: string;
    waitForGone?: string;
    timeoutMs?: number;
  }): Promise<Record<string, unknown>> {
    const args: string[] = [];
    if (options.waitFor) args.push("--wait-for", options.waitFor);
    if (options.waitForGone) args.push("--wait-for-gone", options.waitForGone);
    args.push("--wait-timeout", String(options.timeoutMs ?? 30_000));
    return this.call("wait", args);
  }

  listWindows(): Promise<Record<string, unknown>> {
    return this.call("list-windows");
  }

  status(): Promise<Record<string, unknown>> {
    return this.call("status");
  }

  async startSession(sessionId?: string): Promise<Record<string, unknown>> {
    const data = await this.call("session", ["start", ...(sessionId ? ["--id", sessionId] : [])]);
    const started = (data["session"] as Record<string, unknown> | undefined)?.["id"];
    if (typeof started === "string") {
      this.session = started;
    }
    return data;
  }

  /** The shared redacted event stream (N8). */
  events(limit = 100): Promise<Record<string, unknown>> {
    return this.call("daemon", ["events", "--limit", String(limit)]);
  }
}

export function connectDaemon(home?: string, options?: ClientOptions): DaemonClient {
  return new DaemonClient(home, options);
}

function findBinary(): string {
  if (process.env["LUNA_DESKTOP_BIN"]) return process.env["LUNA_DESKTOP_BIN"];
  for (const dir of (process.env["PATH"] ?? "").split(path.delimiter)) {
    const candidate = path.join(dir, "luna-desktop");
    if (fs.existsSync(candidate)) return candidate;
  }
  // Repo layout: sdks/typescript/src -> repo root is three up.
  const here = new URL(import.meta.url).pathname;
  for (const candidate of [
    path.resolve(here, "../../../../target/debug/luna-desktop"),
    path.resolve(here, "../../../../target/release/luna-desktop"),
  ]) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return "luna-desktop";
}

/** Typed client over MCP v2 stdio: spawns `luna-desktop mcp --v2`. */
export class McpV2Client {
  readonly binary: string;
  readonly root: string;
  readonly approve?: ApproveCallback;
  readonly timeoutMs: number;
  readonly mock: boolean;
  session: string | undefined;
  private proc: ChildProcessByStdio<Writable, Readable, null> | undefined;
  private nextId = 1;
  private buffer = "";
  private pending = new Map<
    number,
    { resolve: (value: Record<string, unknown>) => void; reject: (err: Error) => void }
  >();

  constructor(binary?: string, options: { home?: string; approve?: ApproveCallback; timeoutMs?: number; mock?: boolean } = {}) {
    this.binary = binary ?? findBinary();
    this.root = stateRoot(options.home);
    this.approve = options.approve;
    this.timeoutMs = options.timeoutMs ?? 30_000;
    this.mock = options.mock ?? process.env["LUNA_DESKTOP_MOCK"] === "1";
  }

  start(): void {
    const env = { ...process.env, LUNA_DESKTOP_HOME: this.root, LUNA_DESKTOP_MOCK: this.mock ? "1" : "0" };
    this.proc = spawn(this.binary, ["mcp", "--v2"], { env, stdio: ["pipe", "pipe", "inherit"] });
    this.proc.stdout.on("data", (chunk: Buffer) => this.onData(chunk.toString()));
    this.proc.on("exit", () => {
      for (const { reject } of this.pending.values()) {
        reject(new LunaDesktopError("INTERNAL", "MCP v2 server exited"));
      }
      this.pending.clear();
    });
    // initialize is best-effort here; the first real call carries it.
    this.request("initialize", {}).catch(() => undefined);
  }

  async close(): Promise<void> {
    if (!this.proc) return;
    const proc = this.proc;
    this.proc = undefined;
    proc.stdin.end();
    await new Promise<void>((resolve) => {
      proc.once("exit", () => resolve());
      setTimeout(() => {
        proc.kill();
        resolve();
      }, 5000);
    });
  }

  private onData(text: string): void {
    this.buffer += text;
    let newline = this.buffer.indexOf("\n");
    while (newline >= 0) {
      const line = this.buffer.slice(0, newline);
      this.buffer = this.buffer.slice(newline + 1);
      newline = this.buffer.indexOf("\n");
      if (!line.trim()) continue;
      let message: Record<string, unknown>;
      try {
        message = JSON.parse(line) as Record<string, unknown>;
      } catch {
        continue;
      }
      if (message["method"] === "notifications/progress") continue;
      const id = message["id"];
      if (typeof id === "number") {
        const waiter = this.pending.get(id);
        if (waiter) {
          this.pending.delete(id);
          waiter.resolve(message);
        }
      }
    }
  }

  private request(method: string, params: Record<string, unknown>): Promise<Record<string, unknown>> {
    if (!this.proc) throw new LunaDesktopError("INTERNAL", "MCP v2 client is not started");
    const id = this.nextId++;
    const line = `${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new LunaDesktopError("TIMEOUT", `MCP v2 request ${method} timed out`));
      }, this.timeoutMs);
      this.pending.set(id, {
        resolve: (value) => {
          clearTimeout(timer);
          resolve(value);
        },
        reject: (err) => {
          clearTimeout(timer);
          reject(err);
        },
      });
      this.proc?.stdin.write(line);
    });
  }

  async callTool(name: string, args: Record<string, unknown> = {}): Promise<Record<string, unknown>> {
    const argsWithSession: Record<string, unknown> = { ...args };
    if (this.session !== undefined && !("session" in argsWithSession)) {
      argsWithSession["session"] = this.session;
    }
    if (!("timeout_ms" in argsWithSession)) {
      argsWithSession["timeout_ms"] = this.timeoutMs;
    }
    const response = await this.request("tools/call", { name, arguments: argsWithSession });
    const result = (response["result"] as Record<string, unknown> | undefined) ?? {};
    const content = (result["content"] as Array<Record<string, unknown>> | undefined) ?? [];
    const text = String(content[0]?.["text"] ?? "");
    let envelope: Envelope;
    try {
      envelope = JSON.parse(text) as Envelope;
    } catch {
      throw new LunaDesktopError("INTERNAL", `MCP v2 tool ${name} returned non-envelope text`);
    }
    if (!envelope.ok) {
      const error = LunaDesktopError.fromEnvelope(envelope);
      const pending = error.approvalId;
      if (pending && this.approve) {
        const approved = await this.approve(approvalRequest(error, name));
        if (approved) {
          return this.callTool(name, { ...args, approval_id: approved });
        }
      }
      throw error;
    }
    return check(envelope);
  }

  async tools(): Promise<Array<Record<string, unknown>>> {
    const response = await this.request("tools/list", {});
    const result = (response["result"] as Record<string, unknown> | undefined) ?? {};
    return (result["tools"] as Array<Record<string, unknown>> | undefined) ?? [];
  }

  // -- convenience helpers -------------------------------------

  snapshot(app?: string): Promise<Record<string, unknown>> {
    return this.callTool("desktop_snapshot", app ? { app } : {});
  }

  click(ref: string): Promise<Record<string, unknown>> {
    return this.callTool("desktop_click", { ref });
  }

  typeText(ref: string, value: string, options: { secret?: boolean } = {}): Promise<Record<string, unknown>> {
    if (options.secret) {
      return this.callTool("desktop_type", { ref, secret_value: value });
    }
    return this.callTool("desktop_type", { ref, value });
  }

  get(ref: string): Promise<Record<string, unknown>> {
    return this.callTool("desktop_get", { ref });
  }

  status(): Promise<Record<string, unknown>> {
    return this.callTool("desktop_status", {});
  }

  async startSession(sessionId?: string): Promise<Record<string, unknown>> {
    const data = await this.callTool("desktop_session_start", sessionId ? { id: sessionId } : {});
    const started = (data["session"] as Record<string, unknown> | undefined)?.["id"];
    if (typeof started === "string") {
      this.session = started;
    }
    return data;
  }
}
