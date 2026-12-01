//! Screen capture + H.264 encoding, via an ffmpeg subprocess.
//!
//! The codec decision (R0, docs/RELAY_DECISIONS.md) is H.264 through
//! libx264: 5 s of the 1280x720 test desktop encoded to 57,564
//! bytes, against ~3.1 MB for MJPEG. The transport framing decision
//! (R1) is fragmented MP4 (`-movflags
//! frag_keyframe+empty_moov+default_base_moof`): the init segment
//! (ftyp + moov) goes out first and every keyframe starts a new
//! fragment, which is exactly what a browser's Media Source
//! Extensions needs to play a live H.264 stream with no install.
//! Annex B was the alternative; it was not chosen because fMP4 is
//! what MSE accepts directly, and MSE is how a plain browser plays
//! H.264 live. ffmpeg is the encoder — no codec code is vendored.
//!
//! One capture runs per watching client in R1. The child is killed
//! on drop, so a dead server cannot leave ffmpeg capturing.

use std::io::Read;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use luna_desktop_core::error::LunaError;

/// What to capture, and how.
#[derive(Clone, Debug)]
pub struct CaptureConfig {
    /// X display, e.g. `:0`.
    pub display: String,
    /// Capture size in pixels (root size, or the window's size).
    pub width: u32,
    /// Capture size in pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Single-window capture: the X window id to grab instead of
    /// the whole screen. Honest R1 limit: x11grab's `-window_id`
    /// is attempted and, if ffmpeg refuses it, the capture fails
    /// loudly rather than silently falling back to the full screen.
    pub window_id: Option<u64>,
    /// x264 constant-rate-factor (quality): 23 is full quality,
    /// higher is cheaper. R2 adaptive quality steps this up as the
    /// link slows (30 reduced, 33 low).
    pub crf: u8,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
            window_id: None,
            crf: 23,
        }
    }
}

/// ffmpeg + libx264 available? Returns the ffmpeg path, or an
/// error naming what is missing (ffmpeg itself, or libx264).
pub fn encoder_available() -> Result<String, LunaError> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|e| {
            LunaError::internal(format!(
                "ffmpeg is not installed, so no relay encoder is available: {e}"
            ))
        })?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.contains("libx264") {
        Ok("ffmpeg".to_string())
    } else {
        Err(LunaError::internal(
            "ffmpeg is installed but its libx264 encoder was not listed; the relay needs H.264 (see docs/RELAY_DECISIONS.md)",
        ))
    }
}

/// Is an X display reachable? The X socket for display `:N` must
/// exist under /tmp/.X11-unix.
pub fn display_reachable(display: &str) -> bool {
    let num = display
        .trim_start_matches(':')
        .split('.')
        .next()
        .unwrap_or("0");
    std::path::Path::new("/tmp/.X11-unix")
        .join(format!("X{num}"))
        .exists()
}

/// Root-window size from `xwininfo -root`, if that tool is present
/// and the display answers; `None` otherwise (the caller falls back
/// to the configured size).
pub fn root_size(display: &str) -> Option<(u32, u32)> {
    let out = Command::new("xwininfo")
        .args(["-root", "-display", display])
        .output()
        .ok()?;
    parse_xwininfo_size(&out.stdout)
}

/// One window's size from `xwininfo -id <id>`, if that tool is
/// present and the window exists; `None` otherwise. Rounds down to
/// even dimensions: libx264 with yuv420p refuses odd widths or
/// heights ("width not divisible by 2"), and a window is very
/// often odd-sized (the R1 demo terminal was 817x485).
pub fn window_size(display: &str, window_id: u64) -> Option<(u32, u32)> {
    let out = Command::new("xwininfo")
        .args(["-id", &format!("{window_id:#x}"), "-display", display])
        .output()
        .ok()?;
    let (w, h) = parse_xwininfo_size(&out.stdout)?;
    Some((w - w % 2, h - h % 2))
}

/// Parse `Width: N` / `Height: N` lines out of xwininfo output.
fn parse_xwininfo_size(stdout: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8_lossy(stdout).to_string();
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Width:") {
            width = rest.trim().parse().ok();
        }
        if let Some(rest) = line.strip_prefix("Height:") {
            height = rest.trim().parse().ok();
        }
    }
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
        _ => None,
    }
}

