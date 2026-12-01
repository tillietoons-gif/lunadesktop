//! Relay recording (R5): when the host enables recording for a
//! session (off by default, per docs/RELAY_DECISIONS.md decision
//! (e) — `relay start --record <name>`), the video is recorded
//! alongside Luna's action trace so replay shows picture +
//! actions together.
//!
//! What lands on disk, under `<root>/relay/recordings/<name>/`:
//!
//! * `video-NNN.mp4` — the fMP4 bytes of the stream, in order.
//!   The stream is fragmented MP4 (init segment first, then one
//!   fragment per keyframe), so concatenating the chunks of one
//!   capture run is already a playable file. A quality-ladder
//!   restart starts a new capture (and a new init segment), so a
//!   restart starts a new segment file — each segment is a valid
//!   fMP4 file on its own, and the manifest lists them in order
//!   with their start offsets. Still-mode JPEGs are not video:
//!   they are logged in `events.jsonl` as `still` events, not
//!   appended to the MP4.
//! * `events.jsonl` — one timestamped line per sync / point /
//!   mask / restart / still event the stream emitted, in wall
//!   clock (`t_ms`, epoch ms) — the same clock Luna's action
//!   trace uses, so picture and actions line up. Every line is
//!   passed through Luna's redactor before it is written; no
//!   tokens, pairing codes, or secret-shaped values land here.
//! * `manifest.json` — session metadata, segment list, counters,
//!   and the name of the action recording (`record start`) that
//!   was active while this session ran, if any. It is rewritten
//!   every few seconds while recording, so a killed server still
//!   leaves a readable manifest (`finalized: false`); a clean
//!   stop writes the final one (`finalized: true`).
//!
//! Masking: the video is the same picture the watcher saw. R3
//! masks are viewer overlays, not burned into the video — the
//! manifest says so, and a recording does not pretend otherwise.
//! The redaction rule that does apply to the recording is the
//! metadata/log rule: no secrets in `events.jsonl` or the
//! manifest, and the action script linked from the manifest is
//! the ordinary Phase 6 recording, which already redacts
//! secret-shaped typed values.
//!
//! Recording is claim-once per session: the first watcher stream
//! to start owns the recorder (one capture per watcher already,
//! so a second watcher would write a second, interleaved copy
//! into the same files). Later watchers stream live but do not
//! record. The manifest records how many watchers recorded (1).

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use luna_desktop_core::error::LunaError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Directory holding relay recordings for this state root.
pub fn recordings_dir(root: &Path) -> PathBuf {
    root.join("relay").join("recordings")
}

/// Directory holding one recording.
pub fn recording_dir(root: &Path, name: &str) -> PathBuf {
    recordings_dir(root).join(name)
}

/// A recording name is safe to use as a directory name (same
/// rule as the Phase 6 action recordings).
pub fn valid_name(name: &str) -> bool {
    luna_desktop_core::record::valid_name(name)
}

/// One video segment: one capture run's fMP4 bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VideoSegment {
    pub file: String,
    pub bytes: u64,
    /// Epoch ms the segment started.
    pub started_at_ms: u64,
}

/// The recording manifest, written to `manifest.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordingManifest {
    pub name: String,
    pub started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    pub display: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub framing: String,
    /// `true` only when the owning stream stopped cleanly and
    /// wrote the final manifest; `false` means the server was
    /// killed (or is still running) and the numbers are the last
    /// periodic write.
    pub finalized: bool,
    #[serde(default)]
    pub segments: Vec<VideoSegment>,
    /// fMP4 chunks appended across all segments.
    pub frames: u64,
    /// Video bytes across all segments.
    pub bytes: u64,
    /// Quality-ladder restarts (each starts a new segment).
    pub restarts: u64,
    /// Still images sent while in Still mode (logged, not video).
    pub stills: u64,
    /// Name of the Phase 6 action recording active while this
    /// session ran, if any — the script `relay replay` replays
    /// through the same policy choke point as a live run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_script: Option<String>,
    /// Watchers that recorded into this recording (claim-once:
    /// always 1 when a recording exists).
    pub recorded_watchers: u32,
    /// Honest note: masks are viewer overlays, not burned in.
    pub masking_note: String,
}

/// Result of probing one video segment with ffprobe.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VideoProbe {
    pub file: String,
    pub verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    /// Why verification failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Epoch milliseconds now.
pub fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Name of the Phase 6 action recording active in this state
/// root right now, if any (`record start` writes it).
pub fn current_action_recording(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(luna_desktop_core::record::active_path(root)).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    doc.get("name")?.as_str().map(str::to_string)
}

