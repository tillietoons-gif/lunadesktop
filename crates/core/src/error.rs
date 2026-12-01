//! JSON envelope, the 17 error codes, and delivery / retry disposition.
//!
//! Every command returns one envelope: `{"version": "1.0", "ok": …,
//! "command": …, "data": …}` or `"error": …}`. Exit 0 on success, 1 on a
//! structured error, 2 on an argument / parse error.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Envelope version for Luna Desktop. Ours is a new product; do not reuse
/// the original's 2.6 / 2.7.
pub const ENVELOPE_VERSION: &str = "1.0";
/// Crate version (Phase 1 parity MVP).
pub const LUNA_VERSION: &str = "1.0.0";
/// FFI ABI major version.
pub const ABI_MAJOR: u32 = 1;

/// The 17 error codes in the spec, in spec order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    PermDenied,
    ElementNotFound,
    AppNotFound,
    ActionFailed,
    ActionNotSupported,
    StaleRef,
    AmbiguousTarget,
    WindowNotFound,
    PlatformNotSupported,
    Timeout,
    InvalidArgs,
    NotificationNotFound,
    SnapshotNotFound,
    SandboxNotFound,
    PolicyDenied,
    AppUnresponsive,
    Internal,
}

impl ErrorCode {
    /// Wire name of the code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PermDenied => "PERM_DENIED",
            Self::ElementNotFound => "ELEMENT_NOT_FOUND",
            Self::AppNotFound => "APP_NOT_FOUND",
            Self::ActionFailed => "ACTION_FAILED",
            Self::ActionNotSupported => "ACTION_NOT_SUPPORTED",
            Self::StaleRef => "STALE_REF",
            Self::AmbiguousTarget => "AMBIGUOUS_TARGET",
            Self::WindowNotFound => "WINDOW_NOT_FOUND",
            Self::PlatformNotSupported => "PLATFORM_NOT_SUPPORTED",
            Self::Timeout => "TIMEOUT",
            Self::InvalidArgs => "INVALID_ARGS",
            Self::NotificationNotFound => "NOTIFICATION_NOT_FOUND",
            Self::SnapshotNotFound => "SNAPSHOT_NOT_FOUND",
            Self::SandboxNotFound => "SANDBOX_NOT_FOUND",
            Self::PolicyDenied => "POLICY_DENIED",
            Self::AppUnresponsive => "APP_UNRESPONSIVE",
            Self::Internal => "INTERNAL",
        }
    }

    /// All 17 codes, in spec order.
    pub fn all() -> [ErrorCode; 17] {
        [
            Self::PermDenied,
            Self::ElementNotFound,
            Self::AppNotFound,
            Self::ActionFailed,
            Self::ActionNotSupported,
            Self::StaleRef,
            Self::AmbiguousTarget,
            Self::WindowNotFound,
            Self::PlatformNotSupported,
            Self::Timeout,
            Self::InvalidArgs,
            Self::NotificationNotFound,
            Self::SnapshotNotFound,
            Self::SandboxNotFound,
            Self::PolicyDenied,
            Self::AppUnresponsive,
            Self::Internal,
        ]
    }
}

/// How far an action got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Unknown,
    NotDelivered,
    DeliveryUncertain,
    DeliveredUnverified,
    DeliveredVerified,
}

impl Delivery {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::NotDelivered => "not_delivered",
            Self::DeliveryUncertain => "delivery_uncertain",
            Self::DeliveredUnverified => "delivered_unverified",
            Self::DeliveredVerified => "delivered_verified",
        }
    }
}

/// Whether retrying the action is safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Retry {
    Unknown,
    Safe,
    Unsafe,
}

impl Retry {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Safe => "safe",
            Self::Unsafe => "unsafe",
        }
    }
}

/// Delivery + retry disposition carried on every error.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Disposition {
    /// Delivery outcome.
    pub delivery: Delivery,
    /// Retry safety.
    pub retry: Retry,
}

impl Disposition {
    /// Not delivered, retry unsafe (the fail-closed default).
    pub fn not_delivered_unsafe() -> Self {
        Self {
            delivery: Delivery::NotDelivered,
            retry: Retry::Unsafe,
        }
    }

    /// Not delivered, retry safe.
    pub fn not_delivered_safe() -> Self {
        Self {
            delivery: Delivery::NotDelivered,
            retry: Retry::Safe,
        }
    }
}

/// A recovery hint. Emitted only when `retry == Safe`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoveryHint {
    /// Recovery strategy name.
    pub strategy: String,
    /// Whether a retry is allowed.
    pub retryable: bool,
}

/// Structured error carried inside the envelope.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Error code wire name.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Suggested next step for the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// Recovery hint; only present when retry is safe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryHint>,
    /// Platform-specific detail, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_detail: Option<String>,
    /// Extra structured detail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    /// Delivery / retry disposition.
    pub disposition: Disposition,
}

/// The single error type used across core and the adapters.
#[derive(Clone, Debug)]
pub struct LunaError {
    /// Error code.
    pub code: ErrorCode,
    /// Message.
    pub message: String,
    /// Suggested next step.
    pub suggestion: Option<String>,
    /// Platform-specific detail.
    pub platform_detail: Option<String>,
    /// Extra structured detail.
    pub details: Option<Value>,
    /// Disposition.
    pub disposition: Disposition,
    /// Recovery strategy (emitted only when retry is safe).
    pub recovery_strategy: Option<String>,
    /// Whether a retry is allowed.
    pub recovery_retryable: bool,
}