/// Does this byte slice contain a fragmented-MP4 init segment — an
/// `ftyp` box at offset 4 and a `moov` box somewhere after it?
/// Used by tests and by the stream to confirm the first chunk is a
/// playable init segment before it is sent to a viewer.
pub fn contains_init_segment(bytes: &[u8]) -> bool {
    if bytes.len() < 8 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    bytes.windows(4).any(|w| w == b"moov")
}

/// One running ffmpeg capture: H.264 fragmented MP4 on stdout.
pub struct FfmpegCapture {
    child: Child,
    stdout: Option<ChildStdout>,
    /// Last lines of ffmpeg stderr, for diagnostics when the child
    /// dies early. Kept small; never a full log.
    stderr_tail: Arc<Mutex<String>>,
    config: CaptureConfig,
}

impl FfmpegCapture {
    /// Start ffmpeg x11grab on the configured display. Fails
    /// loudly (no silent fallback) when ffmpeg cannot start, when
    /// the display is unreachable, or when a requested window id
    /// is refused.
    pub fn start(config: CaptureConfig) -> Result<Self, LunaError> {
        if !display_reachable(&config.display) {
            return Err(LunaError::internal(format!(
                "display {} is not reachable (no X socket under /tmp/.X11-unix)",
                config.display
            )));
        }
        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-f")
            .arg("x11grab");
        if config.window_id.is_none() {
            cmd.arg("-video_size")
                .arg(format!("{}x{}", config.width, config.height));
        }
        cmd.arg("-framerate").arg(config.fps.to_string());
        if let Some(id) = config.window_id {
            cmd.arg("-window_id").arg(id.to_string());
        }
        cmd.arg("-i")
            .arg(config.display.as_str())
            .arg("-vf")
            .arg("scale=trunc(iw/2)*2:trunc(ih/2)*2")
            .arg("-c:v")
            .arg("libx264")
            .arg("-preset")
            .arg("veryfast")
            .arg("-tune")
            .arg("zerolatency")
            .arg("-pix_fmt")
            .arg("yuv420p")
            .arg("-crf")
            .arg(config.crf.to_string())
            .arg("-g")
            .arg(config.fps.to_string())
            .arg("-sc_threshold")
            .arg("0")
            .arg("-f")
            .arg("mp4")
            .arg("-movflags")
            .arg("frag_keyframe+empty_moov+default_base_moof")
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| LunaError::internal(format!("cannot start ffmpeg capture: {e}")))?;
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                return Err(LunaError::internal(
                    "ffmpeg capture started without a stdout pipe",
                ));
            }
        };
        let stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail = Arc::clone(&stderr_tail);
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                loop {
                    match stderr.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]).to_string();
                            if let Ok(mut guard) = tail.lock() {
                                guard.push_str(&text);
                                if guard.len() > 4096 {
                                    let skip = guard.len() - 4096;
                                    guard.drain(..skip);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }
        // Fail fast if ffmpeg exits immediately (bad display, bad
        // window id): give it 300 ms, then check.
        std::thread::sleep(std::time::Duration::from_millis(300));
        match child.try_wait() {
            Ok(Some(status)) => {
                let tail = stderr_tail.lock().map(|g| g.clone()).unwrap_or_default();
                return Err(LunaError::internal(format!(
                    "ffmpeg capture exited at once (status {status}); {}",
                    tail.trim()
                )));
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                return Err(LunaError::internal(format!(
                    "cannot check the ffmpeg capture process: {e}"
                )));
            }
        }
        Ok(Self {
            child,
            stdout: Some(stdout),
            stderr_tail,
            config,
        })
    }

    /// Move the stdout pipe out (for the reader thread in
    /// `stream.rs`). The child handle stays here, so `kill()` still
    /// works; `read_chunk` then returns EOF.
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.stdout.take()
    }

    /// Read the next chunk of fragmented-MP4 bytes. Returns `Ok(0)`
    /// at end of stream (ffmpeg exited, or the stdout pipe was
    /// taken by the stream reader thread).
    pub fn read_chunk(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.stdout.as_mut() {
            Some(stdout) => stdout.read(buf),
            None => Ok(0),
        }
    }

    /// `true` while ffmpeg is still running.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Process id of the ffmpeg child (recorded in the active
    /// indicator so `relay stop` can kill it explicitly).
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Last ffmpeg stderr lines (diagnostics only).
    pub fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// The capture configuration this child was started with.
    pub fn config(&self) -> &CaptureConfig {
        &self.config
    }

    /// Stop ffmpeg now (SIGKILL) and wait for it.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for FfmpegCapture {
    fn drop(&mut self) {
        self.kill();
    }
}

