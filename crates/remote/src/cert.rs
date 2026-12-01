//! Self-signed host certificate: generated once with rcgen under
//! `<root>/remote/` (cert.pem + key.pem, 0600), reused afterwards.
//! The certificate is for `localhost` and `127.0.0.1`; the client
//! must be given this exact certificate to trust (`--trust-cert`),
//! so a remote host cannot be impersonated by a different cert.
//!
//! R5: a `--public` relay session also names the host's LAN IPv4
//! as an IP subject alt name (see `ensure_cert_with_sans`), so a
//! strict TLS client verifying the LAN IP succeeds. The SANs a
//! cert was generated with are recorded in
//! `<root>/remote/cert-sans.json`; when a session asks for a SAN
//! the current cert does not carry, the cert is regenerated —
//! loudly (stderr), because clients trusting the old cert must
//! re-trust the new one. A loopback-only session never triggers
//! a regeneration: a pre-R5 cert (no marker file) is reused as-is.

use std::path::{Path, PathBuf};

use luna_desktop_core::error::LunaError;

/// Paths of the host certificate and key.
pub fn cert_paths(root: &Path) -> (PathBuf, PathBuf) {
    let dir = crate::remote_dir(root);
    (dir.join("cert.pem"), dir.join("key.pem"))
}

/// Path of the marker recording which SANs the current cert was
/// generated with.
fn cert_sans_path(root: &Path) -> PathBuf {
    crate::remote_dir(root).join("cert-sans.json")
}

/// SANs the current certificate was generated with, from the
/// marker file. Empty when the cert predates R5 (no marker).
fn read_cert_sans(root: &Path) -> Vec<String> {
    let text = match std::fs::read_to_string(cert_sans_path(root)) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    serde_json::from_str::<Vec<String>>(&text).unwrap_or_default()
}

/// Load the existing cert/key, or generate and store a new pair.
/// Returns `(cert_pem, key_pem)` as strings.
pub fn ensure_cert(root: &Path) -> Result<(String, String), LunaError> {
    ensure_cert_with_sans(root, &[])
}

/// Load the existing cert/key, or generate and store a new pair
/// carrying `extra_sans` as additional subject alt names (on top
/// of `localhost` and `127.0.0.1`).
///
/// A string that parses as an IP address becomes an IP SAN (rcgen
/// does that mapping); anything else becomes a DNS SAN. A cert
/// that already covers every requested SAN is reused. A cert that
/// does not — including a pre-R5 cert with no marker — is
/// regenerated when (and only when) extra SANs are requested: the
/// old cert cannot serve the new name, and the host asked for the
/// session that needs it. Regeneration is announced on stderr
/// because it invalidates every client's trust in the old cert.
pub fn ensure_cert_with_sans(
    root: &Path,
    extra_sans: &[String],
) -> Result<(String, String), LunaError> {
    let mut sans = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    for san in extra_sans {
        if !sans.contains(san) {
            sans.push(san.clone());
        }
    }
    let (cert_path, key_path) = cert_paths(root);
    if cert_path.exists() && key_path.exists() {
        let cert = std::fs::read_to_string(&cert_path)
            .map_err(|e| LunaError::internal(format!("cannot read remote certificate: {e}")))?;
        let key = std::fs::read_to_string(&key_path)
            .map_err(|e| LunaError::internal(format!("cannot read remote key: {e}")))?;
        if !cert.contains("BEGIN CERTIFICATE") || !key.contains("PRIVATE KEY") {
            return Err(LunaError::internal(
                "remote certificate or key is corrupt; delete <state root>/remote/cert.pem and key.pem to regenerate",
            ));
        }
        let known = read_cert_sans(root);
        // A marker that covers every requested SAN means reuse.
        // A pre-R5 cert has no marker: reuse it for loopback, but
        // it cannot cover a newly requested SAN, so regenerate
        // below when extra SANs were asked for.
        if sans.iter().all(|san| known.contains(san)) {
            return Ok((cert, key));
        }
        if extra_sans.is_empty() {
            return Ok((cert, key));
        }
        eprintln!(
            "remote: regenerating the host certificate to add subject alt name(s) {} — clients trusting the old certificate must trust the new one",
            extra_sans.join(", ")
        );
    }
    let dir = crate::remote_dir(root);
    luna_desktop_core::state::create_dir_private(&dir)?;
    let key = rcgen::generate_simple_self_signed(sans.clone())
        .map_err(|e| LunaError::internal(format!("cannot generate remote certificate: {e}")))?;
    let cert_pem = key.cert.pem();
    let key_pem = key.signing_key.serialize_pem();
    luna_desktop_core::state::write_atomic(&cert_path, cert_pem.as_bytes())?;
    luna_desktop_core::state::write_atomic(&key_path, key_pem.as_bytes())?;
    let marker = serde_json::to_vec_pretty(&sans)
        .map_err(|e| LunaError::internal(format!("cannot serialise certificate SANs: {e}")))?;
    luna_desktop_core::state::write_atomic(&cert_sans_path(root), &marker)?;
    Ok((cert_pem, key_pem))
}

