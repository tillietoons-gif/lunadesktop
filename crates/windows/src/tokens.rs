//! Retained element tokens (Phase 2, E2): Windows refs resolve
//! strictly like macOS/Linux.
//!
//! The original lacked retained tokens on Windows, so a ref could
//! not be re-resolved after the UI changed. Here every element the
//! adapter hands out gets a retained token (native id + process
//! identity + stable name/description), stored in a bounded store
//! (1,024 tokens, 1-hour TTL, oldest evicted first). Resolution is
//! strict: an unknown, expired, or process-mismatched token is
//! `STALE_REF`, never a guess. The store itself is platform-neutral
//! and unit-tested on Linux; the UIA calls that mint real native ids
//! need a Windows host and are not live-verified here.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use luna_desktop_core::error::{ErrorCode, LunaError};
use luna_desktop_core::refs::SavedRef;

/// Maximum retained tokens.
pub const TOKEN_STORE_CAP: usize = 1_024;
/// Token time-to-live in milliseconds (1 hour).
pub const TOKEN_TTL_MS: u64 = 3_600_000;

/// One retained element token.
#[derive(Clone, Debug)]
pub struct RetainedToken {
    /// Token string, e.g. `uia:4242:button:Submit`.
    pub token: String,
    /// Native element id (UIA runtime id on Windows).
    pub native_id: String,
    /// Owning process id.
    pub pid: u32,
    /// Process-instance token.
    pub process_token: String,
    /// Role.
    pub role: String,
    /// Stable name.
    pub name: String,
    /// Stable description.
    pub description: String,
    /// Epoch millis when the token was minted.
    pub created_at_ms: u64,
    /// Epoch millis of last use.
    pub last_used_ms: u64,
}

impl RetainedToken {
    /// Whether the token has expired.
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.created_at_ms) > TOKEN_TTL_MS
    }
}

/// Bounded store of retained element tokens.
#[derive(Default)]
pub struct TokenStore {
    tokens: HashMap<String, RetainedToken>,
}

impl TokenStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Token key for a saved ref (stable across snapshots of the
    /// same element: process token + role + name + description).
    pub fn token_for(saved: &SavedRef) -> String {
        format!(
            "uia:{}:{}:{}:{}",
            saved.process_token, saved.role, saved.name, saved.description
        )
    }

    /// Current epoch millis.
    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Retain a token for a saved ref. Evicts the oldest token when
    /// the store is full.
    pub fn retain(&mut self, saved: &SavedRef, native_id: &str) -> String {
        let token = Self::token_for(saved);
        let now = Self::now_ms();
        if self.tokens.len() >= TOKEN_STORE_CAP
            && !self.tokens.contains_key(&token)
            && let Some(oldest) = self
                .tokens
                .iter()
                .min_by_key(|(_, t)| t.created_at_ms)
                .map(|(k, _)| k.clone())
        {
            self.tokens.remove(&oldest);
        }
        self.tokens.insert(
            token.clone(),
            RetainedToken {
                token: token.clone(),
                native_id: native_id.to_string(),
                pid: saved.pid,
                process_token: saved.process_token.clone(),
                role: saved.role.clone(),
                name: saved.name.clone(),
                description: saved.description.clone(),
                created_at_ms: now,
                last_used_ms: now,
            },
        );
        token
    }

    /// Strictly resolve a saved ref through its retained token.
    /// Unknown, expired, or process-mismatched tokens are
    /// `STALE_REF`.
    pub fn resolve(&mut self, saved: &SavedRef) -> Result<RetainedToken, LunaError> {
        let token = Self::token_for(saved);
        let now = Self::now_ms();
        let mut entry = match self.tokens.get(&token) {
            Some(entry) => entry.clone(),
            None => {
                return Err(LunaError::closed(
                    ErrorCode::StaleRef,
                    format!(
                        "no retained token for ref @{}:e{} (saved_ref_absent)",
                        saved.snapshot_id, saved.number
                    ),
                )
                .with_suggestion("Re-snapshot and use the fresh ref."));
            }
        };
        if entry.expired(now) {
            self.tokens.remove(&token);
            return Err(LunaError::closed(
                ErrorCode::StaleRef,
                format!(
                    "retained token for ref @{}:e{} expired",
                    saved.snapshot_id, saved.number
                ),
            )
            .with_suggestion("Re-snapshot and use the fresh ref."));
        }
        if entry.pid != saved.pid || entry.process_token != saved.process_token {
            return Err(LunaError::closed(
                ErrorCode::StaleRef,
                format!(
                    "retained token for ref @{}:e{} belongs to a different process instance",
                    saved.snapshot_id, saved.number
                ),
            )
            .with_suggestion("Re-snapshot and use the fresh ref."));
        }
        entry.last_used_ms = now;
        self.tokens.insert(token, entry.clone());
        Ok(entry)
    }

    /// Number of retained tokens.
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_desktop_core::refs::CaptureProof;
    use luna_desktop_core::snapshot::{Element, Window};

    fn saved_ref() -> SavedRef {
        let el = Element {
            role: "button".to_string(),
            name: "Submit".to_string(),
            description: "Submit the form".to_string(),
            ..Default::default()
        };
        let window = Window {
            id: "w1".to_string(),
            title: "Main".to_string(),
            pid: 4242,
            root: Element {
                role: "window".to_string(),
                children: vec![el.clone()],
                ..Default::default()
            },
            ..Default::default()
        };
        SavedRef::from_element("s1", 1, &el, &window, CaptureProof::Unique)
    }

    #[test]
    fn retain_and_resolve_strictly() {
        let mut store = TokenStore::new();
        let saved = saved_ref();
        let token = store.retain(&saved, "uia-runtime-7");
        assert!(token.starts_with("uia:"));
        assert_eq!(store.len(), 1);
        let resolved = store.resolve(&saved).expect("resolve");
        assert_eq!(resolved.native_id, "uia-runtime-7");
        assert_eq!(resolved.pid, 4242);
    }

    #[test]
    fn unknown_token_is_stale_ref() {
        let mut store = TokenStore::new();
        let err = store
            .resolve(&saved_ref())
            .expect_err("unknown token must fail");
        assert_eq!(err.code, ErrorCode::StaleRef);
    }

    #[test]
    fn expired_token_is_stale_ref() {
        let mut store = TokenStore::new();
        let saved = saved_ref();
        store.retain(&saved, "uia-runtime-7");
        let token = TokenStore::token_for(&saved);
        if let Some(entry) = store.tokens.get_mut(&token) {
            entry.created_at_ms = entry.created_at_ms.saturating_sub(TOKEN_TTL_MS + 1);
        }
        let err = store.resolve(&saved).expect_err("expired token must fail");
        assert_eq!(err.code, ErrorCode::StaleRef);
        assert!(store.is_empty(), "expired token is evicted on resolve");
    }

    #[test]
    fn process_mismatch_is_stale_ref() {
        let mut store = TokenStore::new();
        let saved = saved_ref();
        store.retain(&saved, "uia-runtime-7");
        let mut other = saved.clone();
        other.pid = 9999;
        let err = store.resolve(&other).expect_err("pid mismatch must fail");
        assert_eq!(err.code, ErrorCode::StaleRef);
    }

    #[test]
    fn store_caps_at_1024_evicting_oldest() {
        let mut store = TokenStore::new();
        for i in 0..(TOKEN_STORE_CAP + 5) {
            let mut saved = saved_ref();
            saved.name = format!("Button{i}");
            store.retain(&saved, "native");
        }
        assert_eq!(store.len(), TOKEN_STORE_CAP);
    }
}
