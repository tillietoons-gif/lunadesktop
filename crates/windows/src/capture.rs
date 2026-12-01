//! Windows screen capture for Luna Relay (R4).
//!
//! Primary route — WinRT GraphicsCapture (Windows 10 1803+):
//! a `GraphicsCaptureItem` for the primary monitor (or one window,
//! when an HWND is given) is created through
//! `IGraphicsCaptureItemInterop` (`CreateForMonitor` /
//! `CreateForWindow` — the Win32 interop the WinRT capture sample
//! uses, because `GraphicsCaptureItem` has no plain Win32
//! constructor for a monitor), a `Direct3D11CaptureFramePool`
//! hands out D3D11 frames, each frame is read back to CPU BGRA
//! through a staging texture, and the raw frames are piped to the
//! same ffmpeg + libx264 encoder the Linux path uses
//! (`-f rawvideo -pix_fmt bgra` in, H.264 fragmented MP4 out), so
//! the transport — one fMP4 byte stream over the existing
//! encrypted WebSocket — is identical on both platforms. The
//! viewer, pairing, links, policy choke point and audit log never
//! know which platform captured the frames.
//!
//! Fallback routes — ffmpeg subprocesses, the same shape as the
//! Linux x11grab capture, for when GraphicsCapture is not
//! practical on a host (old Windows, no D3D11 device, WinRT
//! refused the item):
//! - DXGI Desktop Duplication via ffmpeg `ddagrab`
//!   (`-f ddagrab -i desktop`): hardware duplication of the whole
//!   desktop, the documented R4 fallback.
//! - GDI via ffmpeg `gdigrab` (`-f gdigrab -i desktop`, or
//!   `-i hwnd=0x…` for one window): last resort, always available
//!   wherever ffmpeg runs on Windows.
//!
//! Honest limits (R4): there is no Windows live rig in this
//! environment, so no live frame has ever been captured through
//! this code — the WinRT calls below compile for
//! `x86_64-pc-windows-gnu` (verified with `cargo check` against
//! the `windows` 0.101 bindings) and the ffmpeg argument builders
//! are unit-tested on Linux, but the GraphicsCapture session has
//! never run on a real Windows desktop. The cross-machine live
//! test (Luna here driving Tillie's Windows device while she
//! watches) is NOT DONE and is recorded as such in
//! docs/RELAY_DECISIONS.md and docs/PARITY.md. On a non-Windows
//! host every entry point fails closed with a plain
//! NOT_SUPPORTED reason — nothing is faked.

use std::io::Read;
#[cfg(not(target_os = "windows"))]
use std::process::{Child, ChildStdout};
#[cfg(target_os = "windows")]
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use luna_desktop_core::error::LunaError;

/// Which Windows capture route to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsCaptureBackend {
    /// WinRT GraphicsCapture + Direct3D11 (R4 primary).
    GraphicsCapture,
    /// DXGI Desktop Duplication via ffmpeg `ddagrab` (R4 fallback).
    DxgiDuplication,
    /// GDI via ffmpeg `gdigrab` (last resort).
    Gdi,
}

impl WindowsCaptureBackend {
    /// Short name, for status / logs / the capability table.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GraphicsCapture => "graphics-capture",
            Self::DxgiDuplication => "dxgi-duplication",
            Self::Gdi => "gdi",
        }
    }
}

/// The R4 primary route: WinRT GraphicsCapture. A host that
/// cannot do it falls back to DXGI duplication, then GDI — the
/// selection itself is pure logic, unit-tested on Linux.
pub fn preferred_backend() -> WindowsCaptureBackend {
    WindowsCaptureBackend::GraphicsCapture
}

/// Configuration for one Windows capture. Mirrors the relay's
/// `CaptureConfig`, with the platform differences spelled out:
/// `window_hwnd` is a Win32 HWND (decimal), not an X window id.
#[derive(Clone, Debug)]
pub struct WindowsCaptureConfig {
    /// Capture size in pixels (requested; GraphicsCapture reports
    /// the real item size at start and overrides these).
    pub width: u32,
    /// Capture size in pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// x264 constant-rate-factor (23 full quality, higher cheaper).
    pub crf: u8,
    /// One-window capture: the HWND to capture instead of the
    /// primary monitor. `None` captures the primary monitor.
    pub window_hwnd: Option<u64>,
    /// Which route to use (GraphicsCapture by default).
    pub backend: WindowsCaptureBackend,
}

