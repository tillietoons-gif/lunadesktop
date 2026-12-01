"""Errors: the CLI's 17 error codes, raised as Python exceptions."""

from __future__ import annotations

from typing import Any, Optional

# The 17 CLI error codes (see docs/SPEC.md).
ERROR_CODES = frozenset(
    [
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
    ]
)


class LunaDesktopError(Exception):
    """A failed Luna Desktop envelope, with the CLI's code and
    delivery/retry disposition attached."""

    def __init__(
        self,
        code: str,
        message: str,
        *,
        disposition: Optional[dict] = None,
        details: Optional[dict] = None,
        suggestion: Optional[str] = None,
        command: Optional[str] = None,
    ) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message
        self.disposition = disposition or {}
        self.details = details or {}
        self.suggestion = suggestion
        self.command = command

    @classmethod
    def from_envelope(cls, envelope: dict) -> "LunaDesktopError":
        """Build the error for a failed envelope."""
        error = envelope.get("error") or {}
        return cls(
            error.get("code", "INTERNAL"),
            error.get("message", "unknown error"),
            disposition=error.get("disposition"),
            details=error.get("details"),
            suggestion=error.get("suggestion"),
            command=envelope.get("command"),
        )

    @property
    def approval_id(self) -> Optional[str]:
        """Pending approval id, when this denial needs approval."""
        if self.code != "POLICY_DENIED":
            return None
        if not self.details.get("approval_required"):
            return None
        return self.details.get("approval_id")

    @property
    def retryable(self) -> bool:
        """Whether retrying is safe, per the envelope disposition."""
        return self.disposition.get("retry") == "safe"

    def __repr__(self) -> str:  # pragma: no cover - trivial
        return f"LunaDesktopError({self.code}: {self.message})"
