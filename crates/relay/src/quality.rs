//! Adaptive quality + sharp-still fallback (R2).
//!
//! When the connection slows, Luna lowers fps / quality *before*
//! letting the picture lag behind Luna's actions; on a very slow
//! link it drops to a sharp still image refreshed on every Luna
//! action. The decision is driven by a real measurement, not a
//! guess: the video reader thread pushes fMP4 chunks into a small
//! bounded channel, and the time a push blocks (the drain — the
//! WebSocket send — cannot keep up) is the lag sample. Sustained
//! blocking means the viewer is behind; the controller steps down
//! a ladder:
//!
//!   Full (15 fps, crf 23) -> Reduced (8 fps, crf 30)
//!     -> Low (5 fps, crf 33) -> Still (one sharp JPEG per action)
//!
//! Recovery steps back up when the drain is fast again. Every
//! step, and the running totals, are recorded in
//! `<root>/relay/stats.json` (frames, bytes, dropped chunks, restarts,
//! mode, average and max lag) so the adaptation is measurable after
//! the fact — and in the live test. `force_slow` (the `--slow` flag
//! / `LUNA_RELAY_FORCE_SLOW=1`) starts the session already at
//! Reduced, so a slow link can be exercised without a real slow
//! network in the room.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Quality ladder rung.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityLevel {
    Full,
    Reduced,
    Low,
    Still,
}

impl QualityLevel {
    /// Capture fps for this rung (`None` in Still: no video).
    pub fn fps(self) -> Option<u32> {
        match self {
            Self::Full => Some(15),
            Self::Reduced => Some(8),
            Self::Low => Some(5),
            Self::Still => None,
        }
    }

    /// x264 constant-rate-factor for this rung.
    pub fn crf(self) -> u8 {
        match self {
            Self::Full => 23,
            Self::Reduced => 30,
            Self::Low => 33,
            Self::Still => 0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Reduced => "reduced",
            Self::Low => "low",
            Self::Still => "still",
        }
    }

    fn step_down(self) -> Self {
        match self {
            Self::Full => Self::Reduced,
            Self::Reduced => Self::Low,
            Self::Low => Self::Still,
            Self::Still => Self::Still,
        }
    }

    fn step_up(self) -> Self {
        match self {
            Self::Full => Self::Full,
            Self::Reduced => Self::Full,
            Self::Low => Self::Reduced,
            Self::Still => Self::Low,
        }
    }
}

/// Running adaptation measurements, written to `stats.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QualityStats {
    /// fMP4 chunks produced by the reader.
    pub frames: u64,
    /// Video bytes produced.
    pub bytes: u64,
    /// Chunks dropped because the drain could not keep up.
    pub dropped: u64,
    /// Times the capture was restarted at a lower rung.
    pub restarts: u64,
    /// Still images sent (Still rung).
    pub stills: u64,
    /// Current rung.
    pub mode: String,
    /// Mean drain-block time in ms over all samples.
    pub avg_lag_ms: f64,
    /// Worst drain-block time in ms.
    pub max_lag_ms: u64,
    /// Samples observed.
    pub samples: u64,
}

/// The controller: pure decision logic over lag samples, so it is
/// unit-testable without a network.
#[derive(Clone, Debug)]
pub struct QualityController {
    level: QualityLevel,
    /// Consecutive slow samples (>= 250 ms block) since the last
    /// step.
    slow_streak: u32,
    /// Consecutive fast samples (< 50 ms block) since the last step.
    fast_streak: u32,
    stats: QualityStats,
}

impl QualityController {
    pub fn new(force_slow: bool) -> Self {
        let level = if force_slow {
            QualityLevel::Reduced
        } else {
            QualityLevel::Full
        };
        let stats = QualityStats {
            mode: level.as_str().to_string(),
            ..QualityStats::default()
        };
        Self {
            level,
            slow_streak: 0,
            fast_streak: 0,
            stats,
        }
    }

    pub fn level(&self) -> QualityLevel {
        self.level
    }

    pub fn stats(&self) -> QualityStats {
        let mut stats = self.stats.clone();
        stats.mode = self.level.as_str().to_string();
        stats
    }

    /// Record one drain-block sample (ms the reader waited to push
    /// a chunk). Returns `Some(new level)` when the rung changes.
    pub fn observe_lag(&mut self, blocked_ms: u64) -> Option<QualityLevel> {
        self.stats.samples += 1;
        let total = self.stats.avg_lag_ms * (self.stats.samples - 1) as f64 + blocked_ms as f64;
        self.stats.avg_lag_ms = total / self.stats.samples as f64;
        if blocked_ms > self.stats.max_lag_ms {
            self.stats.max_lag_ms = blocked_ms;
        }
        if blocked_ms >= 100 {
            // A 100 ms block on one 32 KiB push means the drain is
            // behind: at 15 fps a push should take a few ms. The
            // reader reports stalls in 100 ms slices, so the slow
            // threshold must be 100, not 250 — three slices in a
            // row are 300 ms of continuous stall.
            self.slow_streak += 1;
            self.fast_streak = 0;
        } else if blocked_ms < 50 {
            self.fast_streak += 1;
            self.slow_streak = 0;
        } else {
            self.slow_streak = 0;
            self.fast_streak = 0;
        }
        if self.slow_streak >= 3 {
            self.slow_streak = 0;
            self.fast_streak = 0;
            let next = self.level.step_down();
            if next != self.level {
                self.level = next;
                self.stats.restarts += 1;
                return Some(next);
            }
        }
        if self.fast_streak >= 40 {
            self.fast_streak = 0;
            self.slow_streak = 0;
            let next = self.level.step_up();
            if next != self.level {
                self.level = next;
                self.stats.restarts += 1;
                return Some(next);
            }
        }
        None
    }

