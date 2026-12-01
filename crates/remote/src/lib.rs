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
//! handshake against the host. Live screen relay (R1, watch-only)
//! rides the same connection: `serve_with_relay` adds a
//! `relay.watch` stream of binary fragmented-MP4 frames plus the
//! viewer page on the same loopback port. There is no control
//! channel in R1.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod cert;
pub mod client;
pub mod server;

pub use cert::{cert_paths, ensure_cert, ensure_cert_with_sans};
pub use client::{RemoteClient, connect_once};
pub use server::{
    Handler, RelayControl, RelayEvent, RelayFactory, RelaySource, active_path, lan_ipv4, serve,
    serve_with_relay,
};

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
