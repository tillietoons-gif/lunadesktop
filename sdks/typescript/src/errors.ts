/** Errors: the CLI's 17 error codes, raised as exceptions. */

export const ERROR_CODES = [
  "PERM_DENIED",
  "ELEMENT_NOT_FOUND",
  "APP_NOT_FOUND",
  "ACTION_FAILED",
  "ACTION_NOT_SUPPORTED",
  "STALE_REF",
  "AMBIGUOUS_TARGET",
  "WINDOW_NOT_FOUND",
  "PLATFORM_NOT_SUPPORTED",
  "TIMEOUT",
  "INVALID_ARGS",
  "NOTIFICATION_NOT_FOUND",
  "SNAPSHOT_NOT_FOUND",
  "SANDBOX_NOT_FOUND",
  "POLICY_DENIED",
  "APP_UNRESPONSIVE",
  "INTERNAL",
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

export interface Disposition {
  delivery?: string;
  retry?: string;
}

/** A failed Luna Desktop envelope, with the CLI's code and disposition. */
export class LunaDesktopError extends Error {
  readonly code: string;
  readonly disposition: Disposition;
  readonly details: Record<string, unknown>;
  readonly suggestion?: string;
  readonly command?: string;

  constructor(
    code: string,
    message: string,
    options: {
      disposition?: Disposition;
      details?: Record<string, unknown>;
      suggestion?: string;
      command?: string;
    } = {},
  ) {
    super(`${code}: ${message}`);
    this.name = "LunaDesktopError";
    this.code = code;
    this.disposition = options.disposition ?? {};
    this.details = options.details ?? {};
    this.suggestion = options.suggestion;
    this.command = options.command;
  }

  static fromEnvelope(envelope: Envelope): LunaDesktopError {
    const error = envelope.error ?? { code: "INTERNAL", message: "unknown error" };
    return new LunaDesktopError(error.code ?? "INTERNAL", error.message ?? "unknown error", {
      disposition: error.disposition,
      details: error.details,
      suggestion: error.suggestion,
      command: envelope.command,
    });
  }

  /** Pending approval id, when this denial needs approval. */
  get approvalId(): string | undefined {
    if (this.code !== "POLICY_DENIED" || !this.details["approval_required"]) {
      return undefined;
    }
    const id = this.details["approval_id"];
    return typeof id === "string" ? id : undefined;
  }

  /** Whether retrying is safe, per the envelope disposition. */
  get retryable(): boolean {
    return this.disposition.retry === "safe";
  }
}

/** The JSON envelope every command returns. */
export interface Envelope {
  version: string;
  ok: boolean;
  command: string;
  data?: Record<string, unknown>;
  error?: {
    code: string;
    message: string;
    suggestion?: string;
    disposition?: Disposition;
    details?: Record<string, unknown>;
  };
}

/** A snapshot ref, e.g. `@s8f3k2p9:e5` or a vision ref `@s8f3k2p9:v1`. */
export type Ref = string;

export interface Snapshot {
  snapshot_id: string;
  [key: string]: unknown;
}