    pub fn record_frame(&mut self, bytes: usize) {
        self.stats.frames += 1;
        self.stats.bytes += bytes as u64;
    }

    pub fn record_dropped(&mut self) {
        self.stats.dropped += 1;
    }

    pub fn record_still(&mut self) {
        self.stats.stills += 1;
    }
}

/// Path of the stats file.
pub fn stats_path(root: &Path) -> PathBuf {
    root.join("relay").join("stats.json")
}

/// Write stats atomically (best effort — stats must never break a
/// stream).
pub fn write_stats(root: &Path, stats: &QualityStats) {
    if let Ok(bytes) = serde_json::to_vec_pretty(stats) {
        let _ = luna_desktop_core::state::write_atomic(&stats_path(root), &bytes);
    }
}

/// Read the last written stats, if any.
pub fn read_stats(root: &Path) -> Option<QualityStats> {
    let text = std::fs::read_to_string(stats_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_full_or_reduced_when_forced_slow() {
        assert_eq!(QualityController::new(false).level(), QualityLevel::Full);
        assert_eq!(
            QualityController::new(true).level(),
            QualityLevel::Reduced,
            "forced slow mode must start degraded, not full"
        );
        assert_eq!(QualityLevel::Full.fps(), Some(15));
        assert_eq!(QualityLevel::Still.fps(), None);
        assert!(QualityLevel::Full.crf() < QualityLevel::Reduced.crf());
    }

    #[test]
    fn three_slow_samples_step_down_the_ladder() {
        let mut controller = QualityController::new(false);
        assert_eq!(controller.observe_lag(300), None);
        assert_eq!(controller.observe_lag(300), None);
        assert_eq!(
            controller.observe_lag(300),
            Some(QualityLevel::Reduced),
            "3 x 300 ms blocks must step Full -> Reduced"
        );
        assert_eq!(controller.level(), QualityLevel::Reduced);
        for _ in 0..3 {
            controller.observe_lag(400);
        }
        assert_eq!(controller.level(), QualityLevel::Low);
        for _ in 0..3 {
            controller.observe_lag(500);
        }
        assert_eq!(controller.level(), QualityLevel::Still);
        // Still is the floor: more lag stays Still.
        assert_eq!(controller.observe_lag(900), None);
        assert_eq!(controller.observe_lag(900), None);
        assert_eq!(controller.observe_lag(900), None);
        assert_eq!(controller.level(), QualityLevel::Still);
    }

    #[test]
    fn hundred_ms_stall_slices_count_as_slow() {
        // The reader reports stalls in 100 ms slices; three in a
        // row are 300 ms of continuous stall and must step down.
        let mut controller = QualityController::new(false);
        assert_eq!(controller.observe_lag(100), None);
        assert_eq!(controller.observe_lag(100), None);
        assert_eq!(controller.observe_lag(100), Some(QualityLevel::Reduced));
    }

    #[test]
    fn fast_drain_steps_back_up() {
        let mut controller = QualityController::new(true); // Reduced
        for _ in 0..40 {
            controller.observe_lag(10);
        }
        assert_eq!(controller.level(), QualityLevel::Full);
    }

    #[test]
    fn stats_track_frames_lag_and_drops() {
        let mut controller = QualityController::new(false);
        controller.record_frame(1024);
        controller.record_frame(2048);
        controller.record_dropped();
        controller.observe_lag(100);
        controller.observe_lag(300);
        let stats = controller.stats();
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.bytes, 3072);
        assert_eq!(stats.dropped, 1);
        assert_eq!(stats.samples, 2);
        assert!((stats.avg_lag_ms - 200.0).abs() < 0.01);
        assert_eq!(stats.max_lag_ms, 300);
        assert_eq!(stats.mode, "full");
    }

    #[test]
    fn stats_round_trip_through_disk() {
        let root = std::env::temp_dir().join(format!("luna-quality-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut controller = QualityController::new(false);
        controller.record_frame(512);
        write_stats(&root, &controller.stats());
        let back = read_stats(&root).expect("read stats");
        assert_eq!(back.frames, 1);
        assert_eq!(back.bytes, 512);
        let _ = std::fs::remove_dir_all(&root);
    }
}
