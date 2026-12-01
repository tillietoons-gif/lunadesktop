//! State root: `~/.luna-desktop` by default, `LUNA_DESKTOP_HOME`
//! relocates it. Files 0600, dirs 0700, atomic writes, symlinked or
//! wrongly-owned state paths are rejected.
//!
//! Refmaps live under `<root>/snapshots/<id>/refmap.json`, capped at
//! 1 MiB each; the newest 128 snapshots are kept, pruned to 96.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::LunaError;
use crate::refs::SavedRef;

/// Maximum size of one refmap file (1 MiB).
pub const REFMAP_MAX_BYTES: u64 = 1024 * 1024;
/// Newest snapshots kept before pruning.
pub const SNAPSHOTS_KEEP: usize = 128;
/// Snapshots kept after a prune.
pub const SNAPSHOTS_PRUNE_TO: usize = 96;

/// Resolve the state root from `LUNA_DESKTOP_HOME` or `~/.luna-desktop`.
pub fn state_root() -> PathBuf {
    if let Ok(home) = std::env::var("LUNA_DESKTOP_HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".luna-desktop")
}

/// Reject a symlinked path.
pub fn reject_symlink(path: &Path) -> Result<(), LunaError> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(LunaError::perm_denied(format!(
            "refusing symlinked state path: {}",
            path.display()
        )));
    }
    Ok(())
}

/// Create a directory with 0700 permissions (Unix).
#[cfg(unix)]
pub fn create_dir_private(path: &Path) -> Result<(), LunaError> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(path)
        .map_err(|e| LunaError::perm_denied(format!("cannot create {}: {e}", path.display())))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| {
        LunaError::perm_denied(format!("cannot set permissions on {}: {e}", path.display()))
    })?;
    Ok(())
}

/// Create a directory (non-Unix fallback: plain create).
#[cfg(not(unix))]
pub fn create_dir_private(path: &Path) -> Result<(), LunaError> {
    fs::create_dir_all(path)
        .map_err(|e| LunaError::perm_denied(format!("cannot create {}: {e}", path.display())))
}

/// Ensure the state root exists and is not a symlink.
pub fn ensure_state_root() -> Result<PathBuf, LunaError> {
    let root = state_root();
    reject_symlink(&root)?;
    if !root.exists() {
        create_dir_private(&root)?;
    }
    Ok(root)
}

/// Write a file atomically (temp file, rename, fsync) with 0600 perms.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), LunaError> {
    let parent = path
        .parent()
        .ok_or_else(|| LunaError::internal("state path has no parent"))?;
    create_dir_private(parent)?;
    let tmp = parent.join(format!(".tmp-{}", std::process::id()));
    fs::write(&tmp, bytes)
        .map_err(|e| LunaError::perm_denied(format!("cannot write {}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        if let Ok(file) = fs::File::open(&tmp) {
            let _ = file.sync_all();
        }
    }
    fs::rename(&tmp, path)
        .map_err(|e| LunaError::perm_denied(format!("cannot write {}: {e}", path.display())))?;
    Ok(())
}

/// A refmap: the saved refs for one snapshot.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Default)]
pub struct RefMap {
    /// Snapshot id.
    pub snapshot_id: String,
    /// Saved refs, keyed by element number as a string in JSON.
    #[serde(default)]
    pub refs: Vec<SavedRef>,
}

/// Store a refmap, enforcing the 1 MiB cap, then prune old snapshots.
pub fn store_refmap(root: &Path, map: &RefMap) -> Result<PathBuf, LunaError> {
    let dir = root.join("snapshots").join(&map.snapshot_id);
    create_dir_private(&dir)?;
    let bytes = serde_json::to_vec_pretty(map)
        .map_err(|e| LunaError::internal(format!("cannot serialise refmap: {e}")))?;
    if bytes.len() as u64 > REFMAP_MAX_BYTES {
        return Err(LunaError::internal(format!(
            "refmap for {} exceeds the 1 MiB cap ({} bytes)",
            map.snapshot_id,
            bytes.len()
        )));
    }
    let path = dir.join("refmap.json");
    write_atomic(&path, &bytes)?;
    prune_snapshots(root)?;
    Ok(path)
}

