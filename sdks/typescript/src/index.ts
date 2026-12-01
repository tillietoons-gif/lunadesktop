/** Luna Desktop TypeScript SDK: typed client over the daemon API
 * (local socket) and over MCP v2 (stdio). Same error codes as the
 * CLI. */

export { DaemonClient, McpV2Client, connectDaemon } from "./client.js";
export type { ApproveCallback, ClientOptions } from "./client.js";
export { LunaDesktopError, ERROR_CODES } from "./errors.js";
export type { Disposition, Envelope, ErrorCode, Ref, Snapshot } from "./errors.js";
