//! Vision element types, the [`Grounding`] trait, and the
//! confidence rules. A vision element is what a grounding model
//! reports for one piece of on-screen text or control: its text, a
//! guessed role, its pixel bounds, and a confidence score.

use serde::{Deserialize, Serialize};

/// Pixel rectangle for a vision element.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VisionBounds {
    /// Left edge in screen pixels.
    pub x: i64,
    /// Top edge in screen pixels.
    pub y: i64,
    /// Width in pixels.
    pub width: i64,
    /// Height in pixels.
    pub height: i64,
}

impl VisionBounds {
    /// Centre point, for a coordinate click when no tree element
    /// backs the vision element.
    pub fn centre(&self) -> (i64, i64) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    /// Whether this rectangle overlaps `other` at all.
    pub fn overlaps(&self, other: &VisionBounds) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

/// One element reported by a grounding model.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisionElement {
    /// On-screen text (OCR text or the fixture label).
    pub text: String,
    /// Guessed role, e.g. `button`, `textField`, `checkBox`.
    /// A guess, never a platform-reported role.
    #[serde(default = "default_role")]
    pub role: String,
    /// Pixel bounds on screen.
    #[serde(default)]
    pub bounds: VisionBounds,
    /// Grounding confidence, 0.0–1.0.
    #[serde(default)]
    pub confidence: f64,
    /// Semantic region the element belongs to, when known
    /// (dialog / toolbar / form name). Used for grouping.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// Which adapter produced this element (`fixture`, `tesseract`,
    /// or a plugged-in model name). Never hidden from the caller.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

fn default_role() -> String {
    "button".to_string()
}

impl VisionElement {
    /// Identity predicate for vision elements: text + guessed role.
    /// Bounds are geometry, never identity — but a second element
    /// with the same text and role is a twin, however far apart.
    pub fn matches_identity(&self, other: &VisionElement) -> bool {
        self.text == other.text && self.role == other.role
    }
}

/// Configuration for vision actions.
#[derive(Clone, Debug)]
pub struct VisionConfig {
    /// Minimum confidence for a vision action (default 0.7).
    pub min_confidence: f64,
    /// Confidence below which a vision action needs `--headed`.
    pub headed_threshold: f64,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            min_confidence: crate::DEFAULT_MIN_CONFIDENCE,
            headed_threshold: crate::HEADED_CONFIDENCE_THRESHOLD,
        }
    }
}

impl VisionConfig {
    /// From the environment: `LUNA_DESKTOP_VISION_MIN_CONFIDENCE`
    /// overrides the default; an unparsable value is ignored and
    /// the default is used (never a silent zero).
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Ok(raw) = std::env::var("LUNA_DESKTOP_VISION_MIN_CONFIDENCE")
            && let Ok(value) = raw.parse::<f64>()
            && (0.0..=1.0).contains(&value)
        {
            config.min_confidence = value;
        }
        config
    }

    /// Whether this confidence may be acted on at all.
    pub fn confidence_ok(&self, confidence: f64) -> bool {
        confidence >= self.min_confidence
    }

    /// Whether a vision action at this confidence needs `--headed`
    /// confirmation (confidence below the headed threshold).
    pub fn needs_headed(&self, confidence: f64) -> bool {
        confidence < self.headed_threshold
    }
}

/// A grounding model: screenshot bytes in, labelled elements out.
/// The screenshot is never uploaded by any adapter in this crate;
/// a future API-backed adapter must be opted into explicitly by
/// the caller that installs it.
pub trait Grounding {
    /// Name of this adapter (`fixture`, `tesseract`, …).
    fn name(&self) -> &'static str;
    /// Ground a screenshot (PNG bytes). The fixture adapter ignores
    /// the bytes and returns its labelled elements; the tesseract
    /// adapter runs OCR on them.
    fn ground(&self, image_png: &[u8]) -> Result<Vec<VisionElement>, String>;
}

/// Count how many grounded elements match `target`'s identity.
pub fn count_vision_matches(elements: &[VisionElement], target: &VisionElement) -> usize {
    elements
        .iter()
        .filter(|el| el.matches_identity(target))
        .count()
}

/// Capture proof for a vision element: `Unique` (exactly one
/// match), `Twins` (two or more identical labels), or `Unproven`
/// (no match — the element was not re-found).
pub fn capture_proof(elements: &[VisionElement], target: &VisionElement) -> &'static str {
    match count_vision_matches(elements, target) {
        1 => "Unique",
        0 => "Unproven",
        _ => "Twins",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_rules() {
        let config = VisionConfig::default();
        assert_eq!(config.min_confidence, 0.7);
        assert!(config.confidence_ok(0.7));
        assert!(!config.confidence_ok(0.69));
        assert!(config.needs_headed(0.8));
        assert!(!config.needs_headed(0.95));
    }

    #[test]
    fn twins_are_detected_by_text_and_role() {
        let a = VisionElement {
            text: "OK".to_string(),
            role: "button".to_string(),
            bounds: VisionBounds {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            confidence: 0.9,
            region: String::new(),
            source: "fixture".to_string(),
        };
        let mut b = a.clone();
        b.bounds.x = 500;
        assert_eq!(capture_proof(&[a.clone(), b], &a), "Twins");
        assert_eq!(capture_proof(std::slice::from_ref(&a), &a), "Unique");
        assert_eq!(capture_proof(&[], &a), "Unproven");
    }
}
