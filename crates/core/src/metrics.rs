//! Trace metrics (Phase 2, E7 basic): action latency, verification
//! rate, stale-ref rate, and policy denial rate per app.
//!
//! The daemon owns the live counters and persists them to
//! `<root>/daemon/metrics.json`; `trace show` surfaces the stored
//! summary. Policy denial rate is 0 until Phase 3 builds the policy
//! engine — that is recorded here, not hidden.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::LunaError;
use crate::state::write_atomic;

/// Counters for one app.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppMetrics {
    /// Actions recorded for this app.
    #[serde(default)]
    pub actions: u64,
    /// Actions verified after the fact (`delivered_verified`).
    #[serde(default)]
    pub verified: u64,
    /// Actions that failed with `STALE_REF`.
    #[serde(default)]
    pub stale_refs: u64,
    /// Actions denied by policy (`POLICY_DENIED`).
    #[serde(default)]
    pub policy_denials: u64,
    /// Sum of action latencies in milliseconds.
    #[serde(default)]
    pub total_latency_ms: u64,
    /// Vision actions recorded for this app.
    #[serde(default)]
    pub vision_actions: u64,
    /// Vision actions verified after the fact.
    #[serde(default)]
    pub vision_verified: u64,
    /// Vision actions refused for low confidence.
    #[serde(default)]
    pub vision_low_confidence_refusals: u64,
    /// Sum of vision confidences (for the average).
    #[serde(default)]
    pub vision_confidence_sum: f64,
    /// Number of vision confidences recorded.
    #[serde(default)]
    pub vision_confidence_count: u64,
}

impl AppMetrics {
    /// Verification rate: verified / actions.
    pub fn verification_rate(&self) -> f64 {
        if self.actions == 0 {
            0.0
        } else {
            self.verified as f64 / self.actions as f64
        }
    }

    /// Stale-ref rate: stale refs / actions.
    pub fn stale_ref_rate(&self) -> f64 {
        if self.actions == 0 {
            0.0
        } else {
            self.stale_refs as f64 / self.actions as f64
        }
    }

    /// Policy denial rate: denials / actions (0 until Phase 3).
    pub fn policy_denial_rate(&self) -> f64 {
        if self.actions == 0 {
            0.0
        } else {
            self.policy_denials as f64 / self.actions as f64
        }
    }

    /// Mean action latency in milliseconds.
    pub fn avg_latency_ms(&self) -> f64 {
        if self.actions == 0 {
            0.0
        } else {
            self.total_latency_ms as f64 / self.actions as f64
        }
    }

    /// Vision verification rate: verified vision actions / all.
    pub fn vision_verification_rate(&self) -> f64 {
        if self.vision_actions == 0 {
            0.0
        } else {
            self.vision_verified as f64 / self.vision_actions as f64
        }
    }

    /// Mean vision confidence.
    pub fn vision_avg_confidence(&self) -> f64 {
        if self.vision_confidence_count == 0 {
            0.0
        } else {
            self.vision_confidence_sum / self.vision_confidence_count as f64
        }
    }

    /// Vision confidence summary: the mean confidence of
    /// vision actions that ran, and how many elements were refused
    /// for being below the threshold. Per-bucket histograms are
    /// not persisted in the summary, so they are not claimed here.
    pub fn vision_confidence_summary(&self) -> Value {
        serde_json::json!({
            "below_threshold": self.vision_low_confidence_refusals,
            "avg_confidence": self.vision_avg_confidence(),
        })
    }

    /// Summary JSON for one app.
    pub fn summary(&self) -> Value {
        serde_json::json!({
            "actions": self.actions,
            "verified": self.verified,
            "stale_refs": self.stale_refs,
            "policy_denials": self.policy_denials,
            "verification_rate": self.verification_rate(),
            "stale_ref_rate": self.stale_ref_rate(),
            "policy_denial_rate": self.policy_denial_rate(),
            "avg_latency_ms": self.avg_latency_ms(),
            "policy_denial_rate_note": "policy denials are recorded live since Phase 3",
            "vision": {
                "actions": self.vision_actions,
                "verified": self.vision_verified,
                "verification_rate": self.vision_verification_rate(),
                "low_confidence_refusals": self.vision_low_confidence_refusals,
                "avg_confidence": self.vision_avg_confidence(),
                "confidence": self.vision_confidence_summary(),
            },
        })
    }
}

/// All metrics, keyed by app name.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Metrics {
    /// Per-app counters.
    #[serde(default)]
    pub per_app: BTreeMap<String, AppMetrics>,
}

