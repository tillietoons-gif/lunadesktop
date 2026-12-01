//! Action fragment: 7 methods. Every method defaults to
//! `PLATFORM_NOT_SUPPORTED`.

use super::observation::not_supported;
use crate::error::LunaError;
use crate::refs::SavedRef;

/// Semantic actions on a resolved element (7 methods).
pub trait ActionOps {
    /// Click an element.
    fn click_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("click_element"))
    }

    /// Double-click an element.
    fn double_click_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("double_click_element"))
    }

    /// Triple-click an element.
    fn triple_click_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("triple_click_element"))
    }

    /// Right-click an element.
    fn right_click_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("right_click_element"))
    }

    /// Type text into an element.
    fn type_text(&self, _saved: &SavedRef, _text: &str) -> Result<(), LunaError> {
        Err(not_supported("type_text"))
    }

    /// Set an element's value.
    fn set_value(&self, _saved: &SavedRef, _value: &str) -> Result<(), LunaError> {
        Err(not_supported("set_value"))
    }

    /// Clear an element's value.
    fn clear_value(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Err(not_supported("clear_value"))
    }
}
