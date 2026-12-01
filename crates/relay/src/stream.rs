//! One live video source: an ffmpeg capture plus cursor polling,
//! frame-to-snapshot sync, and adaptive quality (R2), feeding
//! `RelayEvent`s to the remote server's connection loop.
//!
//! Threads feed one bounded channel (capacity 8): a reader thread
//! owns the ffmpeg capture and pushes 32 KiB fMP4 chunks; a cursor
//! thread polls the pointer every 500 ms; a sync thread emits a
//! `relay.sync` message about once a second (and whenever the
//! snapshot changes). The reader measures how long each push
//! blocks — that is the drain lag — and the quality controller
//! steps the capture down the ladder (Full 15 fps → Reduced 8 fps
//! → Low 5 fps → Still) when the drain cannot keep up, restarting
//! ffmpeg at the new rung and telling the viewer with a
//! `relay.restart` message so it can rebuild its MediaSource
//! (a second init segment in the same SourceBuffer would fail).
//! In Still mode there is no video: one sharp JPEG is captured
//! whenever the sync file changes (i.e. on every Luna action) and
//! sent as `RelayEvent::Still`.
//!
//! `stop()` sets the stop flag, kills ffmpeg, and joins the
//! threads; the reader then sends `RelayEvent::End`, which is how
//! the server knows the stream is over.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use luna_desktop_core::error::LunaError;
use luna_desktop_remote::{RelayEvent, RelaySource};

use crate::capture::{CaptureConfig, capture_ready, capture_still, start_platform_capture};
use crate::cursor::pointer_position;
use crate::quality::{QualityController, QualityLevel, QualityStats, write_stats};
use crate::record::{RelayRecorder, SharedRecorder};
use crate::sync::current_sync;

/// Push an event onto the bounded channel, waiting while it is full.
/// Each 100 ms spent waiting is one lag sample for the quality
/// controller (the drain cannot keep up). Returns `false` when the
/// channel is gone or the stop flag is set while waiting.
fn push_blocking(
    tx: &SyncSender<RelayEvent>,
    stop: &Arc<AtomicBool>,
    quality: &Arc<Mutex<QualityController>>,
    mut event: RelayEvent,
) -> bool {
    loop {
        match tx.try_send(event) {
            Ok(()) => return true,
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => return false,
            Err(std::sync::mpsc::TrySendError::Full(returned)) => {
                if stop.load(Ordering::Relaxed) {
                    return false;
                }
                if let Ok(mut controller) = quality.lock() {
                    controller.observe_lag(100);
                    controller.record_dropped();
                }
                std::thread::sleep(Duration::from_millis(100));
                event = returned;
            }
        }
    }
}

/// Push an advisory event (cursor / sync / restart): try once, drop
/// it when the channel is full — a stale cursor position or sync
/// message is worthless, and dropping it never stalls the video.
fn push_advisory(tx: &SyncSender<RelayEvent>, event: RelayEvent) -> bool {
    tx.try_send(event).is_ok()
}

/// A live relay source backed by one ffmpeg capture.
pub struct RelayStream {
    rx: Receiver<RelayEvent>,
    stop_flag: Arc<AtomicBool>,
    ffmpeg_pid: Arc<Mutex<u32>>,
    quality: Arc<Mutex<QualityController>>,
    root: std::path::PathBuf,
    /// R5: the session recorder this stream owns, if it claimed
    /// it (claim-once per session — see `record.rs`). Finalized
    /// in `stop()`.
    recorder: Option<Arc<Mutex<RelayRecorder>>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    cursor_thread: Option<std::thread::JoinHandle<()>>,
    sync_thread: Option<std::thread::JoinHandle<()>>,
}

