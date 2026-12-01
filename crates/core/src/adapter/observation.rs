//! Observation fragment: 30 methods. Every method defaults to
//! `PLATFORM_NOT_SUPPORTED` so an adapter implements only what it
//! truly supports and fails closed on the rest.

use serde_json::Value;

use crate::error::LunaError;
use crate::refs::SavedRef;
use crate::snapshot::{Element, Snapshot, Window};

/// Observation operations (30 methods).
pub trait ObservationOps {
    /// Observe the full tree of an app (or the frontmost app).
    fn observe_tree(&self, _app: Option<&str>) -> Result<Snapshot, LunaError> {
        Err(not_supported("observe_tree"))
    }

    /// Observe one window by id.
    fn observe_window(&self, _window_id: &str) -> Result<Snapshot, LunaError> {
        Err(not_supported("observe_window"))
    }

    /// Get the cached tree for an app.
    fn get_tree(&self, _app: &str) -> Result<Snapshot, LunaError> {
        Err(not_supported("get_tree"))
    }

    /// List open windows.
    fn list_windows(&self) -> Result<Vec<Window>, LunaError> {
        Err(not_supported("list_windows"))
    }

    /// List running apps.
    fn list_apps(&self) -> Result<Vec<Value>, LunaError> {
        Err(not_supported("list_apps"))
    }

    /// List system surfaces (menus, dialogs, etc.).
    fn list_surfaces(&self) -> Result<Vec<Value>, LunaError> {
        Err(not_supported("list_surfaces"))
    }

    /// Find elements matching a query across windows.
    fn find_elements(&self, _query: &Value) -> Result<Vec<Element>, LunaError> {
        Err(not_supported("find_elements"))
    }

    /// Get one element by ref number in a snapshot.
    fn get_element(&self, _snapshot_id: &str, _number: u64) -> Result<Element, LunaError> {
        Err(not_supported("get_element"))
    }

    /// Read the live value of an element.
    fn get_live_value(&self, _saved: &SavedRef) -> Result<Value, LunaError> {
        Err(not_supported("get_live_value"))
    }

    /// Read the live state of an element.
    fn get_live_state(&self, _saved: &SavedRef) -> Result<Value, LunaError> {
        Err(not_supported("get_live_state"))
    }

    /// Read the actions an element advertises.
    fn get_live_actions(&self, _saved: &SavedRef) -> Result<Vec<String>, LunaError> {
        Err(not_supported("get_live_actions"))
    }

    /// Element at a screen point.
    fn get_element_at_point(&self, _x: i64, _y: i64) -> Result<Element, LunaError> {
        Err(not_supported("get_element_at_point"))
    }

    /// Hit-test a point against the tree.
    fn hit_test(&self, _x: i64, _y: i64) -> Result<Value, LunaError> {
        Err(not_supported("hit_test"))
    }

    /// Strictly resolve a saved ref against a fresh full read.
    fn resolve_element_strict(&self, _saved: &SavedRef) -> Result<Element, LunaError> {
        Err(not_supported("resolve_element_strict"))
    }

    /// Tree of one window.
    fn get_window_tree(&self, _window_id: &str) -> Result<Window, LunaError> {
        Err(not_supported("get_window_tree"))
    }

    /// Tree of one app.
    fn get_app_tree(&self, _app: &str) -> Result<Snapshot, LunaError> {
        Err(not_supported("get_app_tree"))
    }

    /// Snapshot one window (drill-down read).
    fn snapshot_window(&self, _window_id: &str) -> Result<Snapshot, LunaError> {
        Err(not_supported("snapshot_window"))
    }

    /// Currently focused element.
    fn get_focused_element(&self) -> Result<Element, LunaError> {
        Err(not_supported("get_focused_element"))
    }

    /// Currently focused window.
    fn get_focused_window(&self) -> Result<Window, LunaError> {
        Err(not_supported("get_focused_window"))
    }

    /// Frontmost / active app.
    fn get_active_app(&self) -> Result<Value, LunaError> {
        Err(not_supported("get_active_app"))
    }

    /// App inventory (running apps with pid and bundle info).
    fn query_app_inventory(&self) -> Result<Vec<Value>, LunaError> {
        Err(not_supported("query_app_inventory"))
    }

    /// Attributes of one element.
    fn get_element_attributes(&self, _saved: &SavedRef) -> Result<Value, LunaError> {
        Err(not_supported("get_element_attributes"))
    }

    /// Children of one element.
    fn get_element_children(&self, _saved: &SavedRef) -> Result<Vec<Element>, LunaError> {
        Err(not_supported("get_element_children"))
    }

    /// Parent of one element.
    fn get_element_parent(&self, _saved: &SavedRef) -> Result<Element, LunaError> {
        Err(not_supported("get_element_parent"))
    }

    /// Role of one element.
    fn get_element_role(&self, _saved: &SavedRef) -> Result<String, LunaError> {
        Err(not_supported("get_element_role"))
    }

    /// Bounds of one element.
    fn get_element_bounds(&self, _saved: &SavedRef) -> Result<Value, LunaError> {
        Err(not_supported("get_element_bounds"))
    }

    /// Title of the window owning an element.
    fn get_element_title(&self, _saved: &SavedRef) -> Result<String, LunaError> {
        Err(not_supported("get_element_title"))
    }

    /// Whether an element is visible.
    fn is_element_visible(&self, _saved: &SavedRef) -> Result<bool, LunaError> {
        Err(not_supported("is_element_visible"))
    }

    /// Whether an element is enabled.
    fn is_element_enabled(&self, _saved: &SavedRef) -> Result<bool, LunaError> {
        Err(not_supported("is_element_enabled"))
    }

    /// Count elements in a window tree.
    fn count_elements(&self, _window_id: &str) -> Result<usize, LunaError> {
        Err(not_supported("count_elements"))
    }
}

/// Fail-closed default error for an unimplemented adapter method.
pub fn not_supported(method: &str) -> LunaError {
    LunaError::platform_not_supported(format!(
        "{method} is not supported by this platform adapter"
    ))
}
