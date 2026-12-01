//! Skills compiled into the binary, matched to its version.
//! Text is written from scratch for Luna Desktop.

use crate::error::LunaError;

/// Skill names available via `skills get`.
pub const SKILL_NAMES: &[&str] = &["desktop", "platform", "macos", "windows", "linux", "ffi"];

/// Return the text of a skill, or an error for an unknown name.
pub fn get_skill(name: &str) -> Result<&'static str, LunaError> {
    match name {
        "desktop" => Ok(include_str!("../../../skills/desktop.md")),
        "platform" => Ok(include_str!("../../../skills/platform.md")),
        "macos" => Ok(include_str!("../../../skills/macos.md")),
        "windows" => Ok(include_str!("../../../skills/windows.md")),
        "linux" => Ok(include_str!("../../../skills/linux.md")),
        "ffi" => Ok(include_str!("../../../skills/ffi.md")),
        _ => Err(LunaError::invalid_args(format!(
            "unknown skill '{name}'; available: {}",
            SKILL_NAMES.join(", ")
        ))),
    }
}

/// Search skill texts for a term; returns matching skill names.
pub fn search_skills(term: &str) -> Vec<&'static str> {
    let needle = term.to_lowercase();
    SKILL_NAMES
        .iter()
        .copied()
        .filter(|name| {
            get_skill(name)
                .map(|text| text.to_lowercase().contains(&needle))
                .unwrap_or(false)
                || name.contains(&needle)
        })
        .collect()
}