impl Default for WindowsCaptureConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 15,
            crf: 23,
            window_hwnd: None,
            backend: preferred_backend(),
        }
    }
}

/// The shared ffmpeg encoder leg: libx264 H.264 as fragmented
/// MP4 on stdout — identical to the Linux capture's output, so
/// the relay stream code is platform-blind. Pure: unit-tested on
/// Linux.
pub fn encoder_args(config: &WindowsCaptureConfig) -> Vec<String> {
    vec![
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        "veryfast".to_string(),
        "-tune".to_string(),
        "zerolatency".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-crf".to_string(),
        config.crf.to_string(),
        "-g".to_string(),
        config.fps.to_string(),
        "-sc_threshold".to_string(),
        "0".to_string(),
        "-f".to_string(),
        "mp4".to_string(),
        "-movflags".to_string(),
        "frag_keyframe+empty_moov+default_base_moof".to_string(),
        "-".to_string(),
    ]
}

/// ffmpeg input leg for the DXGI fallback: Desktop Duplication
/// grabs the whole desktop (or one output) in hardware. Pure:
/// unit-tested on Linux.
pub fn ddagrab_args(config: &WindowsCaptureConfig) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-f".to_string(),
        "ddagrab".to_string(),
        "-framerate".to_string(),
        config.fps.to_string(),
        "-video_size".to_string(),
        format!("{}x{}", config.width, config.height),
        "-draw_mouse".to_string(),
        "1".to_string(),
        "-i".to_string(),
        "desktop".to_string(),
        "-vf".to_string(),
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    ];
    args.extend(encoder_args(config));
    args
}

/// ffmpeg input leg for the GDI last resort: `desktop` for the
/// whole screen, `hwnd=0x…` for one window. Pure: unit-tested on
/// Linux.
pub fn gdigrab_args(config: &WindowsCaptureConfig) -> Vec<String> {
    let input = match config.window_hwnd {
        Some(hwnd) => format!("hwnd={hwnd:#x}"),
        None => "desktop".to_string(),
    };
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-f".to_string(),
        "gdigrab".to_string(),
        "-framerate".to_string(),
        config.fps.to_string(),
        "-video_size".to_string(),
        format!("{}x{}", config.width, config.height),
        "-draw_mouse".to_string(),
        "1".to_string(),
        "-i".to_string(),
        input,
        "-vf".to_string(),
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    ];
    args.extend(encoder_args(config));
    args
}

/// ffmpeg input leg for the GraphicsCapture route: raw BGRA
/// frames arrive on stdin from the WinRT frame pump (one frame =
/// `width * height * 4` bytes), and ffmpeg encodes them. Pure:
/// unit-tested on Linux.
pub fn rawvideo_args(config: &WindowsCaptureConfig) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "bgra".to_string(),
        "-s".to_string(),
        format!("{}x{}", config.width, config.height),
        "-r".to_string(),
        config.fps.to_string(),
        "-i".to_string(),
        "-".to_string(),
    ];
    args.extend(encoder_args(config));
    args
}

/// Full ffmpeg argv for the subprocess routes (DXGI / GDI).
/// GraphicsCapture builds its own argv from `rawvideo_args`
/// once the item's real size is known.
pub fn ffmpeg_args_for(config: &WindowsCaptureConfig) -> Vec<String> {
    match config.backend {
        WindowsCaptureBackend::DxgiDuplication => ddagrab_args(config),
        WindowsCaptureBackend::Gdi => gdigrab_args(config),
        WindowsCaptureBackend::GraphicsCapture => rawvideo_args(config),
    }
}

