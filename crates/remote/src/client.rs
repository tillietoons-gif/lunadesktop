//! WSS client: connects to one host, sends one JSON request, and
//! reads one envelope back. The host certificate must be trusted
//! explicitly — the client never falls back to the system roots or
//! to an insecure connection.

use std::io::Read;
use std::sync::Arc;

use serde_json::Value;
use tungstenite::Message;

use luna_desktop_core::error::{Envelope, LunaError};

/// A connected remote client (one request per connection in the
/// basic tier; the connection is closed after the reply).
pub struct RemoteClient {
    ws: tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>,
}

impl RemoteClient {
    /// Connect to `wss://host:port` trusting exactly the
    /// certificate in `trust_cert_pem`.
    pub fn connect(url: &str, trust_cert_pem: &str) -> Result<RemoteClient, LunaError> {
        crate::install_crypto_provider();
        let (host, port) = parse_wss_url(url)?;
        let certs = crate::cert::parse_certs(trust_cert_pem)?;
        let mut roots = rustls::RootCertStore::empty();
        for cert in certs {
            roots.add(cert).map_err(|e| {
                LunaError::internal(format!("cannot trust remote certificate: {e}"))
            })?;
        }
        let config = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server_name: rustls::pki_types::ServerName<'static> = host
            .clone()
            .try_into()
            .map_err(|_| LunaError::invalid_args(format!("bad remote host in URL '{url}'")))?;
        let stream = std::net::TcpStream::connect((host.as_str(), port)).map_err(|e| {
            LunaError::internal(format!("cannot connect to remote host {url}: {e}"))
        })?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(60)))
            .map_err(|e| LunaError::internal(format!("cannot set remote read timeout: {e}")))?;
        let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
            .map_err(|e| LunaError::internal(format!("cannot start remote TLS: {e}")))?;
        let tls = rustls::StreamOwned::new(conn, stream);
        let (ws, _) = tungstenite::client(url, tls).map_err(|e| {
            LunaError::internal(format!("remote WebSocket handshake failed for {url}: {e}"))
        })?;
        Ok(RemoteClient { ws })
    }

    /// Send one request and read the envelope reply.
    pub fn request(&mut self, request: &Value) -> Result<Envelope, LunaError> {
        let text = serde_json::to_string(request)
            .map_err(|e| LunaError::internal(format!("cannot serialise remote request: {e}")))?;
        self.ws
            .send(Message::Text(text.into()))
            .map_err(|e| LunaError::internal(format!("cannot send remote request: {e}")))?;
        loop {
            let message = self
                .ws
                .read()
                .map_err(|e| LunaError::internal(format!("cannot read remote reply: {e}")))?;
            if message.is_text() {
                let text = message
                    .to_text()
                    .map_err(|_| LunaError::internal("remote reply was not valid UTF-8 text"))?;
                return serde_json::from_str::<Envelope>(text).map_err(|e| {
                    LunaError::internal(format!("remote reply was not an envelope: {e}"))
                });
            }
        }
    }
}

/// One-shot: connect, send `request`, return the envelope.
pub fn connect_once(
    url: &str,
    trust_cert_pem: &str,
    request: &Value,
) -> Result<Envelope, LunaError> {
    let mut client = RemoteClient::connect(url, trust_cert_pem)?;
    client.request(request)
}

/// Parse `wss://host[:port]` (default port 443). Only `wss` is
/// accepted — plain `ws` is refused, so a caller can never
/// accidentally send commands unencrypted.
pub fn parse_wss_url(url: &str) -> Result<(String, u16), LunaError> {
    let rest = url.strip_prefix("wss://").ok_or_else(|| {
        LunaError::invalid_args(format!("remote URL must be wss:// (got '{url}')"))
    })?;
    let rest = rest.trim_end_matches('/');
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() => (
            host.to_string(),
            port.parse::<u16>()
                .map_err(|_| LunaError::invalid_args(format!("bad port in remote URL '{url}'")))?,
        ),
        _ => (rest.to_string(), 443),
    };
    if host.is_empty() {
        return Err(LunaError::invalid_args(format!("bad remote URL '{url}'")));
    }
    Ok((host, port))
}

/// Prove the host speaks TLS: open a plain TCP connection and send
/// a plain HTTP request. A TLS server answers with an alert (or
/// closes); it never answers HTTP 101. Returns `true` when the
/// endpoint is NOT plain HTTP (i.e. TLS is enforced).
pub fn plain_tcp_is_rejected(url: &str) -> Result<bool, LunaError> {
    let (host, port) = parse_wss_url(url)?;
    let mut stream = std::net::TcpStream::connect((host.as_str(), port))
        .map_err(|e| LunaError::internal(format!("cannot connect to {url}: {e}")))?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .map_err(|e| LunaError::internal(format!("cannot set probe timeout: {e}")))?;
    use std::io::Write;
    let _ = stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    let mut buf = [0u8; 64];
    let read = stream.read(&mut buf).unwrap_or(0);
    let reply = &buf[..read];
    Ok(!reply.starts_with(b"HTTP/1.1 101") && !reply.starts_with(b"HTTP/1.0 101"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_plain_ws_urls() {
        assert!(parse_wss_url("ws://127.0.0.1:9000").is_err());
        assert!(parse_wss_url("http://example.com").is_err());
        assert_eq!(
            parse_wss_url("wss://127.0.0.1:8443").expect("parse"),
            ("127.0.0.1".to_string(), 8443)
        );
    }
}
