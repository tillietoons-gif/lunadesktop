//! The policy file: TOML at `<state root>/policy.toml` (or the
//! path in `LUNA_DESKTOP_POLICY`), versioned, user-owned.
//!
//! The file is read on every command, so edits apply without a
//! restart. A missing file is created with a commented default.
//! A malformed file, or a version this build does not understand,
//! fails closed: the engine denies everything until it is fixed.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Policy format version this build understands.
pub const POLICY_VERSION: u32 = 1;

/// Default redaction mode name.
pub const DEFAULT_REDACTION: &str = "standard";

/// Resolve the policy file path: `LUNA_DESKTOP_POLICY` wins, else
/// `<state root>/policy.toml`.
pub fn policy_path(root: &Path) -> PathBuf {
    if let Ok(path) = std::env::var("LUNA_DESKTOP_POLICY")
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    root.join("policy.toml")
}

/// One allowlist / denylist set.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListSet {
    /// App names.
    pub apps: Vec<String>,
    /// Command names or command groups.
    pub commands: Vec<String>,
    /// Window titles or ids.
    pub windows: Vec<String>,
}

/// One remembered approval, written only when the user approves
/// "always" at a prompt (explicit opt-in).
#[derive(Clone, Debug, Deserialize)]
pub struct ApprovalRule {
    /// App the approval covers (`*` means any app).
    pub app: String,
    /// Command (or `group:sub`) the approval covers.
    pub command: String,
    /// Scope: only `always` is read from the file.
    #[serde(default = "default_scope")]
    pub scope: String,
}

fn default_scope() -> String {
    "always".to_string()
}

/// Relay settings (R2): watch-link expiry. The `[relay]` table is
/// optional; a missing table or value means the 1-hour default.
/// R3 adds `control_grant_secs`: how long a host control grant
/// lasts (default 300 s = 5 minutes); a grant is separate from the
/// watch link and never extends itself.
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct RelaySettings {
    /// Watch-link lifetime in seconds (default 3600 = 1 hour, per
    /// docs/RELAY_DECISIONS.md decision (b)).
    pub link_expiry_secs: u64,
    /// Viewer-control grant lifetime in seconds (default 300).
    pub control_grant_secs: u64,
}

impl Default for RelaySettings {
    fn default() -> Self {
        Self {
            link_expiry_secs: 3600,
            control_grant_secs: 300,
        }
    }
}

/// The parsed policy file.
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct PolicyFile {
    /// Format version. Missing means 1.
    pub version: u32,
    /// Read-only mode: only low-tier (observe) commands run.
    pub read_only: bool,
    /// Redaction mode: `off`, `standard`, or `strict`.
    pub redaction: String,
    /// Relay settings (watch-link expiry).
    pub relay: RelaySettings,
    /// Allowlist (non-empty lists restrict).
    pub allow: ListSet,
    /// Denylist (wins over the allowlist).
    pub deny: ListSet,
    /// Remembered approvals (`scope = "always"`).
    pub approve: Vec<ApprovalRule>,
}

impl Default for PolicyFile {
    fn default() -> Self {
        Self {
            version: POLICY_VERSION,
            read_only: false,
            redaction: DEFAULT_REDACTION.to_string(),
            relay: RelaySettings::default(),
            allow: ListSet::default(),
            deny: ListSet::default(),
            approve: Vec::new(),
        }
    }
}

impl PolicyFile {
    /// Redaction mode, falling back to standard for unknown values.
    pub fn redaction_mode(&self) -> crate::redact::RedactionMode {
        crate::redact::RedactionMode::parse(&self.redaction)
    }
}

/// Default policy file text, with comments so the user can read and
/// edit what the agent may do.
pub fn default_policy_text() -> String {
    r#"# Luna Desktop policy — user-owned. Edit freely; Luna Desktop
# re-reads this file on every command, so edits apply at once.
# version: policy format version (currently 1).
version = 1

# read_only: when true, only low-tier (observe) commands run.
# Click, type, launch, clipboard writes and everything else are
# denied with POLICY_DENIED.
read_only = false

# redaction: off | standard | strict. Standard is the default:
# secret-shaped values are hidden in snapshots, traces, logs and
# error details. Strict also hides the names of sensitive fields.
# off keeps full values locally (explicit, local use only).
redaction = "standard"

# Relay watch links (R2): how long a watch link lives, in seconds.
# Default 3600 (1 hour). A link is renewable while its session is
# live and dead afterwards; an expired link is refused, never
# silently extended.
# R3: control_grant_secs is how long a host control grant lasts
# (default 300 = 5 minutes). A control grant is separate from the
# watch link: a watch link never carries control, and a grant never
# extends itself — the host grants again, or control ends.
[relay]
link_expiry_secs = 3600
control_grant_secs = 300

# Allowlist: when a list is non-empty, only listed apps / commands /
# windows are allowed. Empty means "allow all".
[allow]
apps = []
commands = []
windows = []

# Denylist: listed apps / commands / windows are always denied.
# Deny wins over allow.
[deny]
apps = []
commands = []
windows = []

# Remembered approvals (written only when you approve "always" at a
# prompt). Each entry allows one high-risk command on one app.
# [[approve]]
# app = "FixtureApp"
# command = "clipboard-set"
# scope = "always"
"#
    .to_string()
}