impl LunaError {
    /// Build an error with an explicit disposition.
    pub fn new(code: ErrorCode, message: impl Into<String>, disposition: Disposition) -> Self {
        Self {
            code,
            message: message.into(),
            suggestion: None,
            platform_detail: None,
            details: None,
            disposition,
            recovery_strategy: None,
            recovery_retryable: false,
        }
    }

    /// Fail-closed default: not delivered, retry unsafe, no recovery hint.
    pub fn closed(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(code, message, Disposition::not_delivered_unsafe())
    }

    /// Attach a suggestion.
    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }

    /// Attach platform detail.
    pub fn with_platform_detail(mut self, detail: impl Into<String>) -> Self {
        self.platform_detail = Some(detail.into());
        self
    }

    /// Attach structured detail.
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Attach a recovery hint. Only meaningful when retry is safe.
    pub fn with_recovery(mut self, strategy: impl Into<String>, retryable: bool) -> Self {
        self.recovery_strategy = Some(strategy.into());
        self.recovery_retryable = retryable;
        self
    }

    /// Set the recovery hint on this error.
    pub fn recovery_hint(&mut self, strategy: impl Into<String>, retryable: bool) {
        self.recovery_strategy = Some(strategy.into());
        self.recovery_retryable = retryable;
    }

    /// Recovery strategy, if set.
    pub fn recovery_strategy(&self) -> Option<&str> {
        self.recovery_strategy.as_deref()
    }

    /// Permission denied.
    pub fn perm_denied(message: impl Into<String>) -> Self {
        Self::closed(ErrorCode::PermDenied, message)
    }

    /// Platform not supported (fail-closed adapter default).
    pub fn platform_not_supported(message: impl Into<String>) -> Self {
        Self::closed(ErrorCode::PlatformNotSupported, message)
    }

    /// Invalid arguments (exit 2 at the CLI layer; also a structured error).
    pub fn invalid_args(message: impl Into<String>) -> Self {
        Self::closed(ErrorCode::InvalidArgs, message)
    }

    /// Action not supported.
    pub fn action_not_supported(message: impl Into<String>) -> Self {
        Self::closed(ErrorCode::ActionNotSupported, message)
    }

    /// Timeout.
    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::Timeout,
            message,
            Disposition::not_delivered_safe(),
        )
        .with_suggestion("Re-snapshot and retry; the UI may have been mid-update.")
    }

    /// Internal error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::closed(ErrorCode::Internal, message)
    }

    /// Convert into the wire error body, enforcing the rule that a
    /// recovery hint is emitted only when retry is safe.
    pub fn to_body(&self) -> ErrorBody {
        let recovery = if self.disposition.retry == Retry::Safe {
            self.recovery_strategy
                .as_ref()
                .map(|strategy| RecoveryHint {
                    strategy: strategy.clone(),
                    retryable: self.recovery_retryable,
                })
        } else {
            None
        };
        ErrorBody {
            code: self.code.as_str().to_string(),
            message: self.message.clone(),
            suggestion: self.suggestion.clone(),
            recovery,
            platform_detail: self.platform_detail.clone(),
            details: self.details.clone(),
            disposition: self.disposition.clone(),
        }
    }

    /// Recovery strategy storage (kept out of the public body builder).
    #[allow(dead_code)]
    fn _unused(&self) {}
}

/// The JSON envelope returned by every command.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    /// Envelope version, always "1.0".
    pub version: String,
    /// Whether the command succeeded.
    pub ok: bool,
    /// Command name that produced this envelope.
    pub command: String,
    /// Success payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// Error payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Envelope {
    /// Success envelope.
    pub fn ok(command: impl Into<String>, data: Value) -> Self {
        Self {
            version: ENVELOPE_VERSION.to_string(),
            ok: true,
            command: command.into(),
            data: Some(data),
            error: None,
        }
    }

    /// Error envelope.
    pub fn err(command: impl Into<String>, error: &LunaError) -> Self {
        Self {
            version: ENVELOPE_VERSION.to_string(),
            ok: false,
            command: command.into(),
            data: None,
            error: Some(error.to_body()),
        }
    }

    /// Render as a single line of JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            "{\"version\":\"1.0\",\"ok\":false,\"command\":\"internal\",\"error\":{\"code\":\"INTERNAL\",\"message\":\"envelope serialisation failed\",\"disposition\":{\"delivery\":\"unknown\",\"retry\":\"unknown\"}}}".to_string()
        })
    }
}

impl std::fmt::Display for LunaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for LunaError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seventeen_codes() {
        assert_eq!(ErrorCode::all().len(), 17);
        assert_eq!(ErrorCode::StaleRef.as_str(), "STALE_REF");
    }

    #[test]
    fn recovery_hint_only_when_retry_safe() {
        let mut err = LunaError::closed(ErrorCode::StaleRef, "gone");
        err.recovery_hint("re-snapshot", false);
        assert!(err.to_body().recovery.is_none());
        let mut safe = LunaError::new(
            ErrorCode::Timeout,
            "slow",
            Disposition::not_delivered_safe(),
        );
        safe.recovery_hint("re-snapshot", true);
        let body = safe.to_body();
        assert!(body.recovery.is_some());
        assert_eq!(
            body.recovery.map(|r| r.strategy),
            Some("re-snapshot".to_string())
        );
    }

    #[test]
    fn envelope_round_trips() {
        let env = Envelope::ok("status", serde_json::json!({"a": 1}));
        let parsed: Envelope = serde_json::from_str(&env.to_json()).expect("parse");
        assert!(parsed.ok);
        assert_eq!(parsed.version, "1.0");
    }
}
