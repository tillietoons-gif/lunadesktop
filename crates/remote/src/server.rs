//! WSS host: binds loopback, serves one JSON request per WebSocket
//! message, dispatches each through the caller-supplied handler
//! (which must run the same policy choke point as the CLI), and
//! keeps a user-visible active indicator while it runs.
//!
//! The handler is `Fn(&Value) -> Envelope`: the CLI supplies a
//! closure that delegates to the local daemon when it is running,
//! else dispatches statelessly. The host never invents policy.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tungstenite::protocol::{Role, WebSocket};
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

// --- Luna Relay streaming (R1, watch-only) -------------------------
//
// `serve_with_relay` is the same encrypted WebSocket host as
// `serve`, plus two things: a `relay.watch` command that streams
// binary video frames (fragmented MP4 from the relay crate's
// capture) over the same WSS connection, and the viewer page served
// on the same port — over plain HTTP on loopback, or over HTTPS
// (same cert) when the client speaks TLS first. There is no control
// channel in R1: viewers send no binary, and no viewer message can
// click, type, or stop anything; only the host stops a relay.
//
// One capture runs per watching client in R1 (the factory is called
// once per `relay.watch`); fan-out to many viewers from one capture
// is later work, recorded in docs/RELAY_DECISIONS.md.

/// One event from a relay video source.
pub enum RelayEvent {
    /// One chunk of fragmented-MP4 bytes (an arbitrary split of the
    /// ffmpeg stdout stream; the init segment comes first).
    Video(Vec<u8>),
    /// Luna's cursor position on the captured desktop, in pixels.
    Cursor { x: i32, y: i32 },
    /// Frame-to-snapshot sync (R2): the `relay.sync` JSON value —
    /// snapshot id, highlighted element + bounds, staleness, and
    /// the vision box when vision was used. Sent as text.
    Sync(Value),
    /// Sharp still fallback (R2): one JPEG frame plus the snapshot
    /// id it was taken for. Sent as a `relay.still` text header
    /// followed by the raw JPEG bytes.
    Still {
        jpeg: Vec<u8>,
        snapshot_id: Option<String>,
    },
    /// The capture ended (ffmpeg exited or was stopped).
    End,
    /// Co-pilot point (R3): a viewer pointing at a spot, as a
    /// `relay.point` JSON value. Never an action — a marker only.
    Point(Value),
    /// Password-field masks (R3): `relay.mask` JSON value with the
    /// bounds of password fields from the latest snapshot, or
    /// `tree_available: false` when there is no tree to mask from.
    Mask(Value),
}

/// Host-side control for a relay session (R2): pairing, watch-token
/// validation, pause/resume, and stop. The relay crate implements
/// this (it owns the pairing/link/pause files and the audit log);
/// the remote crate only calls it, so remote never learns how a
/// token is stored. `None` means "no control configured" — the R1
/// behaviour of refusing relay control commands.
///
/// R3 adds pointing and viewer control. The new methods have
/// defaults that refuse, so the trait stays implementable without
/// them; `HostControl` implements all of them.
pub trait RelayControl: Send + Sync {
    /// Pair a device with the host's code; returns a fresh watch
    /// token on success, or a plain-language refusal.
    fn pair(&self, code: &str, device_id: &str) -> Result<String, String>;
    /// Validate a watch token; returns the device id on success.
    fn validate_watch(&self, token: Option<&str>) -> Result<String, String>;
    /// Pause Luna (freeze the task loop + refuse new actions).
    fn pause(&self, by: &str) -> Result<(), String>;
    /// Resume Luna.
    fn resume(&self, by: &str) -> Result<(), String>;
    /// Is Luna currently paused?
    fn is_paused(&self) -> bool;
    /// End the session at once (task + stream): audit, remove the
    /// active indicator, and stop the relay process.
    fn request_stop(&self, by: &str);
    /// Audit one relay event (join/leave/pause/resume/...) — the
    /// detail carries device ids, never tokens or codes.
    fn audit(&self, event: &str, detail: &str);
    /// Record a co-pilot point (R3): a marker, never an action.
    /// The device id comes from the validated watch token.
    fn point(&self, _device: &str, _x: i64, _y: i64, _label: &str) -> Result<(), String> {
        Err("pointing is not configured for this relay".to_string())
    }
    /// Take timed viewer control (R3): needs a live host grant
    /// for this device. Returns the control session as JSON.
    fn take_control(&self, _device: &str) -> Result<Value, String> {
        Err("viewer control is not configured for this relay".to_string())
    }
    /// Hand control back to Luna (R3): only the holder can do it.
    fn hand_back(&self, _device: &str) -> Result<Value, String> {
        Err("viewer control is not configured for this relay".to_string())
    }
    /// Run one viewer control action (R3) for the device that
    /// holds control. `dispatch` is Luna's normal dispatch (the
    /// same policy choke point as the CLI); the implementation
    /// sets the viewer agent id itself and falls back to XTest
    /// only when the adapter honestly cannot do the action.
    fn execute_control(
        &self,
        _device: &str,
        _request: &Value,
        _dispatch: &dyn Fn(&Value) -> Envelope,
    ) -> Envelope {
        Envelope::err(
            "relay",
            &LunaError::invalid_args("viewer control is not configured for this relay"),
        )
    }
}