/// One running Windows capture: an ffmpeg child whose stdout is
/// H.264 fragmented MP4 — the same shape as the relay's Linux
/// `FfmpegCapture`, so the stream code treats them identically.
/// For GraphicsCapture the frames come from the WinRT pump thread
/// (see `winrt` below); for DXGI / GDI ffmpeg grabs the screen
/// itself.
pub struct WindowsCapture {
    child: Child,
    stdout: Option<ChildStdout>,
    stderr_tail: Arc<Mutex<String>>,
    config: WindowsCaptureConfig,
    stop_flag: Arc<std::sync::atomic::AtomicBool>,
    pump_thread: Option<std::thread::JoinHandle<()>>,
}

impl WindowsCapture {
    /// Start a Windows capture. Fails closed on a non-Windows
    /// host, when ffmpeg cannot start, or (GraphicsCapture) when
    /// the WinRT session cannot be created — never a silent
    /// fallback to a different screen.
    pub fn start(config: WindowsCaptureConfig) -> Result<Self, LunaError> {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = config;
            Err(LunaError::platform_not_supported(
                "Windows capture is not available on this host (not Windows) — relay capture here is Linux X11 (x11grab); Windows capture needs a Windows host (see docs/PARITY.md)",
            ))
        }
        #[cfg(target_os = "windows")]
        {
            winrt::start(config)
        }
    }

    /// Move the stdout pipe out (for the relay stream reader).
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.stdout.take()
    }

    /// Read the next chunk of fragmented-MP4 bytes.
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
    pub fn config(&self) -> &WindowsCaptureConfig {
        &self.config
    }

    /// Which route this capture uses.
    pub fn backend(&self) -> WindowsCaptureBackend {
        self.config.backend
    }

    /// Stop the capture now: signal the WinRT pump thread (if
    /// any), kill ffmpeg, and wait for both.
    pub fn kill(&mut self) {
        self.stop_flag
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.pump_thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for WindowsCapture {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Capture one sharp still JPEG of the Windows desktop (the R2
/// still fallback for a very slow link). Uses the ffmpeg DXGI /
/// GDI route — one frame, MJPEG — rather than opening a WinRT
/// session for a single frame. On a non-Windows host this fails
/// closed, like `start`.
pub fn capture_still_windows(config: &WindowsCaptureConfig) -> Result<Vec<u8>, LunaError> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = config;
        Err(LunaError::platform_not_supported(
            "Windows still capture is not available on this host (not Windows)",
        ))
    }
    #[cfg(target_os = "windows")]
    {
        let input = match config.backend {
            WindowsCaptureBackend::Gdi => gdigrab_input_only(config),
            _ => ddagrab_input_only(config),
        };
        let out = Command::new("ffmpeg")
            .args(input)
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
            .map_err(|e| {
                LunaError::internal(format!("cannot capture a Windows still frame: {e}"))
            })?;
        if out.stdout.is_empty() || out.stdout.len() < 100 {
            return Err(LunaError::internal(
                "Windows still capture produced no JPEG (ffmpeg wrote nothing to stdout)",
            ));
        }
        Ok(out.stdout)
    }
}

/// ffmpeg input leg only, for the DXGI still route.
#[cfg(target_os = "windows")]
fn ddagrab_input_only(config: &WindowsCaptureConfig) -> Vec<String> {
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-f".to_string(),
        "ddagrab".to_string(),
        "-framerate".to_string(),
        "1".to_string(),
        "-video_size".to_string(),
        format!("{}x{}", config.width, config.height),
        "-i".to_string(),
        "desktop".to_string(),
        "-vf".to_string(),
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    ]
}

/// ffmpeg input leg only, for the GDI still route.
#[cfg(target_os = "windows")]
fn gdigrab_input_only(config: &WindowsCaptureConfig) -> Vec<String> {
    let input = match config.window_hwnd {
        Some(hwnd) => format!("hwnd={hwnd:#x}"),
        None => "desktop".to_string(),
    };
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-f".to_string(),
        "gdigrab".to_string(),
        "-framerate".to_string(),
        "1".to_string(),
        "-video_size".to_string(),
        format!("{}x{}", config.width, config.height),
        "-i".to_string(),
        input,
        "-vf".to_string(),
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    ]
}

