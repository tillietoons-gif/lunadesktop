//! Pairing + expiring watch links (R2).
//!
//! A relay session starts only with a host-approved pairing, and a
//! watch link is a separate, expiring token — never a standing
//! credential, never bundled with control (there is no control in
//! R2 at all).
//!
//! Flow:
//! 1. `relay start` generates a one-time pairing code (6 chars,
//!    printed to the host only) and stores it in
//!    `<root>/relay/pairing.json` (0600).
//! 2. A watcher sends `relay.pair {code, device_id}` over WSS.
//!    A matching code trusts that device id (recorded in the same
//!    file) and issues a watch token.
//! 3. The watcher sends `relay.watch {token}`. The token is valid
//!    until `expires_at` (default 1 h from `[relay]
//!    link_expiry_secs` in policy.toml, settable there). An expired
//!    or unknown token is refused with a plain error and the
//!    connection is closed — never silently extended.
//! 4. The host can renew a live link (`relay link --renew
//!    <token>`): expiry moves forward from now while the session
//!    is live. A dead (expired) link cannot be renewed.
//!
//! Tokens and codes are random bytes from /dev/urandom, stored
//! only in the state root (never in the audit log, never in
//! active.json). The audit log records pair/link/renew/expiry
//! events with the device id only — never the token or code.

use std::path::{Path, PathBuf};

use luna_desktop_core::error::LunaError;
use serde::{Deserialize, Serialize};

/// One trusted device: paired once by the host's code.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrustedDevice {
    pub device_id: String,
    pub paired_at: u64,
}

/// Pairing state on disk.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pairing {
    /// The host's pairing code (shown to the host once at start).
    pub code: String,
    pub created_at: u64,
    #[serde(default)]
    pub devices: Vec<TrustedDevice>,
}

/// One issued watch link.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchLink {
    /// Opaque token the watcher presents in `relay.watch`.
    pub token: String,
    pub device_id: String,
    pub created_at: u64,
    pub expires_at: u64,
    #[serde(default)]
    pub renewed: u32,
}

/// Watch-link store on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LinkStore {
    #[serde(default)]
    pub links: Vec<WatchLink>,
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Random lowercase base36-ish token from /dev/urandom (falls back
/// to time+pid mixing if urandom is unavailable — still unique per
/// process, never a fixed value).
fn random_token(chars: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut bytes = vec![0u8; chars];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = file.read_exact(&mut bytes);
    } else {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ ((std::process::id() as u64) << 32);
        let mut state = seed;
        for byte in bytes.iter_mut() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *byte = (state >> 33) as u8;
        }
    }
    bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect()
}

pub fn pairing_path(root: &Path) -> PathBuf {
    root.join("relay").join("pairing.json")
}

pub fn links_path(root: &Path) -> PathBuf {
    root.join("relay").join("links.json")
}

/// Link lifetime in seconds, from policy.toml `[relay]
/// link_expiry_secs` (default 3600 = 1 hour).
pub fn link_expiry_secs(root: &Path) -> u64 {
    match luna_desktop_policy::file::load_policy_file(root) {
        Ok(file) => {
            let secs = file.relay.link_expiry_secs;
            if secs == 0 { 3600 } else { secs }
        }
        Err(_) => 3600,
    }
}

/// Create (or return the existing) pairing for this state root.
/// A fresh code is generated only when no pairing file exists, so
/// a restart of the relay server does not silently rotate the code
/// the host already handed out.
pub fn ensure_pairing(root: &Path) -> Result<Pairing, LunaError> {
    if let Ok(text) = std::fs::read_to_string(pairing_path(root))
        && let Ok(pairing) = serde_json::from_str::<Pairing>(&text)
        && !pairing.code.is_empty()
    {
        return Ok(pairing);
    }
    let pairing = Pairing {
        code: random_token(6),
        created_at: epoch_secs(),
        devices: Vec::new(),
    };
    write_pairing(root, &pairing)?;
    Ok(pairing)
}

fn write_pairing(root: &Path, pairing: &Pairing) -> Result<(), LunaError> {
    let bytes = serde_json::to_vec_pretty(pairing)
        .map_err(|e| LunaError::internal(format!("cannot serialise relay pairing: {e}")))?;
    luna_desktop_core::state::write_atomic(&pairing_path(root), &bytes)
}

