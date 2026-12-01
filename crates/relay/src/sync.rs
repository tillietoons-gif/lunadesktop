//! Frame-to-snapshot sync (R2): every video frame carries the
//! snapshot id Luna was working from, and the viewer highlights the
//! element from that snapshot.
//!
//! The video itself is fragmented MP4 — per-frame metadata cannot
//! be stuffed into the binary chunks without breaking MSE playback
//! — so the sync rides alongside as `relay.sync` JSON messages on
//! the same WebSocket, emitted by the stream about once a second
//! and whenever the snapshot changes. Each message names the
//! snapshot, the element Luna is working on (ref, role, name, pixel
//! bounds from the snapshot), and whether that snapshot is stale.
//!
//! Source of truth: the task loop (or any snapshot taker) writes
//! `<root>/relay/sync.json` after each snapshot via
//! `write_sync_for_snapshot`; the stream reads it with
//! `current_sync`. When there is no snapshot at all the message
//! says `"snapshot_id": null` and the viewer says "no snapshot"
//! instead of inventing one. Staleness is real, not guessed: a
//! sync is stale when a *newer* snapshot exists on disk than the
//! one the sync names — the screen has moved on past the snapshot
//! the viewer is highlighting.
//!
//! Vision: when the snapshot was a vision snapshot, the sync
//! carries the vision box (bounds + confidence + source
//! "fixture" or "tesseract"). Real OCR is not installed on this VM
//! (see Phase 4), so live vision boxes here come from the fixture
//! adapter in tests; the field names the source honestly.

use std::path::{Path, PathBuf};

use luna_desktop_core::snapshot::Bounds;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One vision element as shown to the viewer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisionBox {
    pub text: String,
    pub role: String,
    pub bounds: Bounds,
    /// Confidence 0.0–1.0, as reported by the grounding adapter.
    pub confidence: f64,
    /// "fixture" (test labels) or "tesseract" (real OCR).
    pub source: String,
}

/// What the viewer highlights for the current frame.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncInfo {
    /// Snapshot id Luna was working from, or `None` when Luna has
    /// taken no snapshot in this state root yet.
    pub snapshot_id: Option<String>,
    /// Ref of the element Luna is working on, e.g. `@sabc:e1`
    /// (or `@sabc:v1` for vision). Empty when there is none.
    #[serde(default)]
    pub ref_text: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub name: String,
    /// Pixel bounds of the element, from the snapshot.
    #[serde(default)]
    pub bounds: Bounds,
    /// "tree" (accessibility), "vision", or "none".
    #[serde(default = "default_source")]
    pub source: String,
    /// Vision box, when the element came from vision grounding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<VisionBox>,
    /// `true` when a newer snapshot exists than the one named
    /// here — the screen has moved on; the highlight may no
    /// longer match what is on screen.
    #[serde(default)]
    pub stale: bool,
    /// Epoch seconds this sync was written.
    pub updated_at: u64,
}

fn default_source() -> String {
    "none".to_string()
}

impl SyncInfo {
    /// No snapshot yet — the honest empty state.
    pub fn none() -> Self {
        Self {
            snapshot_id: None,
            ref_text: String::new(),
            role: String::new(),
            name: String::new(),
            bounds: Bounds::default(),
            source: "none".to_string(),
            vision: None,
            stale: false,
            updated_at: crate::session::epoch_secs(),
        }
    }

    /// The `relay.sync` message the viewer receives.
    pub fn to_message(&self) -> Value {
        let mut msg = json!({
            "type": "relay.sync",
            "snapshot_id": self.snapshot_id,
            "ref": self.ref_text,
            "role": self.role,
            "name": self.name,
            "bounds": {
                "x": self.bounds.x,
                "y": self.bounds.y,
                "width": self.bounds.width,
                "height": self.bounds.height,
            },
            "source": self.source,
            "stale": self.stale,
            "updated_at": self.updated_at,
        });
        if let Some(vision) = &self.vision {
            msg["vision"] = json!({
                "text": vision.text,
                "role": vision.role,
                "bounds": {
                    "x": vision.bounds.x,
                    "y": vision.bounds.y,
                    "width": vision.bounds.width,
                    "height": vision.bounds.height,
                },
                "confidence": vision.confidence,
                "source": vision.source,
            });
        }
        msg
    }
}

