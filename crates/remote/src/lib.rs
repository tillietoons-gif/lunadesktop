//! Remote mode (N5, basic tier): drive a desktop on another
//! machine over an encrypted WebSocket (WSS).
//!
//! The host binds loopback by default, generates a self-signed
//! certificate under `<root>/remote/` on first run, enforces the
//! host policy on every request (the handler dispatches through the
//! same `core::dispatch` choke point as the CLI), writes a
//! user-visible active indicator (`<root>/remote/active.json`),
//! and can be stopped from the host at any time. The client trusts
//! the host certificate explicitly (`--trust-cert`, or the cert in
//! the same state root for localhost testing) — there is no
//! trust-on-first-use and no unauthenticated fallback.
//!
//! Transport honesty: this is real TLS (rustls) over a real
//! WebSocket (tungstenite). A plain-TCP client cannot complete a
//! handshake against the host. Live screen relay is NOT part of
//! this phase (Phase 6 / 1.x).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod cert;
pub mod client;
pub mod server;

pub use cert::{cert_paths, ensure_cert};
pub use client::{RemoteClient, connect_once};
pub use server::{active_path, serve};

/// Directory holding remote state (cert, active indicator, log).
pub fn remote_dir(root: &std::path::Path) -> std::path::PathBuf {
    root.join("remote")
}

/// Install the rustls crypto provider once per process.
pub fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
    });
}