/// Load the policy file. Returns `Err(reason)` when the file exists
/// but cannot be parsed, or its version is unsupported — the engine
/// then fails closed (denies everything) instead of guessing.
pub fn load_policy_file(root: &Path) -> Result<PolicyFile, String> {
    let path = policy_path(root);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let file: PolicyFile = toml::from_str(&text)
                .map_err(|e| format!("policy file {} is invalid TOML: {e}", path.display()))?;
            if file.version != POLICY_VERSION {
                return Err(format!(
                    "policy file {} has version {}, this build understands version {}",
                    path.display(),
                    file.version,
                    POLICY_VERSION
                ));
            }
            Ok(file)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // First run: create the commented default, best effort.
            let _ = crate::write_private(&path, default_policy_text().as_bytes());
            Ok(PolicyFile::default())
        }
        Err(e) => Err(format!("cannot read policy file {}: {e}", path.display())),
    }
}

/// Append a remembered "always" approval to the policy file.
/// Explicit user opt-in only: callers must have asked the user.
/// A duplicate entry is not written twice.
pub fn append_remembered_approval(root: &Path, app: &str, command: &str) -> Result<(), String> {
    let path = policy_path(root);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let entry = format!(
        "\n[[approve]]\napp = {}\ncommand = {}\nscope = \"always\"\n",
        toml_string(app),
        toml_string(command)
    );
    if text.contains(&entry) {
        return Ok(());
    }
    let mut out = text;
    if !out.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&entry);
    crate::write_private(&path, out.as_bytes())
}

/// Render a string as a TOML basic string.
fn toml_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("luna-policy-file-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    #[test]
    fn missing_file_creates_default() {
        let root = tmp_root("missing");
        let file = load_policy_file(&root).expect("load");
        assert_eq!(file.version, 1);
        assert!(!file.read_only);
        assert!(
            policy_path(&root).exists(),
            "default file should be created"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_allow_deny_and_approve() {
        let root = tmp_root("parse");
        let text = r#"
version = 1
read_only = true
redaction = "strict"
[allow]
apps = ["FixtureApp"]
commands = ["observe"]
[deny]
apps = ["EvilApp"]
[[approve]]
app = "FixtureApp"
command = "clipboard-set"
scope = "always"
"#;
        crate::write_private(&policy_path(&root), text.as_bytes()).expect("write");
        let file = load_policy_file(&root).expect("load");
        assert!(file.read_only);
        assert_eq!(file.redaction, "strict");
        assert_eq!(file.allow.apps, vec!["FixtureApp"]);
        assert_eq!(file.allow.commands, vec!["observe"]);
        assert_eq!(file.deny.apps, vec!["EvilApp"]);
        assert_eq!(file.approve.len(), 1);
        assert_eq!(file.approve[0].command, "clipboard-set");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bad_toml_and_bad_version_fail_closed() {
        let root = tmp_root("bad");
        crate::write_private(&policy_path(&root), b"version = [\n").expect("write");
        assert!(load_policy_file(&root).is_err());
        crate::write_private(&policy_path(&root), b"version = 99\n").expect("write");
        let err = load_policy_file(&root).expect_err("version 99 must fail");
        assert!(err.contains("version 99"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remembered_approval_appends_once() {
        let root = tmp_root("remember");
        let _ = load_policy_file(&root).expect("default");
        append_remembered_approval(&root, "FixtureApp", "clipboard-set").expect("append");
        append_remembered_approval(&root, "FixtureApp", "clipboard-set").expect("append again");
        let file = load_policy_file(&root).expect("reload");
        assert_eq!(file.approve.len(), 1);
        assert_eq!(file.approve[0].app, "FixtureApp");
        let _ = std::fs::remove_dir_all(&root);
    }
}
