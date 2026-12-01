//! Host control grants (R3): the separate, timed permission that
//! lets a viewer click and type — never bundled with a watch link.
//!
//! A watch link lets someone look (and pause/stop). Control is a
//! second, host-issued grant, keyed by paired device id:
//!
//! 1. The host runs `luna-desktop relay grant --device <id>
//!    [--secs N] [--window <title>]`. The grant is stored in
//!    `<root>/relay/control-grants.json` (0600, like pairing) with
//!    an expiry (default `[relay] control_grant_secs` in
//!    policy.toml, 300 s = 5 minutes).
//! 2. The viewer takes control with `relay.control-take` (its watch
//!    token proves which device it is). Taking control only works
//!    while a live grant exists for that device.
//! 3. The grant expires on its own; the host can revoke it at any
//!    time with `relay revoke --device <id>` (which also ends a
//!    live control session for that device). A grant never extends
//!    itself — the host grants again, or control ends.
//!
//! Grants are not tokens: the grant id and device id go to the
//! audit log; nothing secret is stored here (the watch token is
//! the viewer's credential, and it lives in `links.json`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One host-issued control grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlGrant {
    /// Grant id (`cg-…`), for the audit log and revocation.
    pub id: String,
    /// Paired device id this grant is for.
    pub device_id: String,
    /// Window title the grant covers, when the host scoped it to
    /// one window. `None` means the whole relay desktop: the
    /// lease is then taken on the pseudo-window `"relay-desktop"`.
    #[serde(default)]
    pub window: Option<String>,
    pub granted_at: u64,
    pub expires_at: u64,
    /// `true` once the host revoked it (revocation is permanent;
    /// the host grants again instead of un-revoking).
    #[serde(default)]
    pub revoked: bool,
}

/// Grant store on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GrantStore {
    #[serde(default)]
    pub grants: Vec<ControlGrant>,
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Random grant id from /dev/urandom (same approach as the link
/// tokens: never a fixed or guessable value).
fn random_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 12];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = file.read_exact(&mut bytes);
    } else {
        let seed = epoch_secs() ^ ((std::process::id() as u64) << 32);
        let mut state = seed;
        for byte in bytes.iter_mut() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *byte = (state >> 33) as u8;
        }
    }
    let mut id = String::from("cg-");
    for byte in bytes {
        id.push(ALPHABET[(byte as usize) % ALPHABET.len()] as char);
    }
    id
}

pub fn grants_path(root: &Path) -> PathBuf {
    root.join("relay").join("control-grants.json")
}

/// Control-grant lifetime in seconds, from policy.toml `[relay]
/// control_grant_secs` (default 300 = 5 minutes).
pub fn control_grant_secs(root: &Path) -> u64 {
    match luna_desktop_policy::file::load_policy_file(root) {
        Ok(file) => {
            let secs = file.relay.control_grant_secs;
            if secs == 0 { 300 } else { secs }
        }
        Err(_) => 300,
    }
}

pub fn read_grants(root: &Path) -> GrantStore {
    std::fs::read_to_string(grants_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_grants(root: &Path, store: &GrantStore) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(store)
        .map_err(|e| format!("cannot serialise control grants: {e}"))?;
    luna_desktop_core::state::write_atomic(&grants_path(root), &bytes).map_err(|e| e.to_string())
}

impl ControlGrant {
    /// Live means: not revoked and not expired.
    pub fn live(&self, now: u64) -> bool {
        !self.revoked && self.expires_at > now
    }
}

/// Issue a control grant for a device. A live grant for the same
/// device is replaced (one live grant per device — the newest one
/// is the host's current word on it).
pub fn grant_control(
    root: &Path,
    device_id: &str,
    secs: u64,
    window: Option<&str>,
) -> Result<ControlGrant, String> {
    if device_id.trim().is_empty() {
        return Err("device_id is required to grant control".to_string());
    }
    let now = epoch_secs();
    let lifetime = if secs == 0 {
        control_grant_secs(root)
    } else {
        secs
    };
    let grant = ControlGrant {
        id: random_id(),
        device_id: device_id.to_string(),
        window: window.map(str::to_string),
        granted_at: now,
        expires_at: now + lifetime.max(1),
        revoked: false,
    };
    let mut store = read_grants(root);
    store
        .grants
        .retain(|g| !(g.device_id == device_id && g.live(now)));
    store.grants.push(grant.clone());
    write_grants(root, &store)?;
    Ok(grant)
}

/// Revoke every live grant for a device. Returns the revoked
/// grants (empty when there was nothing live to revoke).
pub fn revoke_control(root: &Path, device_id: &str) -> Vec<ControlGrant> {
    let mut store = read_grants(root);
    let mut revoked = Vec::new();
    for grant in store.grants.iter_mut() {
        if grant.device_id == device_id && !grant.revoked {
            grant.revoked = true;
            revoked.push(grant.clone());
        }
    }
    if !revoked.is_empty() {
        let _ = write_grants(root, &store);
    }
    revoked
}

/// The live grant for a device, if any. Expired or revoked grants
/// do not count — control without a live grant is refused.
pub fn live_grant_for(root: &Path, device_id: &str) -> Option<ControlGrant> {
    let now = epoch_secs();
    read_grants(root)
        .grants
        .into_iter()
        .find(|g| g.device_id == device_id && g.live(now))
}

/// All grants (live, expired, and revoked) for `relay grants`.
pub fn list_grants(root: &Path) -> Vec<ControlGrant> {
    read_grants(root).grants
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-grants-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create tmp root");
        root
    }

    #[test]
    fn grant_is_live_until_it_expires() {
        let root = tmp_root("live");
        let grant = grant_control(&root, "dev-1", 300, None).expect("grant");
        assert!(grant.live(epoch_secs()));
        assert_eq!(live_grant_for(&root, "dev-1").unwrap().id, grant.id);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grant_without_a_device_is_refused() {
        let root = tmp_root("nodevice");
        assert!(grant_control(&root, "  ", 300, None).is_err());
        assert!(live_grant_for(&root, "  ").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn revoked_grant_is_not_live() {
        let root = tmp_root("revoke");
        let grant = grant_control(&root, "dev-1", 300, None).expect("grant");
        let revoked = revoke_control(&root, "dev-1");
        assert_eq!(revoked.len(), 1);
        assert_eq!(revoked[0].id, grant.id);
        assert!(live_grant_for(&root, "dev-1").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_grant_is_not_live() {
        let root = tmp_root("expired");
        let mut store = GrantStore::default();
        store.grants.push(ControlGrant {
            id: "cg-old".to_string(),
            device_id: "dev-1".to_string(),
            window: None,
            granted_at: epoch_secs() - 1000,
            expires_at: epoch_secs() - 10,
            revoked: false,
        });
        write_grants(&root, &store).expect("write");
        assert!(live_grant_for(&root, "dev-1").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn regranting_replaces_the_live_grant() {
        let root = tmp_root("regrant");
        let first = grant_control(&root, "dev-1", 300, None).expect("first");
        let second = grant_control(&root, "dev-1", 60, Some("FixtureApp — Main")).expect("second");
        assert_ne!(first.id, second.id);
        let live = live_grant_for(&root, "dev-1").expect("live");
        assert_eq!(live.id, second.id);
        assert_eq!(live.window.as_deref(), Some("FixtureApp — Main"));
        // The replaced grant is gone from the store: one live
        // grant per device, the newest one is the host's word.
        assert_eq!(list_grants(&root).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
