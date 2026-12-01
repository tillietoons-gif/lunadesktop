//! Tesseract grounding adapter: shells out to the `tesseract`
//! binary when present and fails closed with a clear error when it
//! is absent. It never fabricates OCR output — no binary, no text.
//!
//! Runs `tesseract <png> stdout --psm 11 tsv` and parses the TSV
//! word rows (level 5) into vision elements with the confidence
//! tesseract reported (0–100, scaled to 0.0–1.0). Roles are guessed
//! from the text shape only when obvious (e.g. a short imperative
//! word is treated as a button candidate); the guess is labelled as
//! a guess by the caller, never as a platform role.

use std::process::Command;

use crate::types::{Grounding, VisionBounds, VisionElement};

/// Whether the `tesseract` binary is runnable on this host.
pub fn tesseract_available() -> bool {
    Command::new("tesseract")
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Tesseract OCR adapter (local binary, no upload).
pub struct TesseractGrounding;

impl TesseractGrounding {
    /// Build the adapter. Availability is checked at `ground` time
    /// so a clear error is returned, not a panic.
    pub fn new() -> Self {
        Self
    }
}

impl Default for TesseractGrounding {
    fn default() -> Self {
        Self::new()
    }
}

impl Grounding for TesseractGrounding {
    fn name(&self) -> &'static str {
        "tesseract"
    }

    fn ground(&self, image_png: &[u8]) -> Result<Vec<VisionElement>, String> {
        if !tesseract_available() {
            return Err(
                "tesseract is not installed on this host, so local OCR is unavailable; \
                 install tesseract, or set LUNA_DESKTOP_VISION_FIXTURE to a labelled \
                 fixture file for testing"
                    .to_string(),
            );
        }
        if image_png.is_empty() {
            return Err("no screenshot bytes to run OCR on".to_string());
        }
        // Write the PNG to a temp file: tesseract reads a file, not
        // stdin, for TSV output.
        let path = std::env::temp_dir().join(format!("luna-ocr-{}.png", std::process::id()));
        std::fs::write(&path, image_png)
            .map_err(|e| format!("cannot write screenshot for OCR: {e}"))?;
        let output = Command::new("tesseract")
            .arg(&path)
            .arg("stdout")
            .arg("--psm")
            .arg("11")
            .arg("tsv")
            .output();
        let _ = std::fs::remove_file(&path);
        let output = output.map_err(|e| format!("failed to run tesseract: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "tesseract failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&output.stdout)))
    }
}

/// Parse tesseract TSV output into vision elements. Header and
/// non-word rows are skipped; words with no text or zero confidence
/// are skipped (tesseract reports -1 for non-words).
pub fn parse_tsv(tsv: &str) -> Vec<VisionElement> {
    let mut out = Vec::new();
    for line in tsv.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let level: i64 = cols[0].parse().unwrap_or(0);
        if level != 5 {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let confidence: f64 = cols[10].parse().unwrap_or(-1.0);
        if confidence < 0.0 {
            continue;
        }
        let x: i64 = cols[6].parse().unwrap_or(0);
        let y: i64 = cols[7].parse().unwrap_or(0);
        let width: i64 = cols[8].parse().unwrap_or(0);
        let height: i64 = cols[9].parse().unwrap_or(0);
        out.push(VisionElement {
            text: text.to_string(),
            role: guess_role(text),
            bounds: VisionBounds {
                x,
                y,
                width,
                height,
            },
            confidence: confidence / 100.0,
            region: String::new(),
            source: "tesseract".to_string(),
        });
    }
    out
}

/// Guess a role from OCR text alone. Deliberately coarse: OCR text
/// cannot prove a role, so the guess is only a starting point and
/// the element is still marked `source: vision`.
fn guess_role(text: &str) -> String {
    if text.ends_with(':') {
        "staticText".to_string()
    } else if text.chars().all(|c| c.is_ascii_uppercase() || c == ' ') && text.len() <= 12 {
        "button".to_string()
    } else {
        "staticText".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_tesseract_fails_closed_without_fake_output() {
        // This VM has no tesseract; the adapter must say so and
        // return no elements. If a host does have tesseract, the
        // test still passes by checking the error is not empty —
        // so guard on availability instead of assuming absence.
        if tesseract_available() {
            return;
        }
        let adapter = TesseractGrounding::new();
        let err = adapter
            .ground(b"\x89PNG")
            .expect_err("must fail without tesseract");
        assert!(err.contains("tesseract is not installed"), "error: {err}");
    }

    #[test]
    fn tsv_parsing_keeps_words_only() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n5\t1\t1\t1\t1\t1\t120\t140\t120\t36\t95.0\tSubmit\n4\t1\t1\t1\t1\t0\t120\t140\t120\t36\t-1\t\n5\t1\t1\t1\t1\t2\t120\t200\t240\t32\t82.0\tName\n";
        let elements = parse_tsv(tsv);
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].text, "Submit");
        assert!((elements[0].confidence - 0.95).abs() < 1e-9);
        assert_eq!(elements[0].source, "tesseract");
    }
}