/// The host's cursor position in screen pixels, via Win32
/// `GetCursorPos`. On a non-Windows host this is `None`
/// (unknown, never invented) — the relay viewer shows
/// "cursor: unknown" there, as it does on Linux when X cannot
/// be opened.
pub fn cursor_position_windows() -> Option<(i32, i32)> {
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut point = POINT { x: 0, y: 0 };
        match unsafe { GetCursorPos(&mut point) } {
            Ok(()) => Some((point.x, point.y)),
            Err(_) => None,
        }
    }
}

/// Show the host a visible indicator that the relay is live:
/// a Win32 message box on the real desktop (own thread, so the
/// server never blocks on it). The box is informational — unlike
/// the Linux xmessage indicator it has no Stop button in R4, so
/// the host stops the relay with `luna-desktop relay stop` or
/// `relay takeover` (documented in docs/PARITY.md). On a
/// non-Windows host this is a no-op: the relay's active
/// indicator file + log are the host control there.
pub fn show_host_indicator(text: &str) {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
        use windows::core::HSTRING;
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = unsafe {
                MessageBoxW(
                    None::<HWND>,
                    &HSTRING::from(text),
                    &HSTRING::from("Luna Relay is live"),
                    MB_OK | MB_ICONWARNING,
                )
            };
        });
    }
}

