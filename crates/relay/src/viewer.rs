//! The browser viewer page, served by Luna itself.
//!
//! One static page (`viewer/index.html`): a Media Source Extensions
//! player for the fragmented-MP4 stream, live/frozen/paused/still
//! labels, a cursor overlay positioned from the `relay.cursor`
//! messages, a snapshot highlight box + vision box from
//! `relay.sync`, a pairing form, and Pause / Resume / Stop buttons.
//! R3 adds: co-pilot pointing (an amber marker, never a click),
//! Take control / Hand back buttons, click-the-picture and typing
//! while holding a host-granted timed control session, and black
//! mask boxes over password fields the tree identifies. A watch
//! link is never a control link: control needs a separate host
//! grant, and every viewer action goes through `relay.control`.

/// The viewer page HTML, embedded at compile time.
pub const VIEWER_HTML: &str = include_str!("../viewer/index.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_page_has_the_player_and_the_labels() {
        assert!(VIEWER_HTML.contains("MediaSource"));
        assert!(VIEWER_HTML.contains("relay.watch"));
        assert!(VIEWER_HTML.contains("relay.pair"));
        assert!(VIEWER_HTML.contains("Watch-only"));
        assert!(VIEWER_HTML.contains("relay.cursor"));
        assert!(VIEWER_HTML.contains("relay.sync"));
        assert!(VIEWER_HTML.contains("LIVE"));
        assert!(VIEWER_HTML.contains("FROZEN"));
        assert!(VIEWER_HTML.contains("PAUSED"));
        assert!(VIEWER_HTML.contains("STILL"));
        assert!(VIEWER_HTML.contains("cursor-dot"));
        assert!(VIEWER_HTML.contains("action-line"));
        assert!(VIEWER_HTML.contains("highlight"));
        assert!(VIEWER_HTML.contains("vision-box"));
    }

    #[test]
    fn viewer_page_has_pause_resume_stop_but_no_direct_desktop_commands() {
        // Pause / resume / stop are allowed, and R3 adds pointing
        // and granted control — but only through the relay.control
        // channel (holder-checked, audited), never as direct
        // relay.click / relay.type / relay.mouse commands.
        assert!(VIEWER_HTML.contains("relay.pause"));
        assert!(VIEWER_HTML.contains("relay.resume"));
        assert!(VIEWER_HTML.contains("relay.stop"));
        assert!(VIEWER_HTML.contains("Pause Luna"));
        assert!(VIEWER_HTML.contains("Stop relay"));
        assert!(!VIEWER_HTML.contains("relay.click"));
        assert!(!VIEWER_HTML.contains("relay.type"));
        assert!(!VIEWER_HTML.contains("relay.key"));
        assert!(!VIEWER_HTML.contains("relay.mouse"));
    }

    #[test]
    fn viewer_page_has_pointing_control_and_masking() {
        // R3: co-pilot pointing, timed control take / hand-back,
        // and password-field masking.
        assert!(VIEWER_HTML.contains("relay.point"));
        assert!(VIEWER_HTML.contains("relay.control-take"));
        assert!(VIEWER_HTML.contains("relay.control-handback"));
        assert!(VIEWER_HTML.contains("relay.control"));
        assert!(VIEWER_HTML.contains("relay.mask"));
        assert!(VIEWER_HTML.contains("point-marker"));
        assert!(VIEWER_HTML.contains("mask-box"));
        assert!(VIEWER_HTML.contains("Take control"));
        assert!(VIEWER_HTML.contains("Hand back to Luna"));
        assert!(VIEWER_HTML.contains("Password masking unavailable"));
    }

    #[test]
    fn viewer_page_labels_no_snapshot_and_stale_honestly() {
        assert!(VIEWER_HTML.contains("No snapshot yet"));
        assert!(VIEWER_HTML.contains("STALE"));
        assert!(VIEWER_HTML.contains("confidence"));
    }
}