// --- Platform capture (R4) ---------------------------------------
//
// One video capture producing fragmented-MP4 bytes on stdout:
// the platform-neutral shape both the Linux (x11grab) and
// Windows (GraphicsCapture / DXGI / GDI) captures implement, so
// the stream code treats them identically and the viewer,
// pairing, links, policy choke point and audit log never know
// which platform captured the frames.

/// One running video capture: H.264 fragmented MP4 on stdout.
pub trait VideoCapture: Send {
    /// Move the stdout pipe out (for the stream reader thread).
    fn take_stdout(&mut self) -> Option<ChildStdout>;
    /// Read the next chunk of fragmented-MP4 bytes.
    fn read_chunk(&mut self, buf: &mut [u8]) -> std::io::Result<usize>;
    /// Stop the capture now.
    fn kill(&mut self);
    /// Process id of the ffmpeg child behind this capture.
    fn pid(&self) -> u32;
    /// `true` while the capture is still running.
    fn running(&mut self) -> bool;
}

impl VideoCapture for FfmpegCapture {
    fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.take_stdout()
    }

    fn read_chunk(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.read_chunk(buf)
    }

    fn kill(&mut self) {
        self.kill()
    }

    fn pid(&self) -> u32 {
        self.pid()
    }

    fn running(&mut self) -> bool {
        self.running()
    }
}

/// Start the capture for this host's platform: Linux x11grab,
/// Windows GraphicsCapture (primary) / DXGI / GDI, and a clear
/// NOT_SUPPORTED failure anywhere else (macOS: not done in R4).
/// The relay server calls this per watching client, through the
/// stream — never directly from the CLI.
pub fn start_platform_capture(config: &CaptureConfig) -> Result<Box<dyn VideoCapture>, LunaError> {
    #[cfg(target_os = "windows")]
    {
        let win_config = luna_desktop_windows::capture::WindowsCaptureConfig {
            width: config.width,
            height: config.height,
            fps: config.fps,
            crf: config.crf,
            // On Windows the window id is a Win32 HWND.
            window_hwnd: config.window_id,
            backend: luna_desktop_windows::capture::preferred_backend(),
        };
        let capture = luna_desktop_windows::capture::WindowsCapture::start(win_config)?;
        return Ok(Box::new(WindowsVideoCapture(capture)));
    }
    #[cfg(target_os = "linux")]
    {
        let capture = FfmpegCapture::start(config.clone())?;
        Ok(Box::new(capture))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = config;
        return Err(LunaError::platform_not_supported(
            "relay capture is not implemented on this platform (macOS: not done; Linux: X11 x11grab; Windows: GraphicsCapture — see docs/PARITY.md)",
        ));
    }
}

/// Adapter: the Windows capture type lives in the windows crate
/// (the relay cannot own it without a dependency cycle), so the
/// relay implements its own `VideoCapture` trait for it here —
/// allowed, because the trait is local to this crate.
#[cfg(target_os = "windows")]
struct WindowsVideoCapture(luna_desktop_windows::capture::WindowsCapture);

#[cfg(target_os = "windows")]
impl VideoCapture for WindowsVideoCapture {
    fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.0.take_stdout()
    }

    fn read_chunk(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read_chunk(buf)
    }

    fn kill(&mut self) {
        self.0.kill()
    }

    fn pid(&self) -> u32 {
        self.0.pid()
    }

    fn running(&mut self) -> bool {
        self.0.running()
    }
}

