//! Daemon socket client, used by the CLI to delegate to a running
//! daemon. Unix socket on Linux/macOS; a named pipe on Windows
//! (stub in this build — `daemon_running` is false there).

use std::path::{Path, PathBuf};

use serde_json::Value;

use luna_desktop_core::error::{Envelope, LunaError};

/// Path of the daemon socket under the state root.
pub fn socket_path(root: &Path) -> PathBuf {
    root.join("daemon.sock")
}

/// Whether a daemon is reachable on the socket right now.
#[cfg(unix)]
pub fn daemon_running(root: &Path) -> bool {
    use std::os::unix::net::UnixStream;
    UnixStream::connect(socket_path(root)).is_ok()
}

/// Non-Unix stub: no daemon is reachable here.
#[cfg(not(unix))]
pub fn daemon_running(_root: &Path) -> bool {
    false
}

/// Send one request object to the daemon and read one envelope back.
#[cfg(unix)]
pub fn send_request(root: &Path, req: &Value) -> Result<Envelope, LunaError> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let path = socket_path(root);
    let mut stream = UnixStream::connect(&path).map_err(|_| {
        LunaError::action_not_supported("the daemon is not running (no socket to connect to)")
            .with_suggestion("Start it with `luna-desktop daemon start`.")
    })?;
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| LunaError::internal(format!("cannot set daemon read timeout: {e}")))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| LunaError::internal(format!("cannot set daemon write timeout: {e}")))?;
    let line = serde_json::to_string(req)
        .map_err(|e| LunaError::internal(format!("cannot serialise daemon request: {e}")))?;
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|e| LunaError::internal(format!("cannot write to daemon socket: {e}")))?;
    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|e| LunaError::internal(format!("cannot read from daemon socket: {e}")))?;
    serde_json::from_str::<Envelope>(response.trim())
        .map_err(|e| LunaError::internal(format!("daemon returned invalid JSON: {e}")))
}

/// Non-Unix stub: sending is not possible here.
#[cfg(not(unix))]
pub fn send_request(_root: &Path, _req: &Value) -> Result<Envelope, LunaError> {
    Err(LunaError::platform_not_supported(
        "the daemon socket transport is a stub on this host",
    ))
}