/// Path of the sync file.
pub fn sync_path(root: &Path) -> PathBuf {
    root.join("relay").join("sync.json")
}

/// Write a sync record atomically (0600, like all Luna state).
pub fn write_sync(root: &Path, info: &SyncInfo) -> Result<(), luna_desktop_core::error::LunaError> {
    let bytes = serde_json::to_vec_pretty(info).map_err(|e| {
        luna_desktop_core::error::LunaError::internal(format!("cannot serialise relay sync: {e}"))
    })?;
    luna_desktop_core::state::write_atomic(&sync_path(root), &bytes)
}

/// Read the sync record, if one was ever written.
pub fn read_sync(root: &Path) -> Option<SyncInfo> {
    let text = std::fs::read_to_string(sync_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Current sync for a frame: the stored record, with `stale`
/// recomputed against the newest snapshot on disk. No record at
/// all means "no snapshot" — never invented.
pub fn current_sync(root: &Path) -> SyncInfo {
    let mut info = match read_sync(root) {
        Some(info) => info,
        None => return SyncInfo::none(),
    };
    if let Some(id) = &info.snapshot_id {
        let newest = luna_desktop_core::state::list_snapshot_ids(root);
        if let Some(first) = newest.first()
            && first != id
        {
            info.stale = true;
        }
    }
    info
}

/// Build and write the sync record for a snapshot: the first
/// addressable ref in its refmap (preferring a vision ref, which
/// is the element vision grounding actually saw). Used by the task
/// loop after every snapshot step, and by tests.
pub fn write_sync_for_snapshot(
    root: &Path,
    snapshot_id: &str,
) -> Result<SyncInfo, luna_desktop_core::error::LunaError> {
    let map = luna_desktop_core::state::load_refmap(root, snapshot_id)?;
    // Refs are stored in hash order, not number order — pick
    // deterministically: the lowest-numbered vision ref, else the
    // lowest-numbered ref of any kind.
    let chosen = map
        .refs
        .iter()
        .filter(|r| r.kind == "vision")
        .min_by_key(|r| r.number)
        .or_else(|| map.refs.iter().min_by_key(|r| r.number));
    let mut info = SyncInfo::none();
    info.snapshot_id = Some(snapshot_id.to_string());
    info.updated_at = crate::session::epoch_secs();
    if let Some(saved) = chosen {
        info.ref_text = saved.render();
        info.role = saved.role.clone();
        info.name = saved.name.clone();
        info.bounds = saved.identity.bounds.clone();
        if saved.kind == "vision" {
            info.source = "vision".to_string();
            // SavedRef records the source only as "vision" — the
            // fixture-vs-OCR distinction lives in the env: a
            // fixture path means test labels, not OCR. Say so.
            let grounding_source =
                if std::env::var("LUNA_DESKTOP_VISION_FIXTURE").is_ok_and(|v| !v.is_empty()) {
                    "fixture".to_string()
                } else {
                    "vision".to_string()
                };
            info.vision = Some(VisionBox {
                text: saved.name.clone(),
                role: saved.role.clone(),
                bounds: saved.identity.bounds.clone(),
                confidence: saved.confidence.unwrap_or(0.0),
                source: grounding_source,
            });
        } else {
            info.source = "tree".to_string();
        }
    } else {
        info.source = "none".to_string();
    }
    write_sync(root, &info)?;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_desktop_core::refs::{CaptureProof, SavedRef};
    use luna_desktop_core::snapshot::{Element, Window};
    use luna_desktop_core::state::RefMap;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-sync-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn write_refmap(root: &Path, snapshot_id: &str, refs: Vec<SavedRef>) {
        let dir = root.join("snapshots").join(snapshot_id);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let map = RefMap {
            snapshot_id: snapshot_id.to_string(),
            refs,
        };
        std::fs::write(
            dir.join("refmap.json"),
            serde_json::to_vec_pretty(&map).expect("serialise"),
        )
        .expect("write refmap");
    }

    fn tree_ref(snapshot_id: &str) -> SavedRef {
        let element = Element {
            role: "button".to_string(),
            name: "Submit".to_string(),
            bounds: Bounds {
                x: 100,
                y: 200,
                width: 80,
                height: 30,
            },
            ..Element::default()
        };
        let window = Window::default();
        SavedRef::from_element(snapshot_id, 1, &element, &window, CaptureProof::Unique)
    }

    #[test]
    fn no_sync_file_means_no_snapshot() {
        let root = tmp_root("none");
        let info = current_sync(&root);
        assert!(info.snapshot_id.is_none());
        assert_eq!(info.source, "none");
        assert!(!info.stale);
        let msg = info.to_message();
        assert!(msg.get("snapshot_id").unwrap().is_null());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_from_tree_snapshot_carries_bounds() {
        let root = tmp_root("tree");
        write_refmap(&root, "sabc", vec![tree_ref("sabc")]);
        let info = write_sync_for_snapshot(&root, "sabc").expect("write sync");
        assert_eq!(info.snapshot_id.as_deref(), Some("sabc"));
        assert_eq!(info.source, "tree");
        assert_eq!(info.name, "Submit");
        assert_eq!(info.bounds.x, 100);
        assert_eq!(info.bounds.width, 80);
        assert!(!info.stale);
        let back = current_sync(&root);
        assert_eq!(back.ref_text, info.ref_text);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn newer_snapshot_marks_sync_stale() {
        let root = tmp_root("stale");
        write_refmap(&root, "sabc", vec![tree_ref("sabc")]);
        write_sync_for_snapshot(&root, "sabc").expect("write sync");
        // A newer snapshot appears (later mtime): the old sync is stale.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        write_refmap(&root, "sdef", vec![tree_ref("sdef")]);
        let back = current_sync(&root);
        assert!(back.stale, "a newer snapshot must mark the old sync stale");
        assert_eq!(back.snapshot_id.as_deref(), Some("sabc"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vision_ref_carries_box_and_confidence() {
        let root = tmp_root("vision");
        let element = luna_desktop_vision::VisionElement {
            text: "Submit".to_string(),
            role: "button".to_string(),
            bounds: luna_desktop_vision::VisionBounds {
                x: 50,
                y: 60,
                width: 90,
                height: 25,
            },
            confidence: 0.95,
            region: "Form".to_string(),
            source: "fixture".to_string(),
        };
        let window = Window::default();
        let saved = SavedRef::from_vision("svis", 1, &element, &window, CaptureProof::Unique);
        assert_eq!(saved.kind, "vision");
        write_refmap(&root, "svis", vec![saved]);
        let info = write_sync_for_snapshot(&root, "svis").expect("write sync");
        assert_eq!(info.source, "vision");
        let vision = info.vision.as_ref().expect("vision box");
        assert_eq!(vision.confidence, 0.95);
        assert_eq!(vision.bounds.x, 50);
        let msg = info.to_message();
        assert_eq!(
            msg.get("vision")
                .and_then(|v| v.get("confidence"))
                .and_then(|v| v.as_f64()),
            Some(0.95)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fixture_adapter_grounds_the_vision_box() {
        // The existing vision fixture adapter (not OCR) is the test
        // source for vision boxes: real tesseract is not installed.
        let fixture =
            std::env::temp_dir().join(format!("luna-vision-fixture-{}.json", std::process::id()));
        std::fs::write(
            &fixture,
            r#"{"elements": [{"text": "Submit", "role": "button", "x": 10, "y": 20, "width": 80, "height": 30, "confidence": 0.95, "region": "Form"}]}"#,
        )
        .expect("write fixture");
        let grounding = luna_desktop_vision::FixtureGrounding::new(fixture.to_string_lossy());
        let elements = grounding.load().expect("ground fixture");
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].confidence, 0.95);
        assert_eq!(elements[0].source, "fixture");
        let _ = std::fs::remove_file(&fixture);
    }
}