/// A live video source. `next_event` waits up to `timeout` for the
/// next event and returns `None` when nothing arrived in time (the
/// caller keeps polling the socket in the meantime).
pub trait RelaySource: Send {
    fn next_event(&mut self, timeout: Duration) -> Option<RelayEvent>;
}

/// Factory for one video source per watching client.
pub type RelayFactory = dyn Fn() -> Box<dyn RelaySource> + Send + Sync;

/// The host's LAN IPv4, if it has one: the address another
/// machine on the same network reaches this host on. Found with
/// the UDP-connect trick (connecting a UDP socket sends no
/// packets; the kernel just picks the outbound interface), aimed
/// at TEST-NET-1 so the address is never a real destination.
/// Returns `None` on a loopback-only host. Used by the relay's
/// `--public` (LAN) mode so the viewer URL carries an address a
/// watcher can actually connect to.
pub fn lan_ipv4() -> Option<std::net::Ipv4Addr> {
    use std::net::{IpAddr, UdpSocket};
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // 192.0.2.1 is TEST-NET-1 (RFC 5737): unroutable by design.
    // UDP connect() sends nothing; it only asks the kernel which
    // interface would carry the packet.
    socket.connect("192.0.2.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Serve a relay session: the WSS host from `serve`, plus video
/// streaming and the viewer page, on one loopback port. `on_ready`
/// runs with the actual port once the listener is bound (the relay
/// crate writes its active indicator there). `control` is the
/// host-side relay control (pairing / tokens / pause / stop); when
/// it is `None`, `relay.watch` works unauthenticated as in R1 and
/// pause/stop commands are refused. `public` binds 0.0.0.0 instead
/// of loopback — only when the host explicitly asked for it for
/// this session; the default is loopback-only. R4: when public,
/// the envelope URLs carry the LAN IPv4 (a 127.0.0.1 URL would be
/// useless to a watcher on another machine), and the bind is
/// logged as LAN-only — there is still no public tunnel, and
/// watching still needs pairing + a live watch token. Returns
/// only on error; a killed host leaves a stale indicator, which
/// `relay status` reports as stale — the same pattern as `serve`.
#[allow(clippy::too_many_arguments)]
pub fn serve_with_relay(
    root: &std::path::Path,
    port: u16,
    handler: Arc<Handler>,
    relay_factory: Arc<RelayFactory>,
    viewer_html: &'static str,
    on_ready: Option<Box<dyn FnOnce(u16) + Send>>,
    control: Option<Arc<dyn RelayControl>>,
    public: bool,
) -> Result<(), LunaError> {
    crate::install_crypto_provider();
    // R5: a --public session's certificate must name the LAN IPv4
    // as an IP SAN, or a strict TLS client verifying that address
    // fails (the R4 limit). Loopback sessions keep the plain
    // localhost/127.0.0.1 cert; nothing is regenerated for them.
    let lan_san: Vec<String> = if public {
        lan_ipv4().map(|ip| ip.to_string()).into_iter().collect()
    } else {
        Vec::new()
    };
    let (cert_pem, key_pem) = crate::ensure_cert_with_sans(root, &lan_san)?;
    let certs = crate::cert::parse_certs(&cert_pem)?;
    let key = crate::cert::parse_key(&key_pem)?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| LunaError::internal(format!("cannot build relay TLS config: {e}")))?;
    let config = Arc::new(config);
    let bind_addr = if public { "0.0.0.0" } else { "127.0.0.1" };
    let listener = TcpListener::bind((bind_addr, port)).map_err(|e| {
        LunaError::internal(format!("cannot bind relay host on {bind_addr}:{port}: {e}"))
    })?;
    let actual_port = listener
        .local_addr()
        .map_err(|e| LunaError::internal(format!("cannot read relay bind address: {e}")))?
        .port();
    // R4: the URL host is the LAN IPv4 for a --public session,
    // loopback otherwise. The relay crate's active indicator uses
    // the same host (it calls lan_ipv4 itself); both must agree.
    let url_host = if public {
        lan_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_string())
    } else {
        "127.0.0.1".to_string()
    };
    if let Some(ready) = on_ready {
        ready(actual_port);
    }
    if public {
        log_line(
            root,
            &format!(
                "relay bound LAN-only on 0.0.0.0:{actual_port} (lan {url_host}) — host-approved for this session; watching still needs pairing + a live token; no public tunnel"
            ),
        );
    }
    println!(
        "{}",
        Envelope::ok(
            "relay",
            json!({
                "serving": true,
                "mode": "watch-only",
                "url": format!("wss://{url_host}:{actual_port}"),
                "viewer_url": format!("https://{url_host}:{actual_port}/"),
                "viewer_url_plain": format!("http://{url_host}:{actual_port}/"),
                "port": actual_port,
                "transport": "wss",
                "bind": bind_addr,
                "public": public,
                "lan_ip": if public { Value::String(url_host.clone()) } else { Value::Null },
            })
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
        let factory = Arc::clone(&relay_factory);
        let control = control.clone();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let mut stream = stream;
            let mut first = [0u8; 1];
            match stream.peek(&mut first) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if first[0] == 0x16 {
                // TLS first: HTTPS viewer page or WSS, same port.
                let conn = match rustls::ServerConnection::new(config) {
                    Ok(conn) => conn,
                    Err(_) => return,
                };
                let mut tls = rustls::StreamOwned::new(conn, stream);
                let (head, tail) = match read_http_head(&mut tls) {
                    Ok(pair) => pair,
                    Err(_) => return,
                };
                match parse_http_head(&head) {
                    Some((true, request)) => {
                        if let Ok(response) =
                            tungstenite::handshake::server::create_response(&request)
                        {
                            let mut out = Vec::new();
                            if tungstenite::handshake::server::write_response(&mut out, &response)
                                .is_err()
                            {
                                return;
                            }
                            if tls.write_all(&out).is_err() {
                                return;
                            }
                            let ws = WebSocket::from_partially_read(tls, tail, Role::Server, None);
                            log_line(&root, &format!("relay client connected from {peer:?}"));
                            relay_connection_loop(ws, &handler, &factory, &root, &control);
                            log_line(&root, "relay client disconnected");
                        }
                    }
                    Some((false, request)) => {
                        let path = request.uri().path().to_string();
                        serve_viewer_over(&mut tls, Some(&path), viewer_html);
                    }
                    None => {}
                }
            } else {
                // Plain HTTP on loopback: the viewer page, no video.
                if let Ok((head, _)) = read_http_head(&mut stream) {
                    let path =
                        parse_http_head(&head).map(|(_, request)| request.uri().path().to_string());
                    serve_viewer_over(&mut stream, path.as_deref(), viewer_html);
                }
            }
        });
    }
    Ok(())
}