/// Static session facts the recorder needs for the manifest.
#[derive(Clone, Debug)]
pub struct RecordingMeta {
    pub display: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// One live relay recording: segment files + events + manifest.
pub struct RelayRecorder {
    root: PathBuf,
    dir: PathBuf,
    manifest: RecordingManifest,
    segment_file: Option<File>,
    segment_index: u32,
    segment_bytes: u64,
    segment_started_ms: u64,
    events_file: File,
    last_manifest_write: Instant,
    /// `true` once `finalize` has written the final manifest —
    /// a second finalize (e.g. `stop()` then `Drop`) is a no-op.
    finished: bool,
}

/// A recorder shared between a session's streams; claim-once —
/// the first stream to start takes it, later streams get `None`.
pub type SharedRecorder = Arc<Mutex<Option<RelayRecorder>>>;

impl RelayRecorder {
    /// Start a recording. Fails on a bad name or when a recording
    /// of the same name already exists (never silently overwrite
    /// an earlier session's video).
    pub fn start(root: &Path, name: &str, meta: &RecordingMeta) -> Result<Self, LunaError> {
        if !valid_name(name) {
            return Err(LunaError::invalid_args(format!(
                "recording name '{name}' is not valid (use 1-64 letters, digits, '-' or '_')"
            )));
        }
        let dir = recording_dir(root, name);
        if dir.exists() {
            return Err(LunaError::invalid_args(format!(
                "a relay recording named '{name}' already exists under {}; pick another name or remove it first",
                recordings_dir(root).display()
            )));
        }
        luna_desktop_core::state::create_dir_private(&dir)?;
        let events_path = dir.join("events.jsonl");
        let events_file = File::create(&events_path).map_err(|e| {
            LunaError::internal(format!("cannot create relay recording events file: {e}"))
        })?;
        let started_at_ms = epoch_ms();
        let manifest = RecordingManifest {
            name: name.to_string(),
            started_at_ms,
            ended_at_ms: None,
            display: meta.display.clone(),
            width: meta.width,
            height: meta.height,
            fps: meta.fps,
            codec: "h264".to_string(),
            framing: "fmp4".to_string(),
            finalized: false,
            segments: Vec::new(),
            frames: 0,
            bytes: 0,
            restarts: 0,
            stills: 0,
            action_script: current_action_recording(root),
            recorded_watchers: 1,
            masking_note: "Masks are viewer overlays, not burned into the video: the recorded picture is what the watcher saw, and password-field masks from R3 are drawn by the viewer, not encoded into the file.".to_string(),
        };
        let mut recorder = Self {
            root: root.to_path_buf(),
            dir,
            manifest,
            segment_file: None,
            segment_index: 0,
            segment_bytes: 0,
            segment_started_ms: started_at_ms,
            events_file,
            last_manifest_write: Instant::now(),
            finished: false,
        };
        recorder.write_manifest();
        Ok(recorder)
    }

    /// Begin a new video segment (one capture run). Closes the
    /// previous segment, if any, and opens the next file.
    pub fn begin_segment(&mut self) {
        self.end_segment();
        let file_name = format!("video-{:03}.mp4", self.segment_index);
        self.segment_index += 1;
        let path = self.dir.join(&file_name);
        match File::create(&path) {
            Ok(file) => {
                self.segment_file = Some(file);
                self.segment_bytes = 0;
                self.segment_started_ms = epoch_ms();
                self.manifest.segments.push(VideoSegment {
                    file: file_name,
                    bytes: 0,
                    started_at_ms: self.segment_started_ms,
                });
                self.write_manifest();
            }
            Err(_) => {
                // Recording must never break the stream: a segment
                // that cannot open means this run is not recorded.
                self.segment_file = None;
            }
        }
    }

    /// Append one fMP4 chunk to the current segment. Best effort:
    /// a write failure is swallowed (the live stream matters
    /// more than the recording).
    pub fn append_video(&mut self, bytes: &[u8]) {
        if let Some(file) = self.segment_file.as_mut()
            && file.write_all(bytes).is_ok()
        {
            let _ = file.flush();
            self.segment_bytes += bytes.len() as u64;
            self.manifest.frames += 1;
            self.manifest.bytes += bytes.len() as u64;
            if let Some(segment) = self.manifest.segments.last_mut() {
                segment.bytes = self.segment_bytes;
            }
        }
        self.maybe_refresh_manifest();
    }

    /// Close the current segment (called on a ladder restart and
    /// on finish).
    pub fn end_segment(&mut self) {
        if let Some(file) = self.segment_file.take() {
            drop(file);
        }
    }

