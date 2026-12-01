//! Mock adapter: an in-memory fake app (FixtureApp) loaded from
//! `fixtures/fixture-app.json`, so observe-act-verify can be tested
//! without a desktop. Used when `LUNA_DESKTOP_MOCK=1` is set.
//!
//! State changes are real inside the mock: clicking the Submit button
//! sets `activated`, typing sets the text field value, toggling flips
//! the checkbox — so the postcondition readback can verify delivery.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::adapter::{ActionOps, InputOps, ObservationOps, SystemOps};
use crate::error::LunaError;
use crate::refs::SavedRef;
use crate::snapshot::{Element, Snapshot, Window};

/// Load the persisted mock clipboard for a state root, if any.
fn load_clipboard(root: &std::path::Path) -> String {
    std::fs::read_to_string(root.join("mock-clipboard.txt")).unwrap_or_default()
}

/// Raw fixture JSON, compiled into the binary.
pub const FIXTURE_JSON: &str = include_str!("../../../fixtures/fixture-app.json");
/// Two-window fixture JSON, compiled into the binary (used for
/// cross-window search: `LUNA_DESKTOP_MOCK_EXTRA_WINDOW=1`).
pub const FIXTURE_TWO_WINDOWS_JSON: &str =
    include_str!("../../../fixtures/fixture-app-two-windows.json");

/// Fixture JSON for this invocation: `LUNA_DESKTOP_MOCK_FIXTURE`
/// names a fixture-app file to load instead (e.g. the no-tree
/// fixture), `LUNA_DESKTOP_MOCK_EXTRA_WINDOW=1` loads the
/// two-window fixture; otherwise the compiled-in default.
pub fn fixture_json_for_env() -> String {
    if let Ok(path) = std::env::var("LUNA_DESKTOP_MOCK_FIXTURE")
        && !path.trim().is_empty()
        && let Ok(text) = std::fs::read_to_string(&path)
    {
        return text;
    }
    if std::env::var("LUNA_DESKTOP_MOCK_EXTRA_WINDOW")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        return FIXTURE_TWO_WINDOWS_JSON.to_string();
    }
    FIXTURE_JSON.to_string()
}

/// In-memory mock adapter.
pub struct MockAdapter {
    /// Current tree, mutable so actions change it.
    tree: Mutex<Snapshot>,
    /// Clipboard text.
    clipboard: Mutex<String>,
    /// Notifications.
    notifications: Mutex<Vec<Value>>,
    /// Where the tree is persisted (state root), if any.
    persist_path: Option<std::path::PathBuf>,
}

impl MockAdapter {
    /// Build a mock adapter from the fixture tree.
    pub fn new() -> Self {
        Self::from_snapshot(fixture_to_snapshot(
            &serde_json::from_str(&fixture_json_for_env()).unwrap_or_else(|_| json!({})),
        ))
    }