impl RelayStream {
    /// Start a capture on `config`, reading sync state from
    /// `root`. `force_slow` starts the quality ladder already
    /// degraded (the `--slow` flag / throttled-client test).
    /// Fails when the platform cannot capture (missing encoder,
    /// unreachable display, refused window id, or no capture
    /// route on this platform at all — macOS in R4).
    pub fn start(
        config: CaptureConfig,
        root: &std::path::Path,
        force_slow: bool,
    ) -> Result<Self, LunaError> {
        Self::start_with_recorder(config, root, force_slow, Arc::new(Mutex::new(None)))
    }

    /// Start a capture that may record: `shared` holds the
    /// session's recorder, if the host enabled recording for this
    /// session (`relay start --record <name>`). The first stream
    /// to start claims it; later streams stream live but do not
    /// record (see `record.rs`).
    pub fn start_with_recorder(
        config: CaptureConfig,
        root: &std::path::Path,
        force_slow: bool,
        shared: SharedRecorder,
    ) -> Result<Self, LunaError> {
        // Claim-once: take the recorder out of the shared slot.
        // A stream that finds the slot empty records nothing.
        let recorder = shared
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .map(|recorder| Arc::new(Mutex::new(recorder)));
        capture_ready(&config)?;
        let (tx, rx) = sync_channel::<RelayEvent>(8);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let quality = Arc::new(Mutex::new(QualityController::new(force_slow)));
        let ffmpeg_pid = Arc::new(Mutex::new(0u32));
        let root_buf = root.to_path_buf();

        let reader_tx = tx.clone();
        let reader_stop = Arc::clone(&stop_flag);
        let reader_quality = Arc::clone(&quality);
        let reader_pid = Arc::clone(&ffmpeg_pid);
        let reader_root = root_buf.clone();
        let reader_config = config.clone();
        let reader_recorder = recorder.clone();
        let reader_thread = std::thread::spawn(move || {
            reader_loop(
                reader_tx,
                reader_stop,
                reader_quality,
                reader_pid,
                reader_root,
                reader_config,
                reader_recorder,
            );
        });

        let cursor_stop = Arc::clone(&stop_flag);
        let cursor_tx = tx.clone();
        let display = config.display.clone();
        let cursor_thread = std::thread::spawn(move || {
            let mut last: Option<(i32, i32)> = None;
            loop {
                if cursor_stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(pos) = pointer_position(&display)
                    && last != Some(pos)
                {
                    last = Some(pos);
                    // Advisory: a full channel drops this
                    // position (the next poll sends a fresh one).
                    let _ = push_advisory(&cursor_tx, RelayEvent::Cursor { x: pos.0, y: pos.1 });
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });

        let sync_stop = Arc::clone(&stop_flag);
        let sync_tx = tx;
        let sync_root = root_buf.clone();
        let sync_quality = Arc::clone(&quality);
        let sync_recorder = recorder.clone();
        let sync_thread = std::thread::spawn(move || {
            let mut last = String::new();
            let mut last_point = String::new();
            let mut point_shown = false;
            let mut last_mask = String::new();
            let mut ticks = 0u32;
            loop {
                if sync_stop.load(Ordering::Relaxed) {
                    break;
                }
                ticks += 1;
                // Stats are written periodically (every ~5 s), not
                // only on stop: `relay stop` kills the server with
                // SIGTERM, so a Drop-time write alone would never
                // land, and the adaptation would be unmeasurable.
                if ticks.is_multiple_of(5) {
                    let stats = sync_quality.lock().map(|g| g.stats()).unwrap_or_default();
                    write_stats(&sync_root, &stats);
                }
                let info = current_sync(&sync_root);
                let mut message = info.to_message();
                message["paused"] =
                    serde_json::Value::Bool(luna_desktop_core::pause::is_paused(&sync_root));
                let rendered = message.to_string();
                if rendered != last {
                    last = rendered.clone();
                    // R5: the recording's event timeline carries
                    // the same sync, so replay can line a video
                    // moment up with the snapshot Luna had then.
                    if let Some(rec) = &sync_recorder
                        && let Ok(mut recorder) = rec.lock()
                    {
                        recorder.note_event("sync", &message);
                    }
                    // Advisory: a full channel drops this sync
                    // (the next tick sends a fresh one).
                    let _ = push_advisory(&sync_tx, RelayEvent::Sync(message));
                }
                // R3: co-pilot points — broadcast a point when it
                // appears or changes, and an expiry message once
                // it has died, so every watcher sees the same
                // marker and it clears on its own after 30 s. No
                // point at all means nothing to clear.
                match crate::point::read_point(&sync_root) {
                    Some(point) => {
                        let rendered = crate::point::point_message(&point).to_string();
                        if rendered != last_point {
                            last_point = rendered.clone();
                            point_shown = true;
                            let value: serde_json::Value =
                                serde_json::from_str(&rendered).unwrap_or_default();
                            if let Some(rec) = &sync_recorder
                                && let Ok(mut recorder) = rec.lock()
                            {
                                recorder.note_event("point", &value);
                            }
                            let _ = push_advisory(&sync_tx, RelayEvent::Point(value));
                        }
                    }
                    None => {
                        if point_shown {
                            point_shown = false;
                            last_point.clear();
                            let _ = push_advisory(
                                &sync_tx,
                                RelayEvent::Point(crate::point::point_expired_message()),
                            );
                        }
                    }
                }
                // R3: password-field masks — the boxes over the
                // latest snapshot's password fields, or
                // tree_available false when there is no tree to
                // mask from (the honest real-desktop state).
                let (boxes, tree_available) = crate::masking::current_masks(&sync_root);
                let snapshot_id = info.snapshot_id.clone();
                let mask_rendered =
                    crate::masking::mask_message(&boxes, tree_available, snapshot_id.as_deref())
                        .to_string();
                if mask_rendered != last_mask {
                    last_mask = mask_rendered.clone();
                    let value: serde_json::Value =
                        serde_json::from_str(&mask_rendered).unwrap_or_default();
                    if let Some(rec) = &sync_recorder
                        && let Ok(mut recorder) = rec.lock()
                    {
                        recorder.note_event("mask", &value);
                    }
                    let _ = push_advisory(&sync_tx, RelayEvent::Mask(value));
                }
                std::thread::sleep(Duration::from_millis(1000));
            }
        });

        Ok(Self {
            rx,
            stop_flag,
            ffmpeg_pid,
            quality,
            root: root_buf,
            recorder,
            reader_thread: Some(reader_thread),
            cursor_thread: Some(cursor_thread),
            sync_thread: Some(sync_thread),
        })
    }

    /// A source that ends at once (used when a capture cannot be
    /// started for a watcher: the viewer gets `relay.ended` instead
    /// of a hung connection, and the failure is logged by the
    /// caller).
    pub fn empty() -> Self {
        let (tx, rx) = sync_channel::<RelayEvent>(8);
        let _ = tx.try_send(RelayEvent::End);
        Self {
            rx,
            stop_flag: Arc::new(AtomicBool::new(true)),
            ffmpeg_pid: Arc::new(Mutex::new(0)),
            quality: Arc::new(Mutex::new(QualityController::new(false))),
            root: std::env::temp_dir(),
            recorder: None,
            reader_thread: None,
            cursor_thread: None,
            sync_thread: None,
        }
    }

    /// Pid of the ffmpeg child behind this stream (0 when there is
    /// no capture), for the active indicator.
    pub fn capture_pid(&self) -> u32 {
        self.ffmpeg_pid.lock().map(|g| *g).unwrap_or(0)
    }

    /// Current adaptive-quality measurements.
    pub fn quality_stats(&self) -> QualityStats {
        self.quality.lock().map(|g| g.stats()).unwrap_or_default()
    }

    /// Stop the capture: signal the threads, kill ffmpeg (the
    /// reader then sends `End`), and join. Idempotent. Writes the
    /// final quality stats so the adaptation is measurable after
    /// the session, and finalizes the recording this stream owns
    /// (R5), so `relay replay` can run it.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        let pid = self.capture_pid();
        if pid > 0 {
            // Kill the ffmpeg child by pid so the reader thread's
            // stdout read unblocks at once. The reader also calls
            // the capture's own kill() when it sees the stop flag;
            // this is the belt-and-braces that unblocks it.
            // `kill` is Unix; Windows uses taskkill.
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .output();
            #[cfg(not(target_os = "windows"))]
            let _ = std::process::Command::new("kill")
                .arg(pid.to_string())
                .output();
        }
        if let Some(thread) = self.reader_thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.cursor_thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.sync_thread.take() {
            let _ = thread.join();
        }
        let stats = self.quality_stats();
        write_stats(&self.root, &stats);
        if let Some(recorder) = self.recorder.take()
            && let Ok(mut recorder) = recorder.lock()
        {
            recorder.finalize();
        }
    }
}

/// The reader thread: own the ffmpeg capture for its lifetime,
/// restart it when the quality ladder steps down (or back up),
/// and run the still loop at the bottom rung.
fn reader_loop(
    tx: SyncSender<RelayEvent>,
    stop: Arc<AtomicBool>,
    quality: Arc<Mutex<QualityController>>,
    ffmpeg_pid: Arc<Mutex<u32>>,
    root: std::path::PathBuf,
    base_config: CaptureConfig,
    recorder: Option<Arc<Mutex<RelayRecorder>>>,
) {
    let mut level = quality
        .lock()
        .map(|g| g.level())
        .unwrap_or(QualityLevel::Full);
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if level == QualityLevel::Still {
            if !still_loop(&tx, &stop, &quality, &root, &base_config, &recorder) {
                break;
            }
            level = quality
                .lock()
                .map(|g| g.level())
                .unwrap_or(QualityLevel::Full);
            continue;
        }
        let mut config = base_config.clone();
        config.fps = level.fps().unwrap_or(15);
        config.crf = level.crf();
        // R4: the platform capture (Linux x11grab, Windows
        // GraphicsCapture / DXGI / GDI) behind one trait, so the
        // reader loop below is platform-blind.
        let mut capture = match start_platform_capture(&config) {
            Ok(capture) => capture,
            Err(_) => {
                let _ = tx.try_send(RelayEvent::End);
                return;
            }
        };
        if let Ok(mut pid) = ffmpeg_pid.lock() {
            *pid = capture.pid();
        }
        // R5: a new capture run starts a new recording segment
        // (a new init segment mid-file would break playback).
        if let Some(rec) = &recorder
            && let Ok(mut recorder) = rec.lock()
        {
            recorder.begin_segment();
        }
        let mut stdout = match capture.take_stdout() {
            Some(stdout) => stdout,
            None => {
                let _ = tx.try_send(RelayEvent::End);
                return;
            }
        };
        let mut buf = [0u8; 32 * 1024];
        let mut restarted = false;
        loop {
            if stop.load(Ordering::Relaxed) {
                capture.kill();
                break;
            }
            let new_level = quality.lock().map(|g| g.level()).unwrap_or(level);
            if new_level != level {
                // Ladder moved: tell the viewer to rebuild its
                // MediaSource, then restart ffmpeg at the new rung.
                let _ = push_advisory(
                    &tx,
                    RelayEvent::Sync(serde_json::json!({
                        "type": "relay.restart",
                        "mode": new_level.as_str(),
                    })),
                );
                // R5: the restart is in the recording timeline,
                // and the next capture run starts a new segment.
                if let Some(rec) = &recorder
                    && let Ok(mut recorder) = rec.lock()
                {
                    recorder.note_restart(new_level.as_str());
                }
                capture.kill();
                level = new_level;
                restarted = true;
                break;
            }
            match std::io::Read::read(&mut stdout, &mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut controller) = quality.lock() {
                        controller.record_frame(n);
                    }
                    let chunk = buf[..n].to_vec();
                    // R5: the recording gets the chunk before it
                    // is pushed — the recording holds what was
                    // captured, even if the live drain drops it.
                    if let Some(rec) = &recorder
                        && let Ok(mut recorder) = rec.lock()
                    {
                        recorder.append_video(&chunk);
                    }
                    // Push blocking, so a slow drain is a measured
                    // lag sample (see push_blocking), not a silent
                    // stall, and the stop flag is still honoured.
                    let started = Instant::now();
                    if !push_blocking(&tx, &stop, &quality, RelayEvent::Video(chunk)) {
                        capture.kill();
                        let _ = tx.try_send(RelayEvent::End);
                        return;
                    }
                    let blocked_ms = started.elapsed().as_millis() as u64;
                    if blocked_ms >= 10
                        && let Ok(mut controller) = quality.lock()
                    {
                        controller.observe_lag(blocked_ms);
                    }
                }
                Err(_) => break,
            }
        }
        capture.kill();
        if let Ok(mut pid) = ffmpeg_pid.lock() {
            *pid = 0;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !restarted {
            // ffmpeg exited on its own (not a ladder restart):
            // the capture is over.
            break;
        }
    }
    // R5: close the last segment so the recording is a complete
    // file even when the stream ends here (the final manifest is
    // written by RelayStream::stop()).
    if let Some(rec) = &recorder
        && let Ok(mut recorder) = rec.lock()
    {
        recorder.end_segment();
    }
    let _ = tx.try_send(RelayEvent::End);
}

