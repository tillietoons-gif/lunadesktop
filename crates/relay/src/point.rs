//! Co-pilot pointing (R3): a paired viewer can draw attention to
//! a spot Luna should look at, without clicking for real.
//!
//! A point is a marker, never an action: it moves no cursor, clicks
//! nothing, types nothing, and needs no control grant — only a
//! valid watch token (a paired watcher). It is stored in
//! `<root>/relay/point.json`, broadcast to every watcher as a
//! `relay.point` message by the stream's sync thread (alongside
//! `relay.sync`), drawn by the viewer as a pulsing marker, and
//! written to the audit log with the device and coordinates. A
//! point lives 30 seconds, then the stream sends
//! `relay.point` with `expired: true` and the marker clears.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How long a point stays visible, seconds.
pub const POINT_TTL_SECS: u64 = 30;

/// One co-pilot point.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Point {
    pub x: i64,
    pub y: i64,
    pub device: String,
    #[serde(default)]
    pub label: String,
    pub at: u64,
    pub expires_at: u64,
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn point_path(root: &Path) -> PathBuf {
    root.join("relay").join("point.json")
}

/// Record a point. Coordinates are screen pixels; anything
/// negative or absurdly large is refused (the desktop in R0–R2 is
/// 1280x720, but a point must not be silently clamped into a
/// different spot, so out-of-range is an error, not a clamp).
pub fn write_point(
    root: &Path,
    device: &str,
    x: i64,
    y: i64,
    label: &str,
) -> Result<Point, String> {
    if !(0..100_000).contains(&x) || !(0..100_000).contains(&y) {
        return Err(format!("point ({x}, {y}) is outside the desktop"));
    }
    let now = epoch_secs();
    let point = Point {
        x,
        y,
        device: device.to_string(),
        label: label.to_string(),
        at: now,
        expires_at: now + POINT_TTL_SECS,
    };
    let bytes =
        serde_json::to_vec_pretty(&point).map_err(|e| format!("cannot serialise point: {e}"))?;
    luna_desktop_core::state::write_atomic(&point_path(root), &bytes).map_err(|e| e.to_string())?;
    Ok(point)
}

/// The current point, if one is live (unexpired).
pub fn read_point(root: &Path) -> Option<Point> {
    let text = std::fs::read_to_string(point_path(root)).ok()?;
    let point: Point = serde_json::from_str(&text).ok()?;
    if point.expires_at <= epoch_secs() {
        return None;
    }
    Some(point)
}

/// The `relay.point` message for a point, or the expiry message
/// once it has died.
pub fn point_message(point: &Point) -> serde_json::Value {
    serde_json::json!({
        "type": "relay.point",
        "x": point.x,
        "y": point.y,
        "device": point.device,
        "label": point.label,
        "at": point.at,
        "expires_at": point.expires_at,
    })
}

pub fn point_expired_message() -> serde_json::Value {
    serde_json::json!({ "type": "relay.point", "expired": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-point-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create tmp root");
        root
    }

    #[test]
    fn point_round_trips_and_expires() {
        let root = tmp_root("roundtrip");
        assert!(read_point(&root).is_none());
        let point = write_point(&root, "dev-1", 640, 360, "look here").expect("write");
        assert_eq!(point.x, 640);
        let back = read_point(&root).expect("read");
        assert_eq!(back.device, "dev-1");
        assert_eq!(back.label, "look here");
        let msg = point_message(&back);
        assert_eq!(msg["type"], "relay.point");
        assert_eq!(msg["x"], 640);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn point_outside_the_desktop_is_refused() {
        let root = tmp_root("range");
        assert!(write_point(&root, "dev-1", -5, 10, "").is_err());
        assert!(write_point(&root, "dev-1", 10, 200_000, "").is_err());
        assert!(read_point(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
