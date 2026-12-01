//! Relay platform support (R4): the per-platform capability
//! table (one row per platform, shared with `doctor` and `relay
//! status` — the rows themselves live in core, see
//! `luna_desktop_core::relay_caps`), and the host-visible
//! indicator text, which differs by platform and by whether the
//! session is LAN-visible.

pub use luna_desktop_core::relay_caps::{
    PlatformCapability, current_platform_capability, relay_capabilities,
};

/// Text for the on-screen host indicator, shared by the Linux
/// xmessage window and the Windows message box. Plain ASCII with
/// explicit newlines (the R1 xmessage lesson: UTF-8 renders as
/// mojibake under the C locale and long lines are cut off).
/// When the session is LAN-visible (`--public`), the indicator
/// says so — R0 decision (c) requires public reachability to be
/// visible on the real desktop while it lasts.
pub fn indicator_text(public: bool) -> String {
    let mut text = "LUNA RELAY IS LIVE - watch-only by default\n\nSomeone can watch this desktop live\nin a browser (video only). Clicking or\ntyping needs a separate timed host\ngrant (relay grant) and can be taken\nback instantly (relay takeover).\nStop it any time: click \"Stop relay\"\nhere, or run:\nluna-desktop relay stop"
        .to_string();
    if public {
        text.push_str("\n\nLAN-VISIBLE THIS SESSION (host-approved).\nWatching still needs pairing and a\nlive watch token. No public tunnel.");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_cover_linux_windows_macos() {
        let rows = relay_capabilities();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|r| r.platform == "linux" && r.live_tested));
        assert!(
            rows.iter()
                .any(|r| r.platform == "windows" && !r.live_tested),
            "Windows must be honest about never running live here"
        );
        assert!(
            rows.iter()
                .any(|r| r.platform == "macos" && r.status == "not-done"),
            "macOS must be reported as not done"
        );
    }

    #[test]
    fn indicator_text_names_lan_visibility_when_public() {
        assert!(
            !indicator_text(false).contains("LAN-VISIBLE"),
            "a loopback session must not claim LAN visibility"
        );
        assert!(
            indicator_text(true).contains("LAN-VISIBLE THIS SESSION"),
            "a --public session must say so on the indicator"
        );
        assert!(
            indicator_text(true).contains("No public tunnel"),
            "the indicator must say no public tunnel exists"
        );
    }
}