    /// Note a quality-ladder restart: the next capture run starts
    /// a new segment, and the restart is in the event timeline.
    pub fn note_restart(&mut self, mode: &str) {
        self.manifest.restarts += 1;
        self.note_event("restart", &json!({"mode": mode}));
    }

    /// Note a still image sent in Still mode (logged, not video).
    pub fn note_still(&mut self, snapshot_id: Option<&str>) {
        self.manifest.stills += 1;
        self.note_event("still", &json!({"snapshot_id": snapshot_id}));
    }

    /// Append one timestamped event to `events.jsonl`. The event
    /// is redacted as JSON before it is written (secret-shaped
    /// string values become `[REDACTED]`), so no secret from a
    /// sync/point/mask message lands in the recording.
    pub fn note_event(&mut self, kind: &str, event: &Value) {
        let redacted = luna_desktop_policy::redact::redact_json(
            event,
            luna_desktop_policy::redact::RedactionMode::Standard,
        );
        let line = json!({
            "t_ms": epoch_ms(),
            "kind": kind,
            "event": redacted,
        });
        if let Ok(text) = serde_json::to_string(&line) {
            let _ = writeln!(self.events_file, "{text}");
            let _ = self.events_file.flush();
        }
        self.maybe_refresh_manifest();
    }

    /// Rewrite the manifest when more than 5 s have passed since
    /// the last write, so a killed server still leaves a readable
    /// one.
    fn maybe_refresh_manifest(&mut self) {
        if self.last_manifest_write.elapsed() >= Duration::from_secs(5) {
            self.write_manifest();
        }
    }

    fn write_manifest(&mut self) {
        self.last_manifest_write = Instant::now();
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.manifest) {
            let _ = luna_desktop_core::state::write_atomic(&self.dir.join("manifest.json"), &bytes);
        }
    }

    /// Finish the recording: close the segment, resolve the
    /// action script (whatever `record start` was active when the
    /// session ended, else what was active when it started), and
    /// write the final manifest. Idempotent — a second call is a
    /// no-op (the stream's `stop()` and `Drop` both finalize).
    pub fn finalize(&mut self) -> RecordingManifest {
        if !self.finished {
            self.finished = true;
            self.end_segment();
            if let Some(script) = current_action_recording(&self.root) {
                self.manifest.action_script = Some(script);
            }
            self.manifest.ended_at_ms = Some(epoch_ms());
            self.manifest.finalized = true;
            self.write_manifest();
        }
        self.manifest.clone()
    }

    /// Finish the recording, consuming it.
    pub fn finish(mut self) -> RecordingManifest {
        self.finalize()
    }
}