/// Is this host ready to capture at all? Fails fast, before the
/// server binds, with a plain reason: no encoder, no display
/// (Linux), or no capture route on this platform (macOS). On
/// Windows there is no X display to check — the GraphicsCapture
/// session is created at stream start and fails loudly there if
/// WinRT refuses it.
pub fn capture_ready(config: &CaptureConfig) -> Result<(), LunaError> {
    encoder_available()?;
    #[cfg(target_os = "linux")]
    {
        if !display_reachable(&config.display) {
            return Err(LunaError::internal(format!(
                "display {} is not reachable (no X socket under /tmp/.X11-unix); start the test desktop with scripts/test-desktop.sh start",
                config.display
            )));
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = config;
        return Err(LunaError::platform_not_supported(
            "relay capture is not implemented on this platform (macOS: not done; Linux: X11 x11grab; Windows: GraphicsCapture — see docs/PARITY.md)",
        ));
    }
    Ok(())
}

/// Capture one sharp still JPEG of the desktop (R2 fallback for a
/// very slow link: one high-quality frame, refreshed on every Luna
/// action, instead of a lagging video). Returns the JPEG bytes.
/// Platform-dispatched: Linux x11grab, Windows DXGI/GDI ffmpeg
/// route, and a clear NOT_SUPPORTED failure anywhere else.
pub fn capture_still(config: &CaptureConfig) -> Result<Vec<u8>, LunaError> {
    #[cfg(target_os = "windows")]
    {
        let win_config = luna_desktop_windows::capture::WindowsCaptureConfig {
            width: config.width,
            height: config.height,
            fps: 1,
            crf: config.crf,
            window_hwnd: config.window_id,
            // Stills use the ffmpeg DXGI route, not a WinRT
            // session for a single frame (see capture.rs in the
            // windows crate).
            backend: luna_desktop_windows::capture::WindowsCaptureBackend::DxgiDuplication,
        };
        return luna_desktop_windows::capture::capture_still_windows(&win_config);
    }
    #[cfg(target_os = "linux")]
    {
        capture_still_linux(config)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = config;
        Err(LunaError::platform_not_supported(
            "relay still capture is not implemented on this platform (macOS: not done)",
        ))
    }
}

/// The Linux still capture (x11grab, one MJPEG frame).
#[cfg(target_os = "linux")]
fn capture_still_linux(config: &CaptureConfig) -> Result<Vec<u8>, LunaError> {
    if !display_reachable(&config.display) {
        return Err(LunaError::internal(format!(
            "display {} is not reachable (no X socket under /tmp/.X11-unix)",
            config.display
        )));
    }
    let out = Command::new("ffmpeg")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-f")
        .arg("x11grab")
        .arg("-video_size")
        .arg(format!("{}x{}", config.width, config.height))
        .arg("-framerate")
        .arg("1")
        .arg("-i")
        .arg(config.display.as_str())
        .arg("-vf")
        .arg("scale=trunc(iw/2)*2:trunc(ih/2)*2")
        .arg("-frames:v")
        .arg("1")
        .arg("-c:v")
        .arg("mjpeg")
        .arg("-q:v")
        .arg("3")
        .arg("-f")
        .arg("image2pipe")
        .arg("-")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| LunaError::internal(format!("cannot capture a still frame: {e}")))?;
    if out.stdout.is_empty() || out.stdout.len() < 100 {
        return Err(LunaError::internal(
            "still capture produced no JPEG (ffmpeg wrote nothing to stdout)",
        ));
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_segment_detection() {
        // A minimal ftyp box followed by a moov box.
        let mut bytes = vec![0, 0, 0, 24];
        bytes.extend_from_slice(b"ftypisom");
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(b"moov");
        assert!(contains_init_segment(&bytes));
        assert!(!contains_init_segment(b"not a box at all"));
        assert!(!contains_init_segment(&bytes[..8]));
    }

    #[test]
    fn display_reachable_reports_missing_socket() {
        // Display :99 has no X socket on any sane machine.
        assert!(!display_reachable(":99"));
    }

    #[test]
    fn xwininfo_size_parsing() {
        assert_eq!(
            parse_xwininfo_size(b"  Width: 817\n  Height: 485\n"),
            Some((817, 485))
        );
        assert_eq!(parse_xwininfo_size(b"nothing here"), None);
        assert_eq!(parse_xwininfo_size(b"  Width: 0\n  Height: 720\n"), None);
    }

    #[test]
    fn window_size_reports_missing_window() {
        // Window id 1 does not exist on any X server.
        assert_eq!(window_size(":0", 1), None);
    }

    #[test]
    fn capture_ready_fails_on_unreachable_display() {
        let config = CaptureConfig {
            display: ":99".to_string(),
            ..CaptureConfig::default()
        };
        let err = capture_ready(&config).unwrap_err();
        assert!(
            err.to_string().contains(":99"),
            "the failure must name the unreachable display: {err}"
        );
    }

    #[test]
    fn start_platform_capture_fails_on_unreachable_display() {
        let config = CaptureConfig {
            display: ":99".to_string(),
            ..CaptureConfig::default()
        };
        assert!(start_platform_capture(&config).is_err());
    }

    #[test]
    fn still_capture_fails_on_unreachable_display() {
        let config = CaptureConfig {
            display: ":99".to_string(),
            ..CaptureConfig::default()
        };
        assert!(capture_still(&config).is_err());
    }
}