    /// Build a mock adapter whose tree persists under a state root,
    /// so state survives across CLI invocations (one process each).
    pub fn new_with_root(root: &std::path::Path) -> Self {
        let path = root.join("mock-tree.json");
        if let Ok(bytes) = std::fs::read(&path)
            && let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&bytes)
        {
            let mut adapter = Self::from_snapshot(snapshot);
            adapter.persist_path = Some(path);
            adapter.clipboard = Mutex::new(load_clipboard(root));
            return adapter;
        }
        let mut adapter = Self::new();
        adapter.persist_path = Some(path);
        adapter.clipboard = Mutex::new(load_clipboard(root));
        adapter
    }

    fn from_snapshot(snapshot: Snapshot) -> Self {
        Self {
            tree: Mutex::new(snapshot),
            clipboard: Mutex::new(String::new()),
            notifications: Mutex::new(vec![json!({
                "id": "n1", "app": "FixtureApp", "title": "Welcome",
                "body": "FixtureApp started."
            })]),
            persist_path: None,
        }
    }

    /// Persist the current tree, if a persist path is configured.
    fn persist(&self) {
        if let Some(path) = &self.persist_path {
            let tree = self
                .tree
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone();
            // Secrets never reach disk: the persisted tree is
            // redacted (standard mode), so a secret typed into a
            // field is stored as [REDACTED]. In-memory verification
            // still sees the real value; a later process re-reads
            // the redacted one, which is the honest trade-off.
            let value = serde_json::to_value(&tree).unwrap_or(serde_json::Value::Null);
            let redacted = luna_desktop_policy::redact::redact_json(
                &value,
                luna_desktop_policy::redact::RedactionMode::Standard,
            );
            if let Ok(bytes) = serde_json::to_vec_pretty(&redacted) {
                let _ = crate::state::write_atomic(path, &bytes);
            }
        }
    }

    /// Persist the clipboard under the state root, if one is
    /// configured (Phase 3: clipboard state survives across
    /// one-shot CLI processes, like the tree does).
    fn persist_clipboard(&self) {
        if let Some(path) = &self.persist_path
            && let Some(root) = path.parent()
        {
            let text = self
                .clipboard
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            // A secret clipboard is never written to disk raw.
            let text = if luna_desktop_policy::redact::looks_like_secret(&text) {
                "[REDACTED]".to_string()
            } else {
                text
            };
            let _ = crate::state::write_atomic(&root.join("mock-clipboard.txt"), text.as_bytes());
        }
    }

    /// Replace the whole tree (test hook: lets a task-loop test
    /// change the UI mid-task to exercise stale-ref recovery).
    pub fn replace_tree(&self, snapshot: Snapshot) {
        *self
            .tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = snapshot;
        self.persist();
    }

    /// Remove the first element with this name from the tree.
    /// Returns whether anything was removed.
    pub fn remove_element_by_name(&self, name: &str) -> bool {
        let mut tree = self
            .tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut removed = false;
        for window in &mut tree.windows {
            removed |= remove_in(&mut window.root, name);
        }
        drop(tree);
        if removed {
            self.persist();
        }
        removed
    }

    /// Change every window's owning pid (test hook: simulates an
    /// app restart mid-task — old refs go stale on pid mismatch
    /// while element identity is unchanged, so re-resolution by
    /// identity must recover).
    pub fn set_window_pid(&self, pid: u32) {
        let mut tree = self
            .tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for window in &mut tree.windows {
            window.pid = pid;
        }
        drop(tree);
        self.persist();
    }

    /// Current snapshot (fresh ids are assigned by the dispatcher).
    pub fn current_snapshot(&self) -> Snapshot {
        self.tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Mutate the element matching a saved ref, returning whether it
    /// was found.
    fn mutate(&self, saved: &SavedRef, f: &dyn Fn(&mut Element)) -> bool {
        let mut tree = self
            .tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut found = false;
        for window in &mut tree.windows {
            mutate_in(&mut window.root, saved, f, &mut found);
        }
        drop(tree);
        if found {
            self.persist();
        }
        found
    }

    /// Find the live element matching a saved ref.
    fn find_live(&self, saved: &SavedRef) -> Option<Element> {
        let tree = self
            .tree
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for window in &tree.windows {
            if let Some(el) = window
                .root
                .find_first(&|el| el.matches_identity(&saved.identity), 50)
            {
                return Some(el);
            }
        }
        None
    }
}

fn mutate_in(el: &mut Element, saved: &SavedRef, f: &dyn Fn(&mut Element), found: &mut bool) {
    if *found {
        return;
    }
    if el.matches_identity(&saved.identity) {
        f(el);
        *found = true;
        return;
    }
    for child in &mut el.children {
        mutate_in(child, saved, f, found);
    }
}

/// Remove the first child (recursively) whose name matches.
/// The root itself is never removed.
fn remove_in(el: &mut Element, name: &str) -> bool {
    if let Some(pos) = el.children.iter().position(|c| c.name == name) {
        el.children.remove(pos);
        return true;
    }
    for child in &mut el.children {
        if remove_in(child, name) {
            return true;
        }
    }
    false
}