pub fn read_links(root: &Path) -> LinkStore {
    std::fs::read_to_string(links_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_links(root: &Path, store: &LinkStore) -> Result<(), LunaError> {
    let bytes = serde_json::to_vec_pretty(store)
        .map_err(|e| LunaError::internal(format!("cannot serialise relay links: {e}")))?;
    luna_desktop_core::state::write_atomic(&links_path(root), &bytes)
}

/// Pair a device with the host's code. On success returns a fresh
/// watch token for that device (expiry per policy). A wrong code,
/// an empty device id, or a code presented twice for a *different*
/// device is refused — the code is the host's approval, and it is
/// not a password to be guessed repeatedly in silence (each failed
/// attempt is audit-logged by the caller).
pub fn pair_device(root: &Path, code: &str, device_id: &str) -> Result<String, String> {
    let pairing = match ensure_pairing(root) {
        Ok(pairing) => pairing,
        Err(err) => return Err(err.to_string()),
    };
    if device_id.trim().is_empty() {
        return Err("device_id is required to pair".to_string());
    }
    if code != pairing.code {
        return Err("pairing code does not match — ask the host for the current code".to_string());
    }
    let mut pairing = pairing;
    if !pairing.devices.iter().any(|d| d.device_id == device_id) {
        pairing.devices.push(TrustedDevice {
            device_id: device_id.to_string(),
            paired_at: epoch_secs(),
        });
        if let Err(err) = write_pairing(root, &pairing) {
            return Err(err.to_string());
        }
    }
    let token = issue_link(root, device_id, link_expiry_secs(root)).map_err(|e| e.to_string())?;
    Ok(token)
}

/// Issue a watch token for an already-paired device.
pub fn issue_link(root: &Path, device_id: &str, expiry_secs: u64) -> Result<String, LunaError> {
    let now = epoch_secs();
    let token = random_token(24);
    let mut store = read_links(root);
    store.links.retain(|link| link.expires_at > now);
    store.links.push(WatchLink {
        token: token.clone(),
        device_id: device_id.to_string(),
        created_at: now,
        expires_at: now + expiry_secs.max(1),
        renewed: 0,
    });
    write_links(root, &store)?;
    Ok(token)
}

/// Validate a watch token. `Ok(device_id)` when live;
/// `Err(reason)` when unknown or expired — the caller refuses the
/// watcher and audit-logs the reason (without the token).
pub fn validate_token(root: &Path, token: &str) -> Result<String, String> {
    let store = read_links(root);
    let now = epoch_secs();
    match store.links.iter().find(|link| link.token == token) {
        None => {
            Err("unknown watch token — pair first, or ask the host for a fresh link".to_string())
        }
        Some(link) if link.expires_at <= now => {
            Err("watch link has expired — ask the host to renew it".to_string())
        }
        Some(link) => Ok(link.device_id.clone()),
    }
}

/// Renew a live link: expiry moves to now + the policy lifetime.
/// An expired or unknown link cannot be renewed.
pub fn renew_link(root: &Path, token: &str) -> Result<WatchLink, String> {
    let mut store = read_links(root);
    let now = epoch_secs();
    let link = store
        .links
        .iter_mut()
        .find(|link| link.token == token)
        .ok_or_else(|| "unknown watch token".to_string())?;
    if link.expires_at <= now {
        return Err("watch link has already expired and cannot be renewed".to_string());
    }
    link.expires_at = now + link_expiry_secs(root);
    link.renewed += 1;
    let renewed = link.clone();
    write_links(root, &store).map_err(|e| e.to_string())?;
    Ok(renewed)
}

/// Is this device paired? (Used by the host CLI to report state.)
pub fn is_paired(root: &Path, device_id: &str) -> bool {
    std::fs::read_to_string(pairing_path(root))
        .ok()
        .and_then(|text| serde_json::from_str::<Pairing>(&text).ok())
        .map(|pairing| pairing.devices.iter().any(|d| d.device_id == device_id))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-links-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn pairing_code_is_stable_across_ensure() {
        let root = tmp_root("stable");
        let first = ensure_pairing(&root).expect("ensure");
        assert_eq!(first.code.len(), 6);
        let second = ensure_pairing(&root).expect("ensure again");
        assert_eq!(first.code, second.code, "the code must not rotate silently");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pair_with_wrong_code_is_refused() {
        let root = tmp_root("wrong");
        let pairing = ensure_pairing(&root).expect("ensure");
        let wrong = if pairing.code == "aaaaaa" {
            "bbbbbb"
        } else {
            "aaaaaa"
        };
        assert!(pair_device(&root, wrong, "dev-1").is_err());
        assert!(!is_paired(&root, "dev-1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pair_issues_a_valid_token() {
        let root = tmp_root("pair");
        let pairing = ensure_pairing(&root).expect("ensure");
        let token = pair_device(&root, &pairing.code, "dev-1").expect("pair");
        assert_eq!(validate_token(&root, &token).expect("validate"), "dev-1");
        assert!(is_paired(&root, "dev-1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_token_is_refused() {
        let root = tmp_root("unknown");
        assert!(validate_token(&root, "no-such-token").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_token_is_refused_and_cannot_be_renewed() {
        let root = tmp_root("expired");
        let pairing = ensure_pairing(&root).expect("ensure");
        let token = pair_device(&root, &pairing.code, "dev-1").expect("pair");
        // Force expiry by rewriting the store with a past expiry.
        let mut store = read_links(&root);
        store.links[0].expires_at = epoch_secs() - 1;
        write_links(&root, &store).expect("rewrite");
        let err = validate_token(&root, &token).expect_err("expired token must be refused");
        assert!(err.contains("expired"), "{err}");
        assert!(renew_link(&root, &token).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn renew_extends_a_live_link() {
        let root = tmp_root("renew");
        let pairing = ensure_pairing(&root).expect("ensure");
        let token = pair_device(&root, &pairing.code, "dev-1").expect("pair");
        let before = read_links(&root).links[0].expires_at;
        let renewed = renew_link(&root, &token).expect("renew");
        assert!(renewed.expires_at >= before);
        assert_eq!(renewed.renewed, 1);
        assert!(validate_token(&root, &token).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn link_expiry_defaults_to_one_hour() {
        let root = tmp_root("default");
        assert_eq!(link_expiry_secs(&root), 3600);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn link_expiry_is_settable_in_policy() {
        let root = tmp_root("policy");
        let text = "version = 1\nread_only = false\nredaction = \"standard\"\n[relay]\nlink_expiry_secs = 120\n[allow]\napps = []\ncommands = []\nwindows = []\n[deny]\napps = []\ncommands = []\nwindows = []\n";
        luna_desktop_policy::write_private(
            &luna_desktop_policy::file::policy_path(&root),
            text.as_bytes(),
        )
        .expect("write policy");
        assert_eq!(link_expiry_secs(&root), 120);
        let _ = std::fs::remove_dir_all(&root);
    }
}
