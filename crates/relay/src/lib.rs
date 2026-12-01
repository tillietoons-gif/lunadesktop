//! Luna Relay (R3, viewer control): capture a Linux desktop with
//! ffmpeg x11grab, encode H.264 (libx264) as fragmented MP4, and
//! stream it over Luna's existing encrypted WebSocket remote, with
//! a browser viewer page served by Luna itself.
//!
//! R3 adds, on top of R2: co-pilot pointing (a marker, never an
//! action), host-granted timed viewer control (click/type through
//! Luna's policy choke point and the input lease, with an XTest
//! fallback on a real X11 desktop where Luna's adapter has no
//! input ops), take-over / hand-back with audit lines, high-risk
//! actions still needing approval, and password-field masking
//! where the accessibility tree identifies the field.
//!
//! Watch-only by default, and by design: a watch link is never a
//! control link (decided in docs/RELAY_DECISIONS.md). The host sees
//! a relay is live (on-screen indicator window +
//! `<root>/relay/active.json`) and stops it with `luna-desktop
//! relay stop` or takes control back with `relay takeover`.
//!
//! Honest limits, R2: screen capture only; the cursor overlay
//! comes from a real XQueryPointer call on Linux and is "unknown"
//! elsewhere; Luna's real adapter still fails closed with
//! PERM_DENIED on this VM, so the stream shows the real desktop
//! while Luna itself cannot yet act on it through AT-SPI —
//! snapshot sync is proven against the mock adapter + the real
//! stream and labelled as such where the real tree is absent.
//! Real OCR is not installed; vision boxes in tests come from the
//! fixture adapter and say so.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod capture;
pub mod control;
pub mod cursor;
pub mod grants;
pub mod handover;
pub mod links;
pub mod masking;
pub mod platform;
pub mod point;
pub mod quality;
pub mod record;
pub mod serve;
pub mod session;
pub mod stream;
pub mod sync;
pub mod viewer;
pub mod xtest;

pub use capture::{
    CaptureConfig, FfmpegCapture, VideoCapture, capture_ready, capture_still,
    contains_init_segment, encoder_available, start_platform_capture, window_size,
};
pub use control::{HostControl, audit_relay};
pub use cursor::pointer_position;
pub use grants::{ControlGrant, control_grant_secs, grant_control, live_grant_for, revoke_control};
pub use handover::{ControlSession, current_control, hand_back, take_control, takeover};
pub use links::{
    ensure_pairing, issue_link, link_expiry_secs, pair_device, renew_link, validate_token,
};
pub use masking::{MaskBox, current_masks, password_fields};
pub use platform::{PlatformCapability, indicator_text, relay_capabilities};
pub use point::{Point, point_message, read_point, write_point};
pub use quality::{QualityController, QualityLevel, QualityStats};
pub use record::{
    RecordingManifest, RecordingMeta, RelayRecorder, SharedRecorder, VideoProbe, epoch_ms,
    list_recordings, probe_video, read_events, read_manifest, recording_dir, recordings_dir,
};
pub use serve::{RelayOptions, serve_relay};
pub use session::{
    ActiveInfo, RelaySession, RelayState, active_path, read_active, relay_dir, session_alive,
};
pub use stream::RelayStream;
pub use sync::{SyncInfo, VisionBox, current_sync, write_sync, write_sync_for_snapshot};
pub use viewer::VIEWER_HTML;