/// Convert the fixture JSON into a `Snapshot` (ids assigned later).
pub fn fixture_to_snapshot(fixture: &Value) -> Snapshot {
    let app = fixture
        .get("app")
        .and_then(|v| v.as_str())
        .unwrap_or("FixtureApp")
        .to_string();
    let mut windows = Vec::new();
    if let Some(list) = fixture.get("windows").and_then(|v| v.as_array()) {
        for item in list {
            let window: Window = serde_json::from_value(item.clone()).unwrap_or_default();
            windows.push(window);
        }
    }
    Snapshot {
        snapshot_id: String::new(),
        app,
        complete: true,
        truncated: false,
        windows,
        captured_at_ms: 0,
    }
}

/// Assign ref numbers (`e<N>`) to addressable elements, in tree order.
pub fn assign_refs(snapshot: &mut Snapshot) -> HashMap<u64, Element> {
    let mut map = HashMap::new();
    let mut counter: u64 = 0;
    for window in &mut snapshot.windows {
        assign_in(&mut window.root, &mut counter, &mut map);
    }
    map
}

fn assign_in(el: &mut Element, counter: &mut u64, map: &mut HashMap<u64, Element>) {
    if el.is_addressable() {
        *counter += 1;
        el.id = format!("e{counter}");
        map.insert(*counter, el.clone());
    }
    for child in &mut el.children {
        assign_in(child, counter, map);
    }
}

/// A 1x1 transparent PNG, used as the mock screenshot.
pub const MOCK_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=";

impl Default for MockAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ObservationOps for MockAdapter {
    fn observe_tree(&self, app: Option<&str>) -> Result<Snapshot, LunaError> {
        let snap = self.current_snapshot();
        if let Some(want) = app
            && want != snap.app
        {
            return Err(LunaError::new(
                crate::error::ErrorCode::AppNotFound,
                format!("no running app named '{want}' (mock knows only FixtureApp)"),
                crate::error::Disposition::not_delivered_unsafe(),
            ));
        }
        Ok(snap)
    }

    fn observe_window(&self, window_id: &str) -> Result<Snapshot, LunaError> {
        let mut snap = self.current_snapshot();
        snap.windows.retain(|w| w.id == window_id);
        if snap.windows.is_empty() {
            return Err(LunaError::closed(
                crate::error::ErrorCode::WindowNotFound,
                format!("no window '{window_id}'"),
            ));
        }
        Ok(snap)
    }

    fn list_windows(&self) -> Result<Vec<Window>, LunaError> {
        Ok(self.current_snapshot().windows)
    }

    fn list_apps(&self) -> Result<Vec<Value>, LunaError> {
        Ok(vec![
            json!({"name": "FixtureApp", "pid": 4242, "bundle": "dev.luna.fixture"}),
        ])
    }

    fn list_surfaces(&self) -> Result<Vec<Value>, LunaError> {
        Ok(vec![
            json!({"kind": "window", "id": "w-fixture-1", "title": "FixtureApp — Main"}),
        ])
    }

    fn find_elements(&self, query: &Value) -> Result<Vec<Element>, LunaError> {
        let text = query.get("text").and_then(|v| v.as_str()).unwrap_or("");
        let role = query.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let snap = self.current_snapshot();
        let all = snap.all_elements();
        let found: Vec<Element> = all
            .into_iter()
            .filter(|el| {
                (text.is_empty() || el.name.contains(text) || el.value.contains(text))
                    && (role.is_empty() || el.role == role)
            })
            .collect();
        Ok(found)
    }

    fn get_element(&self, _snapshot_id: &str, number: u64) -> Result<Element, LunaError> {
        let mut snap = self.current_snapshot();
        let map = assign_refs(&mut snap);
        map.get(&number).cloned().ok_or_else(|| {
            LunaError::closed(
                crate::error::ErrorCode::ElementNotFound,
                format!("no element e{number}"),
            )
        })
    }