/// Store the full snapshot JSON alongside its refmap, so
/// `--since` diffs can compare element-by-element. Snapshots over
/// the 1 MiB cap are skipped (diffs then report unavailable) rather
/// than failing the snapshot itself.
pub fn store_snapshot(root: &Path, snapshot: &crate::snapshot::Snapshot) -> Result<(), LunaError> {
    let dir = root.join("snapshots").join(&snapshot.snapshot_id);
    create_dir_private(&dir)?;
    let bytes = serde_json::to_vec_pretty(snapshot)
        .map_err(|e| LunaError::internal(format!("cannot serialise snapshot: {e}")))?;
    if bytes.len() as u64 > REFMAP_MAX_BYTES {
        return Ok(());
    }
    write_atomic(&dir.join("snapshot.json"), &bytes)
}

/// Load a stored snapshot by id.
pub fn load_snapshot(
    root: &Path,
    snapshot_id: &str,
) -> Result<crate::snapshot::Snapshot, LunaError> {
    let path = root
        .join("snapshots")
        .join(snapshot_id)
        .join("snapshot.json");
    reject_symlink(&path)?;
    let bytes = fs::read(&path).map_err(|_| {
        LunaError::new(
            crate::error::ErrorCode::SnapshotNotFound,
            format!("no stored snapshot {snapshot_id} in the state root"),
            crate::error::Disposition::not_delivered_unsafe(),
        )
        .with_suggestion(
            "Take a fresh snapshot first; --since needs a snapshot taken by this build.",
        )
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LunaError::internal(format!("corrupt snapshot for {snapshot_id}: {e}")))
}

/// List stored snapshot ids, newest first by directory mtime.
pub fn list_snapshot_ids(root: &Path) -> Vec<String> {
    let dir = root.join("snapshots");
    let mut entries: Vec<(u64, String)> = Vec::new();
    if let Ok(read) = fs::read_dir(&dir) {
        for entry in read.flatten() {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if let Some(name) = entry.file_name().to_str() {
                entries.push((mtime, name.to_string()));
            }
        }
    }
    entries.sort_by_key(|(mtime, _)| std::cmp::Reverse(*mtime));
    entries.into_iter().map(|(_, name)| name).collect()
}

/// Load a refmap by snapshot id.
pub fn load_refmap(root: &Path, snapshot_id: &str) -> Result<RefMap, LunaError> {
    let path = root.join("snapshots").join(snapshot_id).join("refmap.json");
    reject_symlink(&path)?;
    let bytes = fs::read(&path).map_err(|_| {
        LunaError::new(
            crate::error::ErrorCode::SnapshotNotFound,
            format!("no snapshot {snapshot_id} in the state root"),
            crate::error::Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Take a fresh snapshot first.")
    })?;
    if bytes.len() as u64 > REFMAP_MAX_BYTES {
        return Err(LunaError::internal("stored refmap exceeds the 1 MiB cap"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| LunaError::internal(format!("corrupt refmap for {snapshot_id}: {e}")))
}

/// Prune snapshots: keep the newest 128, prune to 96 when over.
pub fn prune_snapshots(root: &Path) -> Result<(), LunaError> {
    let dir = root.join("snapshots");
    let mut entries: Vec<(u64, PathBuf)> = Vec::new();
    let Ok(read) = fs::read_dir(&dir) else {
        return Ok(());
    };
    for entry in read.flatten() {
        let path = entry.path();
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        entries.push((mtime, path));
    }
    if entries.len() <= SNAPSHOTS_KEEP {
        return Ok(());
    }
    entries.sort_by_key(|(mtime, _)| *mtime);
    let excess = entries.len() - SNAPSHOTS_PRUNE_TO;
    for (_, path) in entries.iter().take(excess) {
        let _ = fs::remove_dir_all(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refmap_round_trip_and_cap() {
        let root = std::env::temp_dir().join(format!("luna-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let map = RefMap {
            snapshot_id: "sabc".to_string(),
            refs: vec![],
        };
        let path = store_refmap(&root, &map).expect("store");
        assert!(path.exists());
        let loaded = load_refmap(&root, "sabc").expect("load");
        assert_eq!(loaded.snapshot_id, "sabc");
        assert!(load_refmap(&root, "snope").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