/// Read one HTTP request head (`\r\n\r\n`-terminated) and return it
/// plus any bytes already read past it. Heads over 16 KiB are
/// rejected; the relay never parses a body.
fn read_http_head<R: Read>(reader: &mut R) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    loop {
        if buf.len() > 16 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP head exceeds 16 KiB",
            ));
        }
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before the HTTP head arrived",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = find_crlf_crlf(&buf) {
            let head = buf[..end + 4].to_vec();
            let tail = buf[end + 4..].to_vec();
            return Ok((head, tail));
        }
    }
}

/// Byte offset of the first `\r\n\r\n` in `buf`, if any.
fn find_crlf_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Parse an HTTP head: returns whether it asks for a WebSocket
/// upgrade, plus the request rebuilt as an `http::Request` (for the
/// tungstenite handshake). `None` means the head is not a request
/// this server understands.
fn parse_http_head(head: &[u8]) -> Option<(bool, http::Request<()>)> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    match request.parse(head) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return None,
    }
    let method = request.method?;
    let path = request.path?;
    let mut builder = http::Request::builder().method(method).uri(path);
    for header in request.headers.iter() {
        builder = builder.header(header.name, header.value);
    }
    let http_request = builder.body(()).ok()?;
    let is_ws = request.headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("upgrade")
            && String::from_utf8_lossy(h.value)
                .trim()
                .eq_ignore_ascii_case("websocket")
    });
    Some((is_ws, http_request))
}