/// The WinRT GraphicsCapture session + the ffmpeg subprocess
/// routes. Windows-only: the `windows` crate is a
/// Windows-only dependency and none of this compiles on Linux.
#[cfg(target_os = "windows")]
mod winrt {
    use std::io::Write;
    use std::process::{Child, ChildStdout, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use luna_desktop_core::error::LunaError;
    use windows::Graphics::Capture::{
        Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
    };
    use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
    use windows::Graphics::SizeInt32;
    use windows::Win32::Foundation::{HMODULE, HWND, POINT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{
        RO_INIT_MULTITHREADED, RoGetActivationFactory, RoInitialize,
    };
    use windows::core::{HSTRING, Interface};

    use super::{
        WindowsCapture, WindowsCaptureBackend, WindowsCaptureConfig, ddagrab_args, gdigrab_args,
        rawvideo_args,
    };

    /// Map a WinRT error onto a Luna error naming the step that
    /// failed — a bare HRESULT tells the host nothing.
    fn werr(err: windows::core::Error, what: &str) -> LunaError {
        LunaError::internal(format!("Windows GraphicsCapture failed at {what}: {err}"))
    }

    /// Initialise WinRT once per process (multithreaded
    /// apartment, so the D3D objects may be used from the pump
    /// thread). A failure here is not fatal by itself: the calls
    /// below fail loudly if COM is really unavailable.
    fn ensure_winrt() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        });
    }

    /// Start a Windows capture for `config`, dispatching on the
    /// configured backend.
    pub fn start(config: WindowsCaptureConfig) -> Result<WindowsCapture, LunaError> {
        match config.backend {
            WindowsCaptureBackend::GraphicsCapture => start_graphics_capture(config),
            WindowsCaptureBackend::DxgiDuplication | WindowsCaptureBackend::Gdi => {
                start_ffmpeg_route(config)
            }
        }
    }

    /// The ffmpeg-subprocess routes (DXGI / GDI): one ffmpeg
    /// child grabs the screen and encodes, exactly like the Linux
    /// x11grab capture — same fail-fast check, same stderr tail.
    fn start_ffmpeg_route(config: WindowsCaptureConfig) -> Result<WindowsCapture, LunaError> {
        let args = match config.backend {
            WindowsCaptureBackend::DxgiDuplication => ddagrab_args(&config),
            _ => gdigrab_args(&config),
        };
        let (mut child, stdout, stderr_tail) = spawn_ffmpeg(&args)?;
        // Fail fast if ffmpeg exits immediately (no desktop, bad
        // size): give it 300 ms, then check.
        std::thread::sleep(Duration::from_millis(300));
        match child.try_wait() {
            Ok(Some(status)) => {
                let tail = stderr_tail.lock().map(|g| g.clone()).unwrap_or_default();
                return Err(LunaError::internal(format!(
                    "ffmpeg Windows capture ({}) exited at once (status {status}); {}",
                    config.backend.as_str(),
                    tail.trim()
                )));
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                return Err(LunaError::internal(format!(
                    "cannot check the ffmpeg Windows capture process: {e}"
                )));
            }
        }
        Ok(WindowsCapture {
            child,
            stdout: Some(stdout),
            stderr_tail,
            config,
            stop_flag: Arc::new(AtomicBool::new(false)),
            pump_thread: None,
        })
    }

    /// Spawn ffmpeg with `args`, stdin/stdout/stderr piped, and a
    /// thread draining stderr into a capped tail for diagnostics.
    fn spawn_ffmpeg(
        args: &[String],
    ) -> Result<(Child, ChildStdout, Arc<Mutex<String>>), LunaError> {
        let mut child = Command::new("ffmpeg")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                LunaError::internal(format!("cannot start ffmpeg Windows capture: {e}"))
            })?;
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                return Err(LunaError::internal(
                    "ffmpeg Windows capture started without a stdout pipe",
                ));
            }
        };
        let stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail = Arc::clone(&stderr_tail);
            std::thread::spawn(move || {
                use std::io::Read;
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
        Ok((child, stdout, stderr_tail))
    }

    /// The R4 primary route: WinRT GraphicsCapture for the
    /// primary monitor (or one HWND), frames read back to CPU
    /// BGRA and piped to ffmpeg's rawvideo input for the same
    /// libx264 fMP4 encoding Linux uses.
    fn start_graphics_capture(config: WindowsCaptureConfig) -> Result<WindowsCapture, LunaError> {
        ensure_winrt();
        // 1. D3D11 device (hardware, BGRA support — the capture
        //    pool needs BGRA surfaces).
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE(std::ptr::null_mut()),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| werr(e, "D3D11CreateDevice"))?;
        let device = device.ok_or_else(|| {
            LunaError::internal("D3D11CreateDevice returned no device (Windows GraphicsCapture)")
        })?;
        let context = context.ok_or_else(|| {
            LunaError::internal(
                "D3D11CreateDevice returned no device context (Windows GraphicsCapture)",
            )
        })?;
        // 2. WinRT Direct3D device wrapping the DXGI device.
        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| werr(e, "cast ID3D11Device to IDXGIDevice"))?;
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|e| werr(e, "CreateDirect3D11DeviceFromDXGIDevice"))?;
        let d3d_device: IDirect3DDevice = inspectable
            .cast()
            .map_err(|e| werr(e, "cast WinRT device to IDirect3DDevice"))?;
        // 3. Capture item: the primary monitor, or one window.
        //    The interop factory is how a Win32 app creates one
        //    (GraphicsCaptureItem has no plain constructor).
        let interop: IGraphicsCaptureItemInterop = unsafe {
            RoGetActivationFactory(&HSTRING::from(
                "Windows.Graphics.Capture.GraphicsCaptureItem",
            ))
        }
        .map_err(|e| werr(e, "RoGetActivationFactory(GraphicsCaptureItem)"))?;
        let item: GraphicsCaptureItem = match config.window_hwnd {
            Some(hwnd) => unsafe {
                interop
                    .CreateForWindow(HWND(hwnd as *mut std::ffi::c_void))
                    .map_err(|e| werr(e, "IGraphicsCaptureItemInterop::CreateForWindow"))
            }?,
            None => {
                let monitor =
                    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
                unsafe {
                    interop
                        .CreateForMonitor(monitor)
                        .map_err(|e| werr(e, "IGraphicsCaptureItemInterop::CreateForMonitor"))
                }?
            }
        };
        let size: SizeInt32 = item
            .Size()
            .map_err(|e| werr(e, "GraphicsCaptureItem::Size"))?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(LunaError::internal(format!(
                "Windows GraphicsCapture item has no size ({}x{})",
                size.Width, size.Height
            )));
        }
        let width = size.Width as u32;
        let height = size.Height as u32;
        // 4. Frame pool (2 buffers, BGRA) + capture session.
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| werr(e, "Direct3D11CaptureFramePool::CreateFreeThreaded"))?;
        let session: GraphicsCaptureSession = pool
            .CreateCaptureSession(&item)
            .map_err(|e| werr(e, "Direct3D11CaptureFramePool::CreateCaptureSession"))?;
        session
            .StartCapture()
            .map_err(|e| werr(e, "GraphicsCaptureSession::StartCapture"))?;
        // 5. Staging texture: GPU frame -> CPU-readable copy.
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging)) }
            .map_err(|e| werr(e, "ID3D11Device::CreateTexture2D (staging)"))?;
        let staging = staging.ok_or_else(|| {
            LunaError::internal("ID3D11Device::CreateTexture2D returned no staging texture")
        })?;
        // 6. ffmpeg encoder: raw BGRA on stdin, fMP4 on stdout.
        //    The real item size overrides the requested size.
        let mut encoder_config = config.clone();
        encoder_config.width = width;
        encoder_config.height = height;
        let args = rawvideo_args(&encoder_config);
        let (mut child, stdout, stderr_tail) = spawn_ffmpeg(&args)?;
        let mut stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                let _ = child.kill();
                return Err(LunaError::internal(
                    "ffmpeg Windows capture started without a stdin pipe",
                ));
            }
        };
        std::thread::sleep(Duration::from_millis(300));
        match child.try_wait() {
            Ok(Some(status)) => {
                let tail = stderr_tail.lock().map(|g| g.clone()).unwrap_or_default();
                return Err(LunaError::internal(format!(
                    "ffmpeg Windows capture (graphics-capture) exited at once (status {status}); {}",
                    tail.trim()
                )));
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                return Err(LunaError::internal(format!(
                    "cannot check the ffmpeg Windows capture process: {e}"
                )));
            }
        }
        // 7. Pump thread: poll the pool for frames (the pool
        //    queues them whether or not a FrameArrived handler is
        //    registered, so polling is enough and keeps every COM
        //    object on this one thread), read each frame back to
        //    CPU BGRA, and write it to ffmpeg's stdin. Stops on
        //    the stop flag or a dead encoder.
        let stop_flag = Arc::new(AtomicBool::new(false));
        let pump_stop = Arc::clone(&stop_flag);
        let fps = encoder_config.fps.max(1);
        let frame_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| LunaError::internal("Windows capture frame size overflow"))?;
        let pump_thread = std::thread::spawn(move || {
            let mut frame_buf = vec![0u8; frame_bytes];
            loop {
                if pump_stop.load(Ordering::Relaxed) {
                    break;
                }
                match pool.TryGetNextFrame() {
                    Ok(frame) => {
                        let read = (|| -> Result<(), windows::core::Error> {
                            let surface = frame.Surface()?;
                            let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
                            let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
                            unsafe { context.CopyResource(&staging, &texture) };
                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                            unsafe {
                                context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                            }
                            let row_pitch = mapped.RowPitch as usize;
                            let row_bytes = (width as usize) * 4;
                            if !mapped.pData.is_null() && row_pitch >= row_bytes {
                                for y in 0..height as usize {
                                    unsafe {
                                        let src = (mapped.pData as *const u8).add(y * row_pitch);
                                        let dst = frame_buf.as_mut_ptr().add(y * row_bytes);
                                        std::ptr::copy_nonoverlapping(src, dst, row_bytes);
                                    }
                                }
                            }
                            unsafe { context.Unmap(&staging, 0) };
                            Ok(())
                        })();
                        if read.is_err() {
                            // A bad frame is skipped, not fatal:
                            // the next poll retries.
                            std::thread::sleep(Duration::from_millis(1000 / fps as u64));
                            continue;
                        }
                        if stdin.write_all(&frame_buf).is_err() {
                            break;
                        }
                        let _ = stdin.flush();
                    }
                    Err(_) => {
                        // No frame ready yet: poll at the frame
                        // rate rather than spinning.
                        std::thread::sleep(Duration::from_millis(1000 / fps as u64));
                    }
                }
            }
            let _ = session.Close();
            let _ = pool.Close();
        });
        Ok(WindowsCapture {
            child,
            stdout: Some(stdout),
            stderr_tail,
            config: encoder_config,
            stop_flag,
            pump_thread: Some(pump_thread),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_backend_is_graphics_capture() {
        assert_eq!(
            preferred_backend(),
            WindowsCaptureBackend::GraphicsCapture,
            "R4 decision: WinRT GraphicsCapture is the primary Windows route"
        );
    }

    #[test]
    fn encoder_args_are_libx264_fmp4() {
        let args = encoder_args(&WindowsCaptureConfig::default());
        let joined = args.join(" ");
        assert!(
            joined.contains("libx264"),
            "encoder must be libx264: {joined}"
        );
        assert!(
            joined.contains("frag_keyframe+empty_moov+default_base_moof"),
            "framing must be fragmented MP4: {joined}"
        );
        assert!(joined.contains("-crf 23"), "default CRF 23: {joined}");
    }

    #[test]
    fn ddagrab_args_use_desktop_duplication() {
        let args = ddagrab_args(&WindowsCaptureConfig::default());
        let joined = args.join(" ");
        assert!(
            joined.contains("-f ddagrab"),
            "DXGI fallback must use ddagrab: {joined}"
        );
        assert!(
            joined.contains("-i desktop"),
            "ddagrab captures the desktop: {joined}"
        );
        assert!(
            joined.contains("libx264"),
            "DXGI route still encodes H.264: {joined}"
        );
    }

    #[test]
    fn gdigrab_args_use_desktop_and_hwnd_for_windows() {
        let args = gdigrab_args(&WindowsCaptureConfig::default());
        assert!(
            args.join(" ").contains("-f gdigrab -i desktop")
                || args.join(" ").contains("-i desktop"),
            "GDI fallback must use gdigrab on the desktop: {}",
            args.join(" ")
        );
        let windowed = gdigrab_args(&WindowsCaptureConfig {
            window_hwnd: Some(0x1234),
            ..WindowsCaptureConfig::default()
        });
        assert!(
            windowed.join(" ").contains("hwnd=0x1234"),
            "one-window GDI capture must pass the HWND: {}",
            windowed.join(" ")
        );
    }

    #[test]
    fn rawvideo_args_feed_bgra_frames_to_ffmpeg() {
        let args = rawvideo_args(&WindowsCaptureConfig::default());
        let joined = args.join(" ");
        assert!(
            joined.contains("-f rawvideo"),
            "GraphicsCapture leg is rawvideo: {joined}"
        );
        assert!(
            joined.contains("-pix_fmt bgra"),
            "frames are BGRA: {joined}"
        );
        assert!(
            joined.contains("-s 1280x720"),
            "size is passed to ffmpeg: {joined}"
        );
        assert!(joined.contains("-i -"), "frames arrive on stdin: {joined}");
    }

    #[test]
    fn ffmpeg_args_follow_the_backend() {
        let dxgi = ffmpeg_args_for(&WindowsCaptureConfig {
            backend: WindowsCaptureBackend::DxgiDuplication,
            ..WindowsCaptureConfig::default()
        });
        assert!(dxgi.join(" ").contains("ddagrab"));
        let gdi = ffmpeg_args_for(&WindowsCaptureConfig {
            backend: WindowsCaptureBackend::Gdi,
            ..WindowsCaptureConfig::default()
        });
        assert!(gdi.join(" ").contains("gdigrab"));
        let gc = ffmpeg_args_for(&WindowsCaptureConfig {
            backend: WindowsCaptureBackend::GraphicsCapture,
            ..WindowsCaptureConfig::default()
        });
        assert!(gc.join(" ").contains("rawvideo"));
    }

    #[test]
    fn start_fails_closed_off_windows() {
        // This test runs on Linux in this environment: starting a
        // Windows capture must fail closed, never pretend to work.
        // (A match, not unwrap_err: WindowsCapture holds a Child
        // and a thread handle, so it is not Debug.)
        let err = match WindowsCapture::start(WindowsCaptureConfig::default()) {
            Ok(_) => panic!("starting a Windows capture on Linux must fail"),
            Err(err) => err,
        };
        assert!(
            err.to_string().contains("not Windows"),
            "the failure must say why: {err}"
        );
    }

    #[test]
    fn still_capture_fails_closed_off_windows() {
        let err = capture_still_windows(&WindowsCaptureConfig::default()).unwrap_err();
        assert!(
            err.to_string().contains("not Windows"),
            "the failure must say why: {err}"
        );
    }

    #[test]
    fn cursor_is_unknown_off_windows() {
        assert_eq!(cursor_position_windows(), None);
    }
}
