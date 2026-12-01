//! Daemon socket transport helpers: flag parsing for raw arg
//! lists, and serving one client connection (one JSON request
//! per line, one envelope line back).

use serde_json::Value;

use luna_desktop_core::PlatformAdapter;
use luna_desktop_core::error::{Envelope, LunaError};

use crate::server::DaemonServer;

/// Value of a `--name value` flag in a raw args list.
pub(crate) fn flag_value(args: &[String], name: &str) -> Option<String> {
    let want = format!("--{name}");
    let mut i = 0;
    while i < args.len() {
        if args[i] == want && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        if let Some(value) = args[i].strip_prefix(&format!("--{name}=")) {
            return Some(value.to_string());
        }
        i += 1;
    }
    None
}

/// Serve one client connection: one JSON request per line, one
/// envelope line back.
#[cfg(unix)]
pub(crate) fn serve_connection<A: PlatformAdapter + Send + Sync + 'static>(
    server: DaemonServer<A>,
    stream: std::os::unix::net::UnixStream,
) {
    use std::io::{BufRead, BufReader, Write};
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let envelope = match serde_json::from_str::<Value>(trimmed) {
                    Ok(req) => server.handle_request(&req),
                    Err(_) => Envelope::err(
                        "daemon",
                        &LunaError::invalid_args("daemon request is not valid JSON"),
                    ),
                };
                if writeln!(writer, "{}", envelope.to_json()).is_err() {
                    break;
                }
                let _ = writer.flush();
            }
        }
    }
}