/// Read a recording's manifest, if it exists and parses.
pub fn read_manifest(root: &Path, name: &str) -> Option<RecordingManifest> {
    let text = std::fs::read_to_string(recording_dir(root, name).join("manifest.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// List finished recordings (name + manifest summary each).
pub fn list_recordings(root: &Path) -> Vec<Value> {
    let dir = recordings_dir(root);
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        match read_manifest(root, &name) {
            Some(manifest) => out.push(json!({
                "name": manifest.name,
                "started_at_ms": manifest.started_at_ms,
                "ended_at_ms": manifest.ended_at_ms,
                "segments": manifest.segments.len(),
                "frames": manifest.frames,
                "bytes": manifest.bytes,
                "finalized": manifest.finalized,
                "action_script": manifest.action_script,
                "path": path.to_string_lossy(),
            })),
            None => out.push(json!({
                "name": name,
                "note": "manifest.json missing or unreadable",
                "path": path.to_string_lossy(),
            })),
        }
    }
    out.sort_by(|a, b| {
        a.get("name")
            .and_then(|v| v.as_str())
            .cmp(&b.get("name").and_then(|v| v.as_str()))
    });
    out
}

/// Read a recording's event timeline (timestamped sync / point /
/// mask / restart / still lines), oldest first.
pub fn read_events(root: &Path, name: &str) -> Vec<Value> {
    let text = match std::fs::read_to_string(recording_dir(root, name).join("events.jsonl")) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

/// Probe one video segment with ffprobe: codec, size, duration.
/// `verified` is false (with a note) when ffprobe is missing or
/// the file does not decode — never guessed.
pub fn probe_video(path: &Path) -> VideoProbe {
    let file = path.to_string_lossy().to_string();
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
            &file,
        ])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(_) => {
            return VideoProbe {
                file,
                verified: false,
                codec: None,
                width: None,
                height: None,
                duration_secs: None,
                note: Some("ffprobe is not installed, so the video was not verified".to_string()),
            };
        }
    };
    if !output.status.success() {
        return VideoProbe {
            file,
            verified: false,
            codec: None,
            width: None,
            height: None,
            duration_secs: None,
            note: Some(format!(
                "ffprobe failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
        };
    }
    let doc: Value = match serde_json::from_slice(&output.stdout) {
        Ok(doc) => doc,
        Err(_) => {
            return VideoProbe {
                file,
                verified: false,
                codec: None,
                width: None,
                height: None,
                duration_secs: None,
                note: Some("ffprobe output was not valid JSON".to_string()),
            };
        }
    };
    let stream = doc
        .get("streams")
        .and_then(|s| s.as_array())
        .and_then(|s| s.first())
        .cloned()
        .unwrap_or(Value::Null);
    let codec = stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let width = stream
        .get("width")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    let height = stream
        .get("height")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    let duration_secs = doc
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    let verified = codec.as_deref() == Some("h264") && width.is_some() && height.is_some();
    VideoProbe {
        file,
        verified,
        codec,
        width,
        height,
        duration_secs,
        note: if verified {
            None
        } else {
            Some("ffprobe did not report an h264 stream with a size".to_string())
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("luna-rec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn meta() -> RecordingMeta {
        RecordingMeta {
            display: ":0".to_string(),
            width: 1280,
            height: 720,
            fps: 15,
        }
    }

    #[test]
    fn recorder_writes_segments_events_and_manifest() {
        let root = tmp_root("basic");
        let mut recorder = RelayRecorder::start(&root, "demo", &meta()).expect("start");
        recorder.begin_segment();
        // Minimal fMP4-shaped bytes (ftyp box): the recorder does
        // not parse video, it preserves order.
        recorder.append_video(b"\x00\x00\x00\x18ftypisom");
        recorder.append_video(b"\x00\x00\x00\x10moov");
        recorder.note_event(
            "sync",
            &json!({"type": "relay.sync", "snapshot_id": "sabc"}),
        );
        recorder.note_restart("reduced");
        recorder.begin_segment();
        recorder.append_video(b"\x00\x00\x00\x18ftypisom");
        let manifest = recorder.finish();
        assert_eq!(manifest.segments.len(), 2);
        assert_eq!(manifest.frames, 3);
        // 12 + 8 bytes in segment 0, 12 bytes in segment 1.
        assert_eq!(manifest.bytes, 32);
        assert_eq!(manifest.restarts, 1);
        assert!(manifest.finalized);
        assert!(manifest.ended_at_ms.is_some());
        let back = read_manifest(&root, "demo").expect("read manifest");
        assert_eq!(back.segments.len(), 2);
        assert_eq!(back.frames, 3);
        let events = read_events(&root, "demo");
        assert_eq!(events.len(), 2, "one sync + one restart event");
        assert_eq!(events[0]["kind"], "sync");
        assert_eq!(events[1]["kind"], "restart");
        assert!(events[0]["t_ms"].as_u64().unwrap_or(0) >= manifest.started_at_ms);
        let listed = list_recordings(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "demo");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recorder_refuses_a_duplicate_name_and_a_bad_name() {
        let root = tmp_root("dup");
        let recorder = RelayRecorder::start(&root, "demo", &meta()).expect("first start");
        assert!(RelayRecorder::start(&root, "demo", &meta()).is_err());
        assert!(RelayRecorder::start(&root, "bad name!", &meta()).is_err());
        let _ = recorder.finish();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recording_events_redact_secrets() {
        let root = tmp_root("redact");
        let mut recorder = RelayRecorder::start(&root, "demo", &meta()).expect("start");
        recorder.note_event(
            "sync",
            &json!({"type": "relay.sync", "name": "sk-live-4eC39HqLyjWDarjtT1zdp7dc"}),
        );
        let _ = recorder.finish();
        let text = std::fs::read_to_string(recording_dir(&root, "demo").join("events.jsonl"))
            .expect("read events");
        assert!(
            !text.contains("sk-live-4eC39HqLyjWDarjtT1zdp7dc"),
            "a secret-shaped value must not land in the recording events"
        );
        assert!(
            text.contains("[REDACTED]"),
            "the redaction marker must be there instead"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_reports_missing_ffprobe_or_bad_file_honestly() {
        // A file that is not video: ffprobe fails, verified false.
        let root = tmp_root("probe");
        let dir = recording_dir(&root, "demo");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("video-000.mp4");
        std::fs::write(&path, b"not video at all").expect("write");
        let probe = probe_video(&path);
        assert!(!probe.verified);
        assert!(probe.note.is_some());
        let missing = probe_video(&dir.join("nope.mp4"));
        assert!(!missing.verified);
        let _ = std::fs::remove_dir_all(&root);
    }
}