    fn get_live_value(&self, saved: &SavedRef) -> Result<Value, LunaError> {
        self.find_live(saved)
            .map(|el| json!(el.value))
            .ok_or_else(|| LunaError::closed(crate::error::ErrorCode::StaleRef, "element is gone"))
    }

    fn get_live_state(&self, saved: &SavedRef) -> Result<Value, LunaError> {
        self.find_live(saved)
            .map(|el| {
                json!({"checked": el.checked, "expanded": el.expanded, "focused": el.focused, "activated": el.activated, "enabled": el.enabled, "visible": el.visible})
            })
            .ok_or_else(|| LunaError::closed(crate::error::ErrorCode::StaleRef, "element is gone"))
    }

    fn resolve_element_strict(&self, saved: &SavedRef) -> Result<Element, LunaError> {
        let snap = self.current_snapshot();
        crate::refs::resolve_or_error(saved, &snap)
    }

    fn get_focused_window(&self) -> Result<Window, LunaError> {
        self.current_snapshot()
            .windows
            .into_iter()
            .next()
            .ok_or_else(|| LunaError::closed(crate::error::ErrorCode::WindowNotFound, "no windows"))
    }

    fn get_active_app(&self) -> Result<Value, LunaError> {
        Ok(json!({"name": "FixtureApp", "pid": 4242}))
    }

    fn query_app_inventory(&self) -> Result<Vec<Value>, LunaError> {
        self.list_apps()
    }

    fn count_elements(&self, _window_id: &str) -> Result<usize, LunaError> {
        Ok(self.current_snapshot().all_elements().len())
    }
}

impl ActionOps for MockAdapter {
    fn click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.activated = true) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn double_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        self.click_element(saved)
    }

    fn triple_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        self.click_element(saved)
    }

    fn right_click_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        self.click_element(saved)
    }

    fn type_text(&self, saved: &SavedRef, text: &str) -> Result<(), LunaError> {
        let text = text.to_string();
        if self.mutate(saved, &|el| el.value.push_str(&text)) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn set_value(&self, saved: &SavedRef, value: &str) -> Result<(), LunaError> {
        let value = value.to_string();
        if self.mutate(saved, &|el| el.value = value.clone()) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn clear_value(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.value.clear()) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }
}

impl InputOps for MockAdapter {
    fn press_key(&self, _key: &str) -> Result<(), LunaError> {
        Ok(())
    }

    /// Mock held input: the daemon owns the held state; the mock
    /// adapter just accepts the down/up as a successful physical
    /// input (no real desktop exists here).
    fn key_down(&self, _key: &str) -> Result<(), LunaError> {
        Ok(())
    }

    /// Release a held key (mock: always succeeds).
    fn key_up(&self, _key: &str) -> Result<(), LunaError> {
        Ok(())
    }

    /// Hold a mouse button down (mock: always succeeds).
    fn mouse_down(&self, _button: &str) -> Result<(), LunaError> {
        Ok(())
    }

    /// Release a held mouse button (mock: always succeeds).
    fn mouse_up(&self, _button: &str) -> Result<(), LunaError> {
        Ok(())
    }

    fn mouse_move(&self, _x: i64, _y: i64) -> Result<(), LunaError> {
        Ok(())
    }

    fn mouse_click(&self, _x: i64, _y: i64, _button: &str) -> Result<(), LunaError> {
        Ok(())
    }

    fn mouse_wheel(&self, _dx: i64, _dy: i64) -> Result<(), LunaError> {
        Ok(())
    }
}

impl SystemOps for MockAdapter {
    fn get_status(&self) -> Result<Value, LunaError> {
        Ok(json!({
            "platform": "linux",
            "adapter": "mock",
            "accessibility": "mock",
            "dbus": "mock",
            "supported_surfaces": ["window"],
        }))
    }

    fn get_permissions(&self) -> Result<Value, LunaError> {
        Ok(
            json!({"accessibility": "granted (mock)", "screen_recording": "granted (mock)", "input_monitoring": "granted (mock)"}),
        )
    }