/// Parse PEM certs into rustls certificate DERs.
pub fn parse_certs(
    pem: &str,
) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, LunaError> {
    use std::io::BufReader;
    let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(pem.as_bytes()))
        .collect::<Result<_, _>>()
        .map_err(|e| LunaError::internal(format!("cannot parse remote certificate: {e}")))?;
    if certs.is_empty() {
        return Err(LunaError::internal(
            "remote certificate has no certificates",
        ));
    }
    Ok(certs)
}

/// Parse a PEM private key into a rustls private key.
pub fn parse_key(pem: &str) -> Result<rustls::pki_types::PrivateKeyDer<'static>, LunaError> {
    use std::io::BufReader;
    rustls_pemfile::private_key(&mut BufReader::new(pem.as_bytes()))
        .map_err(|e| LunaError::internal(format!("cannot parse remote key: {e}")))?
        .ok_or_else(|| LunaError::internal("remote key file has no private key"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("luna-cert-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    /// Drive one TLS handshake against `cert_pem`/`key_pem` as the
    /// server, with the client verifying `name`. The TCP connection
    /// is loopback — the name under test is carried only in the
    /// verification, which is exactly what a strict client checks.
    fn handshake_for_name(
        cert_pem: &str,
        key_pem: &str,
        name: rustls::pki_types::ServerName<'static>,
    ) -> Result<(), String> {
        crate::install_crypto_provider();
        let certs = parse_certs(cert_pem).map_err(|e| e.to_string())?;
        let key = parse_key(key_pem).map_err(|e| e.to_string())?;
        let server_config = std::sync::Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(certs.clone(), key)
                .map_err(|e| e.to_string())?,
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let server_thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut conn = match rustls::ServerConnection::new(server_config) {
                    Ok(conn) => conn,
                    Err(_) => return,
                };
                let _ = conn.complete_io(&mut stream);
            }
        });
        let mut roots = rustls::RootCertStore::empty();
        for cert in certs {
            roots.add(cert).map_err(|e| e.to_string())?;
        }
        let client_config = std::sync::Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        );
        let mut stream =
            std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        let mut conn =
            rustls::ClientConnection::new(client_config, name).map_err(|e| e.to_string())?;
        let result = conn
            .complete_io(&mut stream)
            .map(|_| ())
            .map_err(|e| e.to_string());
        let _ = server_thread.join();
        result
    }

    fn ip_name(ip: &str) -> rustls::pki_types::ServerName<'static> {
        let addr: std::net::IpAddr = ip.parse().expect("test IP parses");
        rustls::pki_types::ServerName::IpAddress(addr.into())
    }

    #[test]
    fn lan_san_verifies_for_that_ip_and_not_for_another() {
        let root = tmp_root("lan-san");
        let lan_ip = "198.19.0.2";
        let (cert_pem, key_pem) =
            ensure_cert_with_sans(&root, &[lan_ip.to_string()]).expect("generate cert");
        // The exact LAN IP verifies strictly, over a loopback
        // connection (the name, not the socket, is what is
        // checked — same as a real LAN watcher verifies).
        handshake_for_name(&cert_pem, &key_pem, ip_name(lan_ip))
            .expect("strict TLS must verify the LAN IP SAN");
        // A different IP must fail: the SAN is the LAN IP, not a
        // wildcard.
        assert!(
            handshake_for_name(&cert_pem, &key_pem, ip_name("198.19.0.3")).is_err(),
            "a different IP must not verify against this cert"
        );
        // And localhost still verifies: the LAN SAN is additive.
        let localhost =
            rustls::pki_types::ServerName::try_from("localhost").expect("localhost name");
        handshake_for_name(&cert_pem, &key_pem, localhost).expect("localhost must still verify");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cert_regenerates_when_lan_san_missing_and_reuses_when_covered() {
        let root = tmp_root("regen");
        // Plain loopback cert first.
        let (first_pem, _) = ensure_cert(&root).expect("first cert");
        // Asking for a LAN SAN regenerates (the old cert cannot
        // cover it) — and the marker records the new SANs.
        let (second_pem, _) =
            ensure_cert_with_sans(&root, &["198.19.0.2".to_string()]).expect("regen cert");
        assert_ne!(
            first_pem, second_pem,
            "the cert must change when a SAN is added"
        );
        let sans = read_cert_sans(&root);
        assert!(sans.contains(&"198.19.0.2".to_string()));
        assert!(sans.contains(&"localhost".to_string()));
        // Asking again for the same SANs reuses the cert.
        let (third_pem, _) =
            ensure_cert_with_sans(&root, &["198.19.0.2".to_string()]).expect("reuse cert");
        assert_eq!(
            second_pem, third_pem,
            "a cert covering the SANs must be reused"
        );
        // A loopback-only call also reuses it (no regeneration
        // for a session that needs nothing new).
        let (fourth_pem, _) = ensure_cert(&root).expect("loopback reuse");
        assert_eq!(second_pem, fourth_pem);
        let _ = std::fs::remove_dir_all(&root);
    }
}
