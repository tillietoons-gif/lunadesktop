//! Task file types and the small helpers the task loop uses:
//! step/file/report shapes and the verify/error-code helpers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use luna_desktop_core::error::ErrorCode;
use luna_desktop_core::policy::InteractionPolicy;

/// One step of a task file.
#[derive(Clone, Debug, Deserialize)]
pub struct TaskStep {
    /// Step kind: `snapshot`, `action`, `verify`, `wait`.
    pub kind: String,
    /// Command for `action` steps (e.g. `click`, `type`, `check`).
    #[serde(default)]
    pub command: Option<String>,
    /// Ref for `action`/`verify` steps. `@last:e<N>` means the most
    /// recent snapshot taken by this task.
    #[serde(default, rename = "ref")]
    pub ref_: Option<String>,
    /// Identity to resolve instead of a ref: role/name/description.
    #[serde(default)]
    pub identity: Option<Value>,
    /// Value for `type`/`set-value`/`select`/`press` steps.
    #[serde(default)]
    pub value: Option<String>,
    /// App for `snapshot` steps.
    #[serde(default)]
    pub app: Option<String>,
    /// Vision snapshot (`snapshot --vision`) for `snapshot` steps.
    #[serde(default)]
    pub vision: bool,
    /// Milliseconds for `wait` steps.
    #[serde(default)]
    pub ms: Option<u64>,
    /// Retry policy: `"safe"` (default) or `"unsafe"`.
    #[serde(default = "default_retry")]
    pub retry: String,
    /// Expected element fields for `verify` steps.
    #[serde(default)]
    pub expect: Option<Value>,
    /// Per-step timeout in milliseconds (default 5,000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Approval id for a high-risk action step (second call of an
    /// approval flow). Without it the step is denied.
    #[serde(default)]
    pub approval_id: Option<String>,
    /// Dry-run this step: report what would happen without acting.
    #[serde(default)]
    pub dry_run: Option<bool>,
}

fn default_retry() -> String {
    "safe".to_string()
}

/// A task file: name + steps.
#[derive(Clone, Debug, Deserialize)]
pub struct TaskFile {
    /// Task name.
    #[serde(default)]
    pub name: String,
    /// Steps, in order.
    pub steps: Vec<TaskStep>,
    /// Dry-run the whole task: every action step reports what it
    /// would do without acting.
    #[serde(default)]
    pub dry_run: bool,
}

/// Report for one executed step.
#[derive(Clone, Debug, Serialize)]
pub struct StepReport {
    /// Step index (0-based).
    pub index: usize,
    /// Step kind.
    pub kind: String,
    /// Command, when the step has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Whether the step succeeded.
    pub ok: bool,
    /// Dispatch attempts made.
    pub attempts: usize,
    /// Whether a mid-task re-resolve recovered this step.
    pub recovered: bool,
    /// Success payload, when the step succeeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Error body, when the step failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
    /// Step latency in milliseconds.
    pub latency_ms: u64,
}

/// Report for a whole task run.
#[derive(Clone, Debug, Serialize)]
pub struct TaskReport {
    /// Task name.
    pub name: String,
    /// Whether every step succeeded.
    pub ok: bool,
    /// Per-step reports, in order (the full trace on failure too).
    pub steps: Vec<StepReport>,
    /// Index of the step that stopped the task, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<usize>,
    /// Error body of the stopping failure, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Options for a task run: interaction policy, session, mode,
/// policy engine, and dry-run. Bundled so the run functions stay
/// under clippy's argument limit.
#[derive(Clone)]
pub struct TaskRunOptions {
    /// Headless / headed policy.
    pub policy: InteractionPolicy,
    /// Selected session id, if any.
    pub session_id: Option<String>,
    /// Whether the mock adapter is in use.
    pub mock: bool,
    /// Whether the run happens inside the daemon.
    pub daemon_mode: bool,
    /// Policy engine (TOML file, approvals, audit log).
    pub engine: std::sync::Arc<luna_desktop_policy::PolicyEngine>,
    /// Dry-run the whole task.
    pub dry_run: bool,
}

impl TaskRunOptions {
    /// Build options for a task run.
    pub fn new(
        policy: InteractionPolicy,
        session_id: Option<String>,
        mock: bool,
        daemon_mode: bool,
        engine: std::sync::Arc<luna_desktop_policy::PolicyEngine>,
        dry_run: bool,
    ) -> Self {
        Self {
            policy,
            session_id,
            mock,
            daemon_mode,
            engine,
            dry_run,
        }
    }
}

/// First expected field that does not match the live element.
pub(crate) fn first_mismatch(element: &Value, expect: &Value) -> Option<String> {
    let expected = expect.as_object()?;
    for (key, want) in expected {
        let got = element.get(key);
        if got != Some(want) {
            return Some(format!(
                "{key}: expected {want}, got {}",
                got.cloned().unwrap_or(Value::Null)
            ));
        }
    }
    None
}

/// Map a wire error code string back to `ErrorCode`.
pub(crate) fn code_from_str(code: &str) -> ErrorCode {
    match code {
        "PERM_DENIED" => ErrorCode::PermDenied,
        "ELEMENT_NOT_FOUND" => ErrorCode::ElementNotFound,
        "APP_NOT_FOUND" => ErrorCode::AppNotFound,
        "ACTION_FAILED" => ErrorCode::ActionFailed,
        "ACTION_NOT_SUPPORTED" => ErrorCode::ActionNotSupported,
        "STALE_REF" => ErrorCode::StaleRef,
        "AMBIGUOUS_TARGET" => ErrorCode::AmbiguousTarget,
        "WINDOW_NOT_FOUND" => ErrorCode::WindowNotFound,
        "PLATFORM_NOT_SUPPORTED" => ErrorCode::PlatformNotSupported,
        "TIMEOUT" => ErrorCode::Timeout,
        "INVALID_ARGS" => ErrorCode::InvalidArgs,
        "NOTIFICATION_NOT_FOUND" => ErrorCode::NotificationNotFound,
        "SNAPSHOT_NOT_FOUND" => ErrorCode::SnapshotNotFound,
        "SANDBOX_NOT_FOUND" => ErrorCode::SandboxNotFound,
        "POLICY_DENIED" => ErrorCode::PolicyDenied,
        "APP_UNRESPONSIVE" => ErrorCode::AppUnresponsive,
        _ => ErrorCode::Internal,
    }
}
