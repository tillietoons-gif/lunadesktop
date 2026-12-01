//! Self-signed host certificate: generated once with rcgen under
//! `<root>/remote/` (cert.pem + key.pem, 0600), reused afterwards.
//! The certificate is for `localhost` and `127.0.0.1`; the client
//! must be given this exact certificate to trust (`--trust-cert`),
//! so a remote host cannot be impersonated by a different cert.

use std::path::{Path, PathBuf};

use luna_desktop_core::error::LunaError;

/// Paths of the host certificate and key.
pub fn cert_paths(root: &Path) -> (PathBuf, PathBuf) {
    let dir = crate::remote_dir(root);
    (dir.join("cert.pem"), dir.join("key.pem"))
}

/// Load the existing cert/key, or generate and store a new pair.
/// Returns `(cert_pem, key_pem)` as strings.
pub fn ensure_cert(root: &Path) -> Result<(String, String), LunaError> {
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
        return Ok((cert, key));
    }
    let dir = crate::remote_dir(root);
    luna_desktop_core::state::create_dir_private(&dir)?;
    let key =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .map_err(|e| LunaError::internal(format!("cannot generate remote certificate: {e}")))?;
    let cert_pem = key.cert.pem();
    let key_pem = key.signing_key.serialize_pem();
    luna_desktop_core::state::write_atomic(&cert_path, cert_pem.as_bytes())?;
    luna_desktop_core::state::write_atomic(&key_path, key_pem.as_bytes())?;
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