impl Metrics {
    /// Record one dispatched command.
    pub fn record(
        &mut self,
        app: &str,
        latency_ms: u64,
        delivery: Option<&str>,
        error_code: Option<&str>,
    ) {
        let entry = self.per_app.entry(app.to_string()).or_default();
        entry.actions += 1;
        entry.total_latency_ms += latency_ms;
        if delivery == Some("delivered_verified") {
            entry.verified += 1;
        }
        if error_code == Some("STALE_REF") {
            entry.stale_refs += 1;
        }
        if error_code == Some("POLICY_DENIED") {
            entry.policy_denials += 1;
        }
    }

    /// Record one vision action (or low-confidence refusal).
    pub fn record_vision(
        &mut self,
        app: &str,
        confidence: f64,
        verified: bool,
        low_confidence_refusal: bool,
    ) {
        let entry = self.per_app.entry(app.to_string()).or_default();
        if low_confidence_refusal {
            entry.vision_low_confidence_refusals += 1;
            // Refused elements do not join the confidence average:
            // it is the mean confidence of vision actions that ran.
            return;
        }
        entry.vision_actions += 1;
        if verified {
            entry.vision_verified += 1;
        }
        entry.vision_confidence_sum += confidence;
        entry.vision_confidence_count += 1;
    }

    /// Rebuild counters from a stored summary (as written by
    /// `save`): rates are re-derived, latency is approximated from
    /// the average. Used by stateless vision recordings, where no
    /// live daemon holds the counters.
    pub fn from_summary(value: &Value) -> Self {
        let mut metrics = Metrics::default();
        if let Some(per_app) = value.get("per_app").and_then(|v| v.as_object()) {
            for (app, summary) in per_app {
                let actions = summary.get("actions").and_then(|v| v.as_u64()).unwrap_or(0);
                let avg = summary
                    .get("avg_latency_ms")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let mut entry = AppMetrics {
                    actions,
                    verified: summary
                        .get("verified")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    stale_refs: summary
                        .get("stale_refs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    policy_denials: summary
                        .get("policy_denials")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    total_latency_ms: (avg * actions as f64) as u64,
                    ..Default::default()
                };
                if let Some(vision) = summary.get("vision") {
                    entry.vision_actions =
                        vision.get("actions").and_then(|v| v.as_u64()).unwrap_or(0);
                    entry.vision_verified =
                        vision.get("verified").and_then(|v| v.as_u64()).unwrap_or(0);
                    entry.vision_low_confidence_refusals = vision
                        .get("low_confidence_refusals")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let avg_conf = vision
                        .get("avg_confidence")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    entry.vision_confidence_count = entry.vision_actions;
                    entry.vision_confidence_sum = avg_conf * entry.vision_confidence_count as f64;
                }
                metrics.per_app.insert(app.clone(), entry);
            }
        }
        metrics
    }

    /// Record one vision event into the persisted metrics summary
    /// under the state root, so `trace show` reports vision metrics
    /// even for stateless CLI runs (no daemon). Best-effort: a
    /// failure to persist never fails the action itself.
    pub fn record_vision_event(
        root: &Path,
        app: &str,
        confidence: f64,
        verified: bool,
        low_confidence_refusal: bool,
    ) {
        let mut metrics = Self::load_summary(root)
            .map(|value| Self::from_summary(&value))
            .unwrap_or_default();
        metrics.record_vision(app, confidence, verified, low_confidence_refusal);
        let _ = metrics.save(root);
    }

    /// Summary JSON for `trace show`.
    pub fn summary(&self) -> Value {
        let mut per_app = serde_json::Map::new();
        for (app, counters) in &self.per_app {
            per_app.insert(app.clone(), counters.summary());
        }
        serde_json::json!({ "per_app": per_app })
    }

    /// Path of the persisted metrics file.
    pub fn path(root: &Path) -> std::path::PathBuf {
        root.join("daemon").join("metrics.json")
    }

    /// Persist the summary to `<root>/daemon/metrics.json`.
    pub fn save(&self, root: &Path) -> Result<(), LunaError> {
        let bytes = serde_json::to_vec_pretty(&self.summary())
            .map_err(|e| LunaError::internal(format!("cannot serialise metrics: {e}")))?;
        write_atomic(&Self::path(root), &bytes)
    }

    /// Load the stored summary, if any.
    pub fn load_summary(root: &Path) -> Option<Value> {
        std::fs::read_to_string(Self::path(root))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_honest() {
        let mut metrics = Metrics::default();
        metrics.record("FixtureApp", 10, Some("delivered_verified"), None);
        metrics.record("FixtureApp", 20, None, Some("STALE_REF"));
        metrics.record("FixtureApp", 5, None, None);
        let app = &metrics.per_app["FixtureApp"];
        assert_eq!(app.actions, 3);
        assert_eq!(app.policy_denials, 0);
        assert!((app.verification_rate() - 1.0 / 3.0).abs() < 1e-9);
        assert!((app.stale_ref_rate() - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(app.policy_denial_rate(), 0.0);
        assert!((app.avg_latency_ms() - 35.0 / 3.0).abs() < 1e-9);
    }
}
