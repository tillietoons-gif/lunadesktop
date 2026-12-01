//! Vision engine: screenshot grounding behind one pluggable
//! interface. Local OCR first; the default path never uploads a
//! screenshot. This crate is a leaf: it depends on no other Luna
//! crate, so core can use it without a dependency cycle.
//!
//! Adapters:
//! - [`fixture::FixtureGrounding`] — deterministic, labelled elements
//!   read from a fixture file. This is explicitly NOT OCR: it is a
//!   test/demo stand-in for a grounding model, and it says so.
//! - [`tesseract::TesseractGrounding`] — shells out to the `tesseract`
//!   binary when present and fails closed with a clear error when it
//!   is absent. It never fabricates OCR output.
//! - [`Grounding`] — the trait a real local or API grounding model
//!   plugs into later.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod fixture;
pub mod tesseract;
pub mod types;

pub use fixture::FixtureGrounding;
pub use tesseract::{TesseractGrounding, tesseract_available};
pub use types::{
    Grounding, VisionBounds, VisionConfig, VisionElement, capture_proof, count_vision_matches,
};

/// Default minimum confidence for a vision action (0.7).
pub const DEFAULT_MIN_CONFIDENCE: f64 = 0.7;
/// Confidence below which a vision action also needs `--headed`
/// confirmation (0.9). High-confidence vision actions may run
/// headless; anything less certain is a physical, headed action.
pub const HEADED_CONFIDENCE_THRESHOLD: f64 = 0.9;

/// Choose the grounding adapter for this invocation: the fixture
/// adapter when `LUNA_DESKTOP_VISION_FIXTURE` names a file, else
/// the tesseract adapter. Returns an error string when the fixture
/// path is set but unreadable, so the caller can fail closed.
pub fn grounding_for_env() -> Result<Box<dyn Grounding>, String> {
    if let Ok(path) = std::env::var("LUNA_DESKTOP_VISION_FIXTURE")
        && !path.trim().is_empty()
    {
        return Ok(Box::new(FixtureGrounding::new(path)));
    }
    Ok(Box::new(TesseractGrounding::new()))
}
