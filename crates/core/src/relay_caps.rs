//! Luna Relay per-platform capability table (R4).
//!
//! One honest row per platform: what captures the screen, what
//! encodes it, whether it works, and whether it has ever been
//! seen live. This lives in core (not the relay crate) so
//! `doctor` can report it without depending on the relay — and
//! so the relay crate, `relay status`, and docs/PARITY.md all
//! read the same rows instead of each inventing their own.
//!
//! Statuses: `working` (live-verified here), `implemented —
//! untested-live` (code exists and compiles, never run live),
//! `not-done` (no route exists; `relay start` fails closed).

use serde::Serialize;

/// One row of the relay capability table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlatformCapability {
    /// `linux`, `windows`, or `macos`.
    pub platform: &'static str,
    /// Screen capture route.
    pub capture: &'static str,
    /// Encoder (same H.264 fMP4 everywhere it exists).
    pub encoder: &'static str,
    /// `working`, `implemented — untested-live`, or `not-done`.
    pub status: &'static str,
    /// Has a live frame ever been captured through this route?
    pub live_tested: bool,
    /// The honest detail: what was verified, and what was not.
    pub detail: &'static str,
}

/// The relay capability table: Linux, Windows, macOS.
pub fn relay_capabilities() -> Vec<PlatformCapability> {
    vec![
        PlatformCapability {
            platform: "linux",
            capture: "ffmpeg x11grab (X11)",
            encoder: "ffmpeg + libx264 (H.264 fragmented MP4)",
            status: "working",
            live_tested: true,
            detail: "Verified live on the R0 test desktop (Xvfb :0, 1280x720) in R1–R3: real H.264 fMP4 streamed over WSS and decoded with ffprobe.",
        },
        PlatformCapability {
            platform: "windows",
            capture: "WinRT GraphicsCapture (Direct3D11 frame pool) — primary; DXGI duplication via ffmpeg ddagrab — fallback; GDI via ffmpeg gdigrab — last resort",
            encoder: "ffmpeg + libx264 (H.264 fragmented MP4)",
            status: "implemented — untested-live",
            live_tested: false,
            detail: "R4: implemented in crates/windows/src/capture.rs, compiles for x86_64-pc-windows-gnu (windows 0.101 bindings), ffmpeg argument builders unit-tested on Linux. No Windows live rig exists in this environment, so no live frame has ever been captured; the cross-machine live test with Tillie's Windows device is NOT DONE.",
        },
        PlatformCapability {
            platform: "macos",
            capture: "not implemented",
            encoder: "ffmpeg + libx264 (would apply)",
            status: "not-done",
            live_tested: false,
            detail: "No macOS capture route exists; relay start fails closed on macOS.",
        },
    ]
}

/// The capability row for the platform this binary is running
/// on (`linux`, `windows`, or `macos`; anything else reports
/// the macOS-style not-done row under its own name).
pub fn current_platform_capability() -> PlatformCapability {
    let os = std::env::consts::OS;
    relay_capabilities()
        .into_iter()
        .find(|row| row.platform == os)
        .unwrap_or(PlatformCapability {
            platform: "other",
            capture: "not implemented",
            encoder: "ffmpeg + libx264 (would apply)",
            status: "not-done",
            live_tested: false,
            detail: "No capture route exists on this platform; relay start fails closed.",
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_all_three_platforms() {
        let rows = relay_capabilities();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].platform, "linux");
        assert_eq!(rows[1].platform, "windows");
        assert_eq!(rows[2].platform, "macos");
    }

    #[test]
    fn linux_row_is_working_and_live_tested() {
        let row = relay_capabilities()
            .into_iter()
            .find(|r| r.platform == "linux")
            .expect("linux row");
        assert_eq!(row.status, "working");
        assert!(row.live_tested);
    }

    #[test]
    fn windows_row_is_implemented_but_never_live_tested() {
        let row = relay_capabilities()
            .into_iter()
            .find(|r| r.platform == "windows")
            .expect("windows row");
        assert_eq!(row.status, "implemented — untested-live");
        assert!(!row.live_tested);
        assert!(
            row.detail.contains("NOT DONE"),
            "the row must say the live test is not done: {}",
            row.detail
        );
    }

    #[test]
    fn macos_row_is_not_done() {
        let row = relay_capabilities()
            .into_iter()
            .find(|r| r.platform == "macos")
            .expect("macos row");
        assert_eq!(row.status, "not-done");
        assert!(!row.live_tested);
    }

    #[test]
    fn current_platform_reports_honestly_here() {
        // This environment is Linux: the current row must be the
        // working one, not a borrowed Windows/macOS claim.
        let row = current_platform_capability();
        assert_eq!(row.platform, "linux");
        assert!(row.live_tested);
    }
}