    fn launch_app(&self, app: &str, _args: &[String]) -> Result<Value, LunaError> {
        Ok(json!({"launched": app, "pid": 4242}))
    }

    fn close_app(&self, _app: &str) -> Result<(), LunaError> {
        Ok(())
    }

    fn focus_window(&self, _window_id: &str) -> Result<(), LunaError> {
        Ok(())
    }

    fn list_notifications(&self) -> Result<Vec<Value>, LunaError> {
        Ok(self
            .notifications
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone())
    }

    fn dismiss_notification(&self, id: &str) -> Result<(), LunaError> {
        let mut list = self.notifications.lock().unwrap_or_else(|p| p.into_inner());
        let before = list.len();
        list.retain(|n| n.get("id").and_then(|v| v.as_str()) != Some(id));
        if list.len() == before {
            return Err(LunaError::closed(
                crate::error::ErrorCode::NotificationNotFound,
                format!("no notification '{id}'"),
            ));
        }
        Ok(())
    }

    fn dismiss_all_notifications(&self) -> Result<(), LunaError> {
        self.notifications
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        Ok(())
    }

    fn notification_action(&self, id: &str, _action: &str) -> Result<(), LunaError> {
        let list = self.notifications.lock().unwrap_or_else(|p| p.into_inner());
        if list
            .iter()
            .any(|n| n.get("id").and_then(|v| v.as_str()) == Some(id))
        {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::NotificationNotFound,
                format!("no notification '{id}'"),
            ))
        }
    }

    fn clipboard_get(&self) -> Result<String, LunaError> {
        Ok(self
            .clipboard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone())
    }

    fn clipboard_set(&self, text: &str) -> Result<(), LunaError> {
        *self.clipboard.lock().unwrap_or_else(|p| p.into_inner()) = text.to_string();
        self.persist_clipboard();
        Ok(())
    }

    fn clipboard_clear(&self) -> Result<(), LunaError> {
        self.clipboard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.persist_clipboard();
        Ok(())
    }

    fn screenshot(&self) -> Result<Vec<u8>, LunaError> {
        Ok(vec![0x89, 0x50, 0x4e, 0x47])
    }

    fn list_displays(&self) -> Result<Vec<Value>, LunaError> {
        Ok(vec![
            json!({"id": "d1", "width": 1280, "height": 720, "primary": true}),
        ])
    }

    fn get_system_info(&self) -> Result<Value, LunaError> {
        Ok(json!({"os": "linux (mock)", "arch": std::env::consts::ARCH}))
    }

    fn hover_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        self.click_element(saved).map(|_| ()).or(Ok(()))
    }

    fn drag_element(&self, _saved: &SavedRef, _x: i64, _y: i64) -> Result<(), LunaError> {
        Ok(())
    }

    fn scroll_element(&self, _saved: &SavedRef, _dx: i64, _dy: i64) -> Result<(), LunaError> {
        Ok(())
    }

    fn scroll_to_element(&self, _saved: &SavedRef) -> Result<(), LunaError> {
        Ok(())
    }

    fn focus_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.focused = true) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn select_element(&self, saved: &SavedRef, value: &str) -> Result<(), LunaError> {
        self.set_value(saved, value)
    }

    fn toggle_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.checked = !el.checked) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn check_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.checked = true) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn uncheck_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.checked = false) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn expand_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.expanded = true) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn collapse_element(&self, saved: &SavedRef) -> Result<(), LunaError> {
        if self.mutate(saved, &|el| el.expanded = false) {
            Ok(())
        } else {
            Err(LunaError::closed(
                crate::error::ErrorCode::StaleRef,
                "element is gone",
            ))
        }
    }

    fn get_clipboard_formats(&self) -> Result<Vec<String>, LunaError> {
        Ok(vec!["text/plain".to_string()])
    }

    fn is_app_running(&self, app: &str) -> Result<bool, LunaError> {
        Ok(app == "FixtureApp")
    }
}