/// Serve the viewer page (or a 404 for any other path) over an
/// already-established stream — plain TCP or TLS, the caller decides.
fn serve_viewer_over<W: Write>(writer: &mut W, path: Option<&str>, viewer_html: &str) {
    let (status, body) = match path {
        Some("/") | Some("/index.html") | None => ("200 OK", viewer_html),
        Some(_) => (
            "404 Not Found",
            "not found — the Luna Relay viewer lives at /",
        ),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(body.as_bytes());
    let _ = writer.flush();
}

/// Audit a watcher leaving, when this connection ever joined and
/// control is configured. One helper because the loop can exit in
/// three places (video send fails, capture ends, socket closes).
fn audit_watcher_leave(
    control: &Option<Arc<dyn RelayControl>>,
    joined: bool,
    watcher_device: &Option<String>,
) {
    if joined && let Some(control) = control {
        control.audit(
            "watcher-leave",
            &format!("device={}", watcher_device.clone().unwrap_or_default()),
        );
    }
}

/// One relay WebSocket connection: `relay.*` requests are
/// answered here; a `relay.watch` request starts one video source
/// whose events are interleaved with socket reads (50 ms read
/// timeout) and sent as binary (video) or text (cursor / sync /
/// still / point / mask / end) messages. R3 viewer commands are
/// `relay.point` (paired watcher, marker only), `relay.control-take`
/// (needs a live host grant), `relay.control` (only while this
/// device holds control, through the normal dispatch choke point
/// plus the XTest fallback), and `relay.control-handback`. R3
/// closes the R2 side door: a relay connection accepts no other
/// command — a raw `{"command": "click"}` over the relay socket
/// is refused, because viewer actions go through `relay.control`
/// only, with the holder check and the audit log. (`remote serve`
/// is a different server and is unaffected.)
fn relay_connection_loop(
    mut ws: WebSocket<rustls::StreamOwned<rustls::ServerConnection, std::net::TcpStream>>,
    handler: &Arc<Handler>,
    factory: &Arc<RelayFactory>,
    root: &std::path::Path,
    control: &Option<Arc<dyn RelayControl>>,
) {
    let _ = ws
        .get_mut()
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(50)));
    let mut streaming: Option<Box<dyn RelaySource>> = None;
    // Device id once this connection has paired + watched, for
    // audit lines and for attributing pause/resume/stop.
    let mut watcher_device: Option<String> = None;
    // Whether this connection ever started watching (for the
    // join/leave audit pair).
    let mut joined = false;
    loop {
        match ws.read() {
            Ok(message) => {
                if message.is_close() {
                    break;
                }
                if message.is_ping() {
                    let _ = ws.send(Message::Pong(message.into_data()));
                    continue;
                }
                if message.is_binary() {
                    // R2 is watch-only: binary from a viewer is ignored.
                    continue;
                }
                let text = match message.to_text() {
                    Ok(text) => text.to_string(),
                    Err(_) => continue,
                };
                if text.len() > 4 * 1024 * 1024 {
                    let _ = ws.send(Message::Text(
                        error_text("relay", "message exceeds the 4 MiB cap").into(),
                    ));
                    continue;
                }
                let request: Value = match serde_json::from_str(&text) {
                    Ok(value) => value,
                    Err(_) => {
                        let _ = ws.send(Message::Text(error_text("relay", "invalid JSON").into()));
                        continue;
                    }
                };
                let command = request
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if command == "relay.pair" {
                    match control {
                        Some(control) => {
                            let code = request.get("code").and_then(|v| v.as_str()).unwrap_or("");
                            let device = request
                                .get("device_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            match control.pair(code, device) {
                                Ok(token) => {
                                    watcher_device = Some(device.to_string());
                                    control.audit("pair", &format!("device={device}"));
                                    let reply = Envelope::ok(
                                        "relay",
                                        json!({"paired": true, "device_id": device, "token": token}),
                                    )
                                    .to_json();
                                    if ws.send(Message::Text(reply.into())).is_err() {
                                        break;
                                    }
                                }
                                Err(reason) => {
                                    control.audit(
                                        "pair-refused",
                                        &format!("device={device} reason={reason}"),
                                    );
                                    let _ =
                                        ws.send(Message::Text(error_text("relay", &reason).into()));
                                }
                            }
                        }
                        None => {
                            let _ = ws.send(Message::Text(
                                error_text("relay", "pairing is not configured for this relay")
                                    .into(),
                            ));
                        }
                    }
                    continue;
                }
                if command == "relay.watch" {
                    if streaming.is_some() {
                        let _ = ws.send(Message::Text(
                            Envelope::ok("relay", json!({"watching": true, "mode": "watch-only"}))
                                .to_json()
                                .into(),
                        ));
                        continue;
                    }
                    // Token check when control is configured; R1
                    // servers without control still allow watch.
                    let token = request
                        .get("token")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    if let Some(control) = control {
                        match control.validate_watch(token.as_deref()) {
                            Ok(device) => {
                                watcher_device = Some(device.clone());
                                joined = true;
                                control.audit("watcher-join", &format!("device={device}"));
                            }
                            Err(reason) => {
                                control.audit("watcher-refused", &format!("reason={reason}"));
                                let _ = ws.send(Message::Text(error_text("relay", &reason).into()));
                                let _ = ws.close(None);
                                break;
                            }
                        }
                    }
                    streaming = Some(factory());
                    let reply = Envelope::ok(
                        "relay",
                        json!({"watching": true, "mode": "watch-only", "paused": control.as_ref().map(|c| c.is_paused()).unwrap_or(false)}),
                    )
                    .to_json();
                    if ws.send(Message::Text(reply.into())).is_err() {
                        break;
                    }
                    continue;
                }
                if command == "relay.pause" || command == "relay.resume" {
                    match control {
                        Some(control) => {
                            // The JSON "by" keeps the "viewer:<dev>"
                            // shape; the audit detail spells it out
                            // as separate words because the redactor
                            // would hide "viewer:e2e-manual" as
                            // password-like (the ':' counts as a
                            // strong symbol) and the audit would lose
                            // who paused.
                            let by = watcher_device
                                .clone()
                                .map(|d| format!("viewer:{d}"))
                                .unwrap_or_else(|| "viewer".to_string());
                            let who = watcher_device
                                .clone()
                                .map(|d| format!("viewer device={d}"))
                                .unwrap_or_else(|| "viewer".to_string());
                            let result = if command == "relay.pause" {
                                control.pause(&by)
                            } else {
                                control.resume(&by)
                            };
                            match result {
                                Ok(()) => {
                                    let paused = command == "relay.pause";
                                    control.audit(
                                        if paused { "pause" } else { "resume" },
                                        &format!("by={who}"),
                                    );
                                    let reply =
                                        Envelope::ok("relay", json!({"paused": paused})).to_json();
                                    let _ = ws.send(Message::Text(reply.into()));
                                    let note = json!({
                                        "type": if paused { "relay.paused" } else { "relay.resumed" },
                                        "by": by,
                                    })
                                    .to_string();
                                    if ws.send(Message::Text(note.into())).is_err() {
                                        break;
                                    }
                                }
                                Err(reason) => {
                                    let _ =
                                        ws.send(Message::Text(error_text("relay", &reason).into()));
                                }
                            }
                        }
                        None => {
                            let _ = ws.send(Message::Text(
                                error_text("relay", "pause is not configured for this relay")
                                    .into(),
                            ));
                        }
                    }
                    continue;
                }
                if command == "relay.stop" {
                    match control {
                        Some(control) => {
                            let by = watcher_device
                                .clone()
                                .map(|d| format!("viewer:{d}"))
                                .unwrap_or_else(|| "viewer".to_string());
                            let reply = Envelope::ok("relay", json!({"stopped": true})).to_json();
                            let _ = ws.send(Message::Text(reply.into()));
                            let _ = ws.send(Message::Text(
                                json!({"type": "relay.ended", "reason": "stopped by watcher"})
                                    .to_string()
                                    .into(),
                            ));
                            // Ends the task and the stream at once:
                            // the control audits, removes the
                            // indicator, and stops the relay process.
                            control.request_stop(&by);
                            return;
                        }
                        None => {
                            let _ = ws.send(Message::Text(
                                error_text("relay", "stop is not configured for this relay").into(),
                            ));
                        }
                    }
                    continue;
                }
                // --- R3 viewer control --------------------------------
                // Every control message carries the watch token: the
                // token is the credential, validated on every
                // message (never trusted from the connection alone).
                if command == "relay.point"
                    || command == "relay.control-take"
                    || command == "relay.control-handback"
                    || command == "relay.control"
                {
                    match control {
                        Some(control) => {
                            let token = request
                                .get("token")
                                .and_then(|v| v.as_str())
                                .map(str::to_string);
                            match control.validate_watch(token.as_deref()) {
                                Err(reason) => {
                                    let _ =
                                        ws.send(Message::Text(error_text("relay", &reason).into()));
                                }
                                Ok(device) => {
                                    watcher_device = Some(device.clone());
                                    if command == "relay.point" {
                                        // Co-pilot pointing: a marker,
                                        // never an action. Needs a
                                        // paired watcher, not a
                                        // control grant.
                                        let x =
                                            request.get("x").and_then(|v| v.as_i64()).unwrap_or(-1);
                                        let y =
                                            request.get("y").and_then(|v| v.as_i64()).unwrap_or(-1);
                                        let label = request
                                            .get("label")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("");
                                        match control.point(&device, x, y, label) {
                                            Ok(()) => {
                                                let reply = Envelope::ok(
                                                    "relay",
                                                    json!({"pointed": true, "x": x, "y": y}),
                                                )
                                                .to_json();
                                                let _ = ws.send(Message::Text(reply.into()));
                                            }
                                            Err(reason) => {
                                                let _ = ws.send(Message::Text(
                                                    error_text("relay", &reason).into(),
                                                ));
                                            }
                                        }
                                    } else if command == "relay.control-take" {
                                        match control.take_control(&device) {
                                            Ok(session) => {
                                                let reply = Envelope::ok(
                                                    "relay",
                                                    json!({"control": true, "session": session}),
                                                )
                                                .to_json();
                                                let _ = ws.send(Message::Text(reply.into()));
                                                let note = json!({
                                                    "type": "relay.control-taken",
                                                    "device": device,
                                                })
                                                .to_string();
                                                let _ = ws.send(Message::Text(note.into()));
                                            }
                                            Err(reason) => {
                                                let _ = ws.send(Message::Text(
                                                    error_text("relay", &reason).into(),
                                                ));
                                            }
                                        }
                                    } else if command == "relay.control-handback" {
                                        match control.hand_back(&device) {
                                            Ok(session) => {
                                                let reply = Envelope::ok(
                                                    "relay",
                                                    json!({"handed_back": true, "session": session}),
                                                )
                                                .to_json();
                                                let _ = ws.send(Message::Text(reply.into()));
                                                let note = json!({
                                                    "type": "relay.control-handed-back",
                                                    "device": device,
                                                })
                                                .to_string();
                                                let _ = ws.send(Message::Text(note.into()));
                                            }
                                            Err(reason) => {
                                                let _ = ws.send(Message::Text(
                                                    error_text("relay", &reason).into(),
                                                ));
                                            }
                                        }
                                    } else {
                                        // relay.control: the holder
                                        // check, policy, lease, and
                                        // audit live in the control
                                        // implementation; dispatch is
                                        // Luna's normal dispatch.
                                        let handler_ref = handler.as_ref();
                                        let envelope = control.execute_control(
                                            &device,
                                            &request,
                                            &|req: &Value| handler_ref(req),
                                        );
                                        let _ = ws.send(Message::Text(envelope.to_json().into()));
                                    }
                                }
                            }
                        }
                        None => {
                            let _ = ws.send(Message::Text(
                                error_text(
                                    "relay",
                                    "viewer control is not configured for this relay",
                                )
                                .into(),
                            ));
                        }
                    }
                    continue;
                }
                // R3: a relay connection accepts relay.* commands
                // only. A raw Luna command over this socket (e.g.
                // {"command": "click"}) is refused — viewer actions
                // go through relay.control, with the holder check.
                // This closes the side door R2 left open.
                let _ = ws.send(Message::Text(
                    error_text(
                        "relay",
                        "relay connections only accept relay.* commands — viewer actions go through relay.control after relay.control-take",
                    )
                    .into(),
                ));
            }
            Err(tungstenite::Error::Io(ref err))
                if err.kind() == std::io::ErrorKind::WouldBlock =>
            {
                // No message within the timeout: fall through and
                // drain any video events that arrived meanwhile.
            }
            Err(_) => break,
        }
        if let Some(source) = streaming.as_mut() {
            loop {
                match source.next_event(Duration::from_millis(0)) {
                    Some(RelayEvent::Video(bytes)) => {
                        if ws.send(Message::Binary(bytes.into())).is_err() {
                            audit_watcher_leave(control, joined, &watcher_device);
                            return;
                        }
                    }
                    Some(RelayEvent::Cursor { x, y }) => {
                        let text = json!({"type": "relay.cursor", "x": x, "y": y}).to_string();
                        if ws.send(Message::Text(text.into())).is_err() {
                            return;
                        }
                    }
                    Some(RelayEvent::Sync(value)) => {
                        if ws.send(Message::Text(value.to_string().into())).is_err() {
                            return;
                        }
                    }
                    Some(RelayEvent::Point(value)) => {
                        if ws.send(Message::Text(value.to_string().into())).is_err() {
                            return;
                        }
                    }
                    Some(RelayEvent::Mask(value)) => {
                        if ws.send(Message::Text(value.to_string().into())).is_err() {
                            return;
                        }
                    }
                    Some(RelayEvent::Still { jpeg, snapshot_id }) => {
                        let header = json!({
                            "type": "relay.still",
                            "bytes": jpeg.len(),
                            "snapshot_id": snapshot_id,
                        })
                        .to_string();
                        if ws.send(Message::Text(header.into())).is_err() {
                            return;
                        }
                        if ws.send(Message::Binary(jpeg.into())).is_err() {
                            return;
                        }
                    }
                    Some(RelayEvent::End) => {
                        let text =
                            json!({"type": "relay.ended", "reason": "capture ended"}).to_string();
                        let _ = ws.send(Message::Text(text.into()));
                        let _ = ws.close(None);
                        audit_watcher_leave(control, joined, &watcher_device);
                        return;
                    }
                    None => break,
                }
            }
        }
    }
    audit_watcher_leave(control, joined, &watcher_device);
    let _ = root;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_ipv4_is_a_real_non_loopback_address_when_present() {
        match lan_ipv4() {
            Some(ip) => {
                assert!(!ip.is_loopback(), "LAN IPv4 must not be loopback: {ip}");
                assert!(
                    !ip.is_unspecified(),
                    "LAN IPv4 must not be unspecified: {ip}"
                );
                eprintln!("lan_ipv4 on this host: {ip}");
            }
            None => {
                eprintln!("SKIP: no LAN IPv4 on this host (loopback-only)");
            }
        }
    }
}
