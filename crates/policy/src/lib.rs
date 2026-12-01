//! Luna Desktop policy engine: risk tiers, the TOML policy file,
//! approvals, value-based redaction, and the audit log.
//!
//! The engine is the single decision point for every action. It is
//! pure policy: it never looks at on-screen content, and an approval
//! can never be granted by on-screen text.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod approval;
pub mod audit;
pub mod engine;
pub mod file;
pub mod redact;
pub mod tiers;

pub use approval::{ApprovalDecision, ApprovalRequest, ApproverFn};
pub use audit::{AuditEntry, AuditKind};
pub use engine::{ActionRequest, Decision, PolicyEngine};
pub use file::{PolicyFile, load_policy_file, policy_path};
pub use redact::RedactionMode;
pub use tiers::RiskTier;

/// Write a file atomically (temp file, rename) with 0600 perms.
/// A small local copy of the core state helper, so this crate does
/// not depend on core (core depends on this crate instead).
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "state path has no parent".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    let tmp = parent.join(format!(".tmp-policy-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        if let Ok(file) = std::fs::File::open(&tmp) {
            let _ = file.sync_all();
        }
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(())
}
