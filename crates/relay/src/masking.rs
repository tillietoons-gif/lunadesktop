//! Password-field masking (R3): mask known password fields in the
//! stream where the accessibility tree identifies the field.
//!
//! The video itself is a picture of the screen — it cannot hide
//! what the screen shows. What masking does is overlay opaque
//! boxes on the viewer, over the bounds of every element the
//! latest snapshot identifies as a password field. The boxes ride
//! alongside the video as a `relay.mask` message (emitted by the
//! stream's sync thread whenever the set changes), and the viewer
//! draws them over the picture.
//!
//! A field counts as a password field when the tree says so:
//! role `passwordField`, or a text field / text area whose
//! accessible name or description contains "password"
//! (case-insensitive). Nothing is guessed from pixels, and nothing
//! is masked from the video itself.
//!
//! Honest limit: masking only works where the tree identifies the
//! field. On the real test desktop Luna's Linux adapter fails
//! closed with PERM_DENIED (no AT-SPI), so there is no snapshot
//! and no tree — `current_masks` then reports
//! `tree_available: false` with no boxes, and the viewer says so
//! instead of pretending the stream is masked. The mock adapter
//! and the fixture adapter are where masking is proven.

use luna_desktop_core::snapshot::{Bounds, Element, Snapshot};

/// One mask box: the bounds of a password field, in screen pixels.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct MaskBox {
    pub name: String,
    pub role: String,
    pub bounds: Bounds,
}

/// Whether an element is a password field, by the tree's own
/// description of it — never by guessing from pixels.
pub fn is_password_field(element: &Element) -> bool {
    if element.role == "passwordField" {
        return true;
    }
    if !matches!(element.role.as_str(), "textField" | "textArea") {
        return false;
    }
    element.name.to_ascii_lowercase().contains("password")
        || element
            .description
            .to_ascii_lowercase()
            .contains("password")
}

/// All password fields in a snapshot, walking the whole tree.
pub fn password_fields(snapshot: &Snapshot) -> Vec<MaskBox> {
    let mut boxes = Vec::new();
    for window in &snapshot.windows {
        collect_password_fields(&window.root, &mut boxes);
    }
    boxes
}

fn collect_password_fields(element: &Element, boxes: &mut Vec<MaskBox>) {
    if is_password_field(element) {
        boxes.push(MaskBox {
            name: element.name.clone(),
            role: element.role.clone(),
            bounds: element.bounds.clone(),
        });
    }
    for child in &element.children {
        collect_password_fields(child, boxes);
    }
}

/// Masks for the newest stored snapshot in this state root, plus
/// whether a tree exists at all. No snapshot means no tree was
/// ever read here — masking is unavailable, honestly, not empty
/// by accident.
pub fn current_masks(root: &std::path::Path) -> (Vec<MaskBox>, bool) {
    let ids = luna_desktop_core::state::list_snapshot_ids(root);
    let Some(newest) = ids.first() else {
        return (Vec::new(), false);
    };
    match luna_desktop_core::state::load_snapshot(root, newest) {
        Ok(snapshot) => (password_fields(&snapshot), true),
        Err(_) => (Vec::new(), false),
    }
}

/// The `relay.mask` message for a set of boxes.
pub fn mask_message(
    boxes: &[MaskBox],
    tree_available: bool,
    snapshot_id: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "type": "relay.mask",
        "tree_available": tree_available,
        "snapshot_id": snapshot_id,
        "boxes": boxes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_desktop_core::snapshot::Window;

    fn field(role: &str, name: &str, description: &str, x: i64, y: i64) -> Element {
        Element {
            role: role.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            bounds: Bounds {
                x,
                y,
                width: 200,
                height: 30,
            },
            ..Default::default()
        }
    }

    fn snapshot_with(elements: Vec<Element>) -> Snapshot {
        let mut root = Element {
            role: "group".to_string(),
            name: "Main".to_string(),
            ..Default::default()
        };
        root.children = elements;
        Snapshot {
            snapshot_id: "stest".to_string(),
            app: "FixtureApp".to_string(),
            complete: true,
            truncated: false,
            windows: vec![Window {
                id: "w-1".to_string(),
                title: "FixtureApp — Main".to_string(),
                app: "FixtureApp".to_string(),
                pid: 1,
                root,
                bounds: Bounds::default(),
            }],
            captured_at_ms: 0,
        }
    }

    #[test]
    fn password_role_and_password_named_fields_are_masked() {
        let snapshot = snapshot_with(vec![
            field("passwordField", "Password", "", 10, 20),
            field("textField", "Password", "", 10, 60),
            field("textField", "Username", "", 10, 100),
            field("textField", "Name", "your password here", 10, 140),
            field("button", "Password", "", 10, 180),
        ]);
        let boxes = password_fields(&snapshot);
        // passwordField, Password textField, description-mentions-
        // password textField. The Username field and the button
        // named Password are not password fields.
        assert_eq!(boxes.len(), 3);
        assert_eq!(boxes[0].bounds.x, 10);
        assert_eq!(boxes[0].bounds.y, 20);
        assert_eq!(boxes[1].bounds.y, 60);
        assert_eq!(boxes[2].bounds.y, 140);
    }

    #[test]
    fn nested_password_fields_are_found() {
        let mut parent = field("textField", "Name", "", 0, 0);
        parent.children = vec![field("passwordField", "PIN", "", 5, 5)];
        let snapshot = snapshot_with(vec![parent]);
        assert_eq!(password_fields(&snapshot).len(), 1);
    }

    #[test]
    fn no_snapshot_means_no_tree_not_empty_masks() {
        let root = std::env::temp_dir().join(format!("luna-mask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (boxes, available) = current_masks(&root);
        assert!(boxes.is_empty());
        assert!(
            !available,
            "no snapshot must report the tree as unavailable"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