/// Still mode: no video. Capture one sharp JPEG whenever the sync
/// file changes (every Luna action writes a new sync), and send it
/// as `RelayEvent::Still`. Returns `false` when the stream should
/// end (stop flag or channel closed), `true` when the ladder
/// stepped back up to video.
fn still_loop(
    tx: &SyncSender<RelayEvent>,
    stop: &Arc<AtomicBool>,
    quality: &Arc<Mutex<QualityController>>,
    root: &std::path::Path,
    base_config: &CaptureConfig,
    recorder: &Option<Arc<Mutex<RelayRecorder>>>,
) -> bool {
    let mut last_sync = String::new();
    // Send one still immediately, so the viewer is never left
    // staring at a dead video element.
    let mut first = true;
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let info = current_sync(root);
        let rendered = info.to_message().to_string();
        if first || rendered != last_sync {
            first = false;
            last_sync = rendered;
            match capture_still(base_config) {
                Ok(jpeg) => {
                    let started = Instant::now();
                    if push_blocking(
                        tx,
                        stop,
                        quality,
                        RelayEvent::Still {
                            jpeg,
                            snapshot_id: info.snapshot_id.clone(),
                        },
                    ) {
                        // R5: a still is not video — it is logged
                        // in the recording timeline, not appended
                        // to the MP4.
                        if let Some(rec) = recorder
                            && let Ok(mut recorder) = rec.lock()
                        {
                            recorder.note_still(info.snapshot_id.as_deref());
                        }
                        let blocked_ms = started.elapsed().as_millis() as u64;
                        if let Ok(mut controller) = quality.lock() {
                            controller.record_still();
                            // A fast still drain is the recovery
                            // signal: step back up to video.
                            if blocked_ms < 50 {
                                controller.observe_lag(blocked_ms);
                            }
                        }
                    } else {
                        return false;
                    }
                }
                Err(_) => {
                    // Still capture failed (display gone?): wait and
                    // retry once a second rather than ending the
                    // stream in a tight loop.
                    std::thread::sleep(Duration::from_millis(1000));
                    continue;
                }
            }
        }
        if quality
            .lock()
            .map(|g| g.level())
            .unwrap_or(QualityLevel::Still)
            != QualityLevel::Still
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

impl RelaySource for RelayStream {
    fn next_event(&mut self, timeout: Duration) -> Option<RelayEvent> {
        if timeout.is_zero() {
            self.rx.try_recv().ok()
        } else {
            self.rx.recv_timeout(timeout).ok()
        }
    }
}

impl Drop for RelayStream {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("luna-stream-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn empty_stream_ends_at_once() {
        let mut stream = RelayStream::empty();
        assert!(matches!(
            stream.next_event(Duration::from_millis(100)),
            Some(RelayEvent::End)
        ));
        assert!(stream.next_event(Duration::from_millis(10)).is_none());
    }

    #[test]
    fn start_fails_on_unreachable_display() {
        let root = tmp_root("bad-display");
        let config = CaptureConfig {
            display: ":99".to_string(),
            ..CaptureConfig::default()
        };
        assert!(RelayStream::start(config, &root, false).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn still_capture_produces_a_jpeg_when_a_desktop_is_up() {
        if !std::path::Path::new("/tmp/.X11-unix/X0").exists() {
            eprintln!("SKIP: no test desktop for still capture");
            return;
        }
        let config = CaptureConfig::default();
        let jpeg = capture_still(&config).expect("still capture");
        assert!(jpeg.len() > 1000, "a 1280x720 JPEG should exceed 1 KB");
        assert_eq!(&jpeg[0..2], &[0xFF, 0xD8], "JPEG must start with SOI");
        assert_eq!(
            &jpeg[jpeg.len() - 2..],
            &[0xFF, 0xD9],
            "JPEG must end with EOI"
        );
    }

    #[test]
    fn recorded_stream_writes_playable_segment_and_manifest() {
        if !std::path::Path::new("/tmp/.X11-unix/X0").exists() {
            eprintln!("SKIP: no test desktop for recorded stream");
            return;
        }
        let root = tmp_root("recorded");
        let meta = crate::record::RecordingMeta {
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
        };
        let recorder =
            crate::record::RelayRecorder::start(&root, "demo", &meta).expect("start recorder");
        let shared: SharedRecorder = Arc::new(Mutex::new(Some(recorder)));
        let shared_check = Arc::clone(&shared);
        let mut stream =
            RelayStream::start_with_recorder(CaptureConfig::default(), &root, false, shared)
                .expect("start stream");
        // Claim-once: the shared slot is empty after the first
        // stream takes the recorder; a second stream would record
        // nothing.
        assert!(
            shared_check.lock().map(|g| g.is_none()).unwrap_or(false),
            "the first stream must claim the recorder"
        );
        // Drain ~4 s of real video.
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let mut video_bytes = 0usize;
        while std::time::Instant::now() < deadline {
            if let Some(RelayEvent::Video(bytes)) = stream.next_event(Duration::from_millis(500)) {
                video_bytes += bytes.len();
            }
        }
        assert!(video_bytes > 5000, "a live stream must deliver real video");
        stream.stop();
        let manifest = crate::record::read_manifest(&root, "demo").expect("read manifest");
        assert!(manifest.finalized, "stop() must write the final manifest");
        assert_eq!(manifest.segments.len(), 1, "one capture run is one segment");
        assert!(
            manifest.bytes as usize >= video_bytes / 2,
            "most streamed bytes are recorded"
        );
        assert!(manifest.bytes > 5000);
        // The recorded segment must decode as the real stream did.
        let probe = crate::record::probe_video(
            &crate::record::recording_dir(&root, "demo").join(&manifest.segments[0].file),
        );
        assert!(
            probe.verified,
            "recorded segment must decode: {:?}",
            probe.note
        );
        assert_eq!(probe.codec.as_deref(), Some("h264"));
        assert_eq!(probe.width, Some(1280));
        assert_eq!(probe.height, Some(720));
        assert!(
            probe.duration_secs.unwrap_or(0.0) >= 2.0,
            "segment must span seconds"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
