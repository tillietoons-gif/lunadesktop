//! Fixture grounding adapter: reads labelled vision elements from
//! a JSON file. This is explicitly NOT OCR and never pretends to be:
//! the file is a hand-written list of the elements a grounding model
//! would report for a screenshot, so vision refs, confidence
//! thresholds, and ambiguity can be tested on a headless VM with no
//! tesseract and no real desktop. The screenshot bytes are ignored.

use serde_json::Value;

use crate::types::{Grounding, VisionBounds, VisionElement};

/// Fixture file format:
/// `{"app": "FixtureApp", "elements": [{"text", "role", "x", "y",
/// "width", "height", "confidence", "region"}]}`. A top-level
/// `{"elements": [...]}` object is also accepted.
pub struct FixtureGrounding {
    /// Path of the fixture file, re-read on every `ground` call so
    /// a changed fixture is a changed screen (stale-ref tests rely
    /// on this).
    pub path: String,
}

impl FixtureGrounding {
    /// Build a fixture adapter for a file path.
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }

    /// Load and parse the fixture file.
    pub fn load(&self) -> Result<Vec<VisionElement>, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("cannot read vision fixture {}: {e}", self.path))?;
        parse_fixture(&text)
    }
}

/// Parse fixture JSON into vision elements.
pub fn parse_fixture(text: &str) -> Result<Vec<VisionElement>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("vision fixture is not valid JSON: {e}"))?;
    let elements = value
        .get("elements")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "vision fixture needs an \"elements\" array".to_string())?;
    let mut out = Vec::new();
    for item in elements {
        let text = item
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if text.is_empty() {
            continue;
        }
        out.push(VisionElement {
            text,
            role: item
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("button")
                .to_string(),
            bounds: VisionBounds {
                x: item.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                y: item.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                width: item.get("width").and_then(|v| v.as_i64()).unwrap_or(0),
                height: item.get("height").and_then(|v| v.as_i64()).unwrap_or(0),
            },
            confidence: item
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            region: item
                .get("region")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            source: "fixture".to_string(),
        });
    }
    Ok(out)
}

impl Grounding for FixtureGrounding {
    fn name(&self) -> &'static str {
        "fixture"
    }

    fn ground(&self, _image_png: &[u8]) -> Result<Vec<VisionElement>, String> {
        self.load()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_labelled_elements() {
        let elements = parse_fixture(
            r#"{"elements": [{"text": "Submit", "role": "button", "x": 1, "y": 2, "width": 3, "height": 4, "confidence": 0.9, "region": "Form"}]}"#,
        )
        .expect("parse");
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].text, "Submit");
        assert_eq!(elements[0].bounds.centre(), (2, 4));
        assert_eq!(elements[0].source, "fixture");
    }

    #[test]
    fn missing_file_fails_closed() {
        let adapter = FixtureGrounding::new("/nonexistent/vision-fixture.json");
        assert!(adapter.ground(&[]).is_err());
    }
}
