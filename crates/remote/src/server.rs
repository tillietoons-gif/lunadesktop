//! WSS host: binds loopback, serves one JSON request per WebSocket
//! message, dispatches each through the caller-supplied handler
//! (which must run the same policy choke point as the CLI), and
//! keeps a user-visible active indicator while it runs.
//!
//! The handler is `Fn(&Value) -> Envelope`: the CLI supplies a
//! closure that delegates to the local daemon when it is running,
//! else dispatches statelessly. The host never invents policy.

use std::io::Write;
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tungstenite::{Message, accept};

use luna_desktop_core::error::{Envelope, LunaError};

/// Handler for one remote request object.
pub type Handler = dyn Fn(&Value) -> Envelope + Send + Sync;

/// Path of the active indicator file.
pub fn active_path(root: &std::path::Path) -> std::path::PathBuf {
    crate::remote_dir(root).join("active.json")
}

/// Append one line to the remote log (connections, stops).
pub fn log_line(root: &std::path::Path, line: &str) {
    let path = crate::remote_dir(root).join("remote.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "[{}] {line}", epoch_secs());
    }
}

/// Current epoch seconds.
pub fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Serve forever on `127.0.0.1:port` (`port 0` picks an ephemeral
/// port; the actual port is written to the active indicator and
/// printed on stdout as JSON). Returns only on error. The active
/// indicator is written before the first accept and removed when
/// the server exits cleanly; a killed host leaves a stale file
/// whose pid no longer exists, which `status` reports as stale.
pub fn serve(root: &std::path::Path, port: u16, handler: Arc<Handler>) -> Result<(), LunaError> {
    crate::install_crypto_provider();
    let (cert_pem, key_pem) = crate::ensure_cert(root)?;
    let certs = crate::cert::parse_certs(&cert_pem)?;
    let key = crate::cert::parse_key(&key_pem)?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| LunaError::internal(format!("cannot build remote TLS config: {e}")))?;
    let config = Arc::new(config);
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
        LunaError::internal(format!("cannot bind remote host on 127.0.0.1:{port}: {e}"))
    })?;
    let actual_port = listener
        .local_addr()
        .map_err(|e| LunaError::internal(format!("cannot read remote bind address: {e}")))?
        .port();
    let dir = crate::remote_dir(root);
    luna_desktop_core::state::create_dir_private(&dir)?;
    let active = json!({
        "active": true,
        "url": format!("wss://127.0.0.1:{actual_port}"),
        "port": actual_port,
        "pid": std::process::id(),
        "started_at": epoch_secs(),
        "transport": "wss",
        "note": "Remote control is ACTIVE. Anyone who can reach this port and holds the host certificate can drive this desktop under host policy. Stop it with `luna-desktop remote stop`.",
    });
    luna_desktop_core::state::write_atomic(
        &active_path(root),
        serde_json::to_vec_pretty(&active)
            .map_err(|e| LunaError::internal(format!("cannot write active indicator: {e}")))?
            .as_slice(),
    )?;
    log_line(
        root,
        &format!("remote host started on wss://127.0.0.1:{actual_port}"),
    );
    println!(
        "{}",
        Envelope::ok(
            "remote",
            json!({"serving": true, "url": format!("wss://127.0.0.1:{actual_port}"), "port": actual_port, "transport": "wss"})
        )
        .to_json()
    );
    let _ = std::io::stdout().flush();
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let peer = stream.peer_addr().ok();
        let config = Arc::clone(&config);
        let handler = Arc::clone(&handler);
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let conn = match rustls::ServerConnection::new(config) {
                Ok(conn) => conn,
                Err(_) => return,
            };
            let mut tls = rustls::StreamOwned::new(conn, stream);
            let mut ws = match accept(&mut tls) {
                Ok(ws) => ws,
                Err(_) => return,
            };
            log_line(&root, &format!("remote client connected from {peer:?}"));
            loop {
                let message = match ws.read() {
                    Ok(message) => message,
                    Err(_) => break,
                };
                if message.is_close() || message.is_ping() {
                    if message.is_ping() {
                        let _ = ws.send(Message::Pong(message.into_data()));
                    }
                    continue;
                }
                let text = match message.to_text() {
                    Ok(text) => text.to_string(),
                    Err(_) => continue,
                };
                if text.len() > 4 * 1024 * 1024 {
                    let _ = ws.send(Message::Text(
                        error_text("remote", "message exceeds the 4 MiB cap").into(),
                    ));
                    continue;
                }
                let request: Value = match serde_json::from_str(&text) {
                    Ok(value) => value,
                    Err(_) => {
                        let _ = ws.send(Message::Text(error_text("remote", "invalid JSON").into()));
                        continue;
                    }
                };
                let envelope = handler(&request);
                let reply = envelope.to_json();
                if ws.send(Message::Text(reply.into())).is_err() {
                    break;
                }
            }
            log_line(&root, "remote client disconnected");
        });
    }
    let _ = std::fs::remove_file(active_path(root));
    Ok(())
}

/// One error envelope as text.
fn error_text(command: &str, message: &str) -> String {
    Envelope::err(command, &LunaError::invalid_args(message)).to_json()
}
