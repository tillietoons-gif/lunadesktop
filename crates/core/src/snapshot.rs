//! Snapshot tree types: elements, windows, snapshots.
//!
//! A snapshot is one complete whole-window read of an app's
//! accessibility tree. Only addressable elements (interactive role, or
//! an element advertising a primary action) get refs.

use serde::{Deserialize, Serialize};

/// Pixel rectangle. Geometry is never used as identity.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    /// Left edge.
    pub x: i64,
    /// Top edge.
    pub y: i64,
    /// Width.
    pub width: i64,
    /// Height.
    pub height: i64,
}

/// One element of an accessibility tree.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Element {
    /// Ref number within its snapshot (`e<N>`), assigned at capture.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Accessibility role, e.g. `button`, `textField`, `checkBox`.
    pub role: String,
    /// Accessible name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Accessible description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Current value (text fields, etc.).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// Whether the element is checked (checkboxes, toggles).
    #[serde(default)]
    pub checked: bool,
    /// Whether the element is expanded (disclosure, tree item).
    #[serde(default)]
    pub expanded: bool,
    /// Whether the element has keyboard focus.
    #[serde(default)]
    pub focused: bool,
    /// Whether the element was activated by a click (mock-verifiable).
    #[serde(default)]
    pub activated: bool,
    /// Whether the element is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Whether the element is visible.
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Bounds on screen.
    #[serde(default)]
    pub bounds: Bounds,
    /// Actions the element advertises (e.g. `press`, `setValue`).
    #[serde(default)]
    pub actions: Vec<String>,
    /// Child elements.
    #[serde(default)]
    pub children: Vec<Element>,
}

fn default_true() -> bool {
    true
}

impl Element {
    /// Whether this element is addressable: interactive role, or it
    /// advertises a primary action.
    pub fn is_addressable(&self) -> bool {
        const INTERACTIVE: [&str; 14] = [
            "button",
            "textField",
            "checkBox",
            "radioButton",
            "comboBox",
            "slider",
            "link",
            "menuItem",
            "tab",
            "switch",
            "textArea",
            "listItem",
            "treeItem",
            "disclosureTriangle",
        ];
        INTERACTIVE.contains(&self.role.as_str())
            || self
                .actions
                .iter()
                .any(|a| a == "press" || a == "activate" || a == "setValue")
    }

    /// Stable identity predicate fields: role, name, description, value.
    pub fn identity(&self) -> (String, String, String, String) {
        (
            self.role.clone(),
            self.name.clone(),
            self.description.clone(),
            self.value.clone(),
        )
    }

    /// Does this element match the recorded identity predicate?
    /// The predicate is the stable identity: role, name, description.
    /// `value` is recorded at capture for reporting, but it is mutable
    /// (typing / set-value change it), so it is never identity —
    /// otherwise no stateful action could ever be verified.
    pub fn matches_identity(&self, other: &Element) -> bool {
        self.role == other.role && self.name == other.name && self.description == other.description
    }

    /// Count elements in this subtree whose full identity predicate
    /// matches `target`, to a depth of 50.
    pub fn count_matches(&self, target: &Element, depth: usize) -> usize {
        if depth == 0 {
            return 0;
        }
        let mut count = usize::from(self.matches_identity(target));
        for child in &self.children {
            count += child.count_matches(target, depth - 1);
        }
        count
    }

    /// Find the first element in this subtree matching a predicate.
    pub fn find_first(&self, pred: &dyn Fn(&Element) -> bool, depth: usize) -> Option<Element> {
        if depth == 0 {
            return None;
        }
        if pred(self) {
            return Some(self.clone());
        }
        for child in &self.children {
            if let Some(found) = child.find_first(pred, depth - 1) {
                return Some(found);
            }
        }
        None
    }

    /// Collect every element in this subtree (depth-capped at 50).
    pub fn flatten(&self, depth: usize, out: &mut Vec<Element>) {
        if depth == 0 {
            return;
        }
        out.push(self.clone());
        for child in &self.children {
            child.flatten(depth - 1, out);
        }
    }

    /// Simple hash of the bounds, for ref records (never identity).
    pub fn bounds_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for v in [
            self.bounds.x,
            self.bounds.y,
            self.bounds.width,
            self.bounds.height,
        ] {
            h ^= v as u64;
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        h
    }
}

/// One window in a snapshot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Window {
    /// Window id, as reported by the platform.
    pub id: String,
    /// Window title.
    #[serde(default)]
    pub title: String,
    /// Owning app name.
    #[serde(default)]
    pub app: String,
    /// Owning process id.
    #[serde(default)]
    pub pid: u32,
    /// Root element of the window tree.
    #[serde(default)]
    pub root: Element,
    /// Bounds of the window.
    #[serde(default)]
    pub bounds: Bounds,
}

/// A complete snapshot of one app (or window).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    /// Snapshot id, `s` + base36 hash.
    pub snapshot_id: String,
    /// App the snapshot was taken of.
    #[serde(default)]
    pub app: String,
    /// Whether the read completed fully.
    pub complete: bool,
    /// Whether the tree was truncated (depth / size cap hit).
    #[serde(default)]
    pub truncated: bool,
    /// Windows captured.
    #[serde(default)]
    pub windows: Vec<Window>,
    /// Epoch millis at capture.
    pub captured_at_ms: u64,
}

impl Snapshot {
    /// All elements across all windows, depth-capped at 50.
    pub fn all_elements(&self) -> Vec<Element> {
        let mut out = Vec::new();
        for window in &self.windows {
            window.root.flatten(50, &mut out);
        }
        out
    }

    /// The first window, if any.
    pub fn first_window(&self) -> Option<&Window> {
        self.windows.first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addressable_roles() {
        let mut el = Element {
            role: "button".to_string(),
            ..Default::default()
        };
        assert!(el.is_addressable());
        el.role = "staticText".to_string();
        assert!(!el.is_addressable());
        el.actions = vec!["press".to_string()];
        assert!(el.is_addressable());
    }

    #[test]
    fn count_matches_twins() {
        let child = Element {
            role: "button".to_string(),
            name: "OK".to_string(),
            ..Default::default()
        };
        let root = Element {
            role: "window".to_string(),
            children: vec![child.clone(), child.clone()],
            ..Default::default()
        };
        assert_eq!(root.count_matches(&child, 50), 2);
    }
}
