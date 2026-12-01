//! Smart snapshots (E5) and tree health (N9): snapshot diffs,
//! semantic grouping, cross-window search, token-budget filters,
//! and tree-health reporting that names the likely cause of a
//! broken or empty tree and suggests the vision fallback.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::snapshot::{Element, Snapshot, Window};

/// One element identity, for diffing: role + name + description +
/// window id. Value/checked/bounds are state, not identity.
fn element_key(window_id: &str, el: &Element) -> String {
    format!("{window_id}\0{}\0{}\0{}", el.role, el.name, el.description)
}

/// Whether two elements with the same identity have changed state
/// (value, checked, expanded, focused, activated, bounds).
fn state_changed(a: &Element, b: &Element) -> bool {
    a.value != b.value
        || a.checked != b.checked
        || a.expanded != b.expanded
        || a.focused != b.focused
        || a.activated != b.activated
        || a.bounds != b.bounds
}

/// Diff between two snapshots of the same app: added, removed, and
/// changed elements (by identity). Elements are reported with their
/// window, role, name, and (for changed) what changed.
pub fn diff_snapshots(old: &Snapshot, new: &Snapshot) -> Value {
    let mut old_map: BTreeMap<String, (String, Element)> = BTreeMap::new();
    for window in &old.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        for el in flat {
            old_map.insert(element_key(&window.id, &el), (window.title.clone(), el));
        }
    }
    let mut new_map: BTreeMap<String, (String, Element)> = BTreeMap::new();
    for window in &new.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        for el in flat {
            new_map.insert(element_key(&window.id, &el), (window.title.clone(), el));
        }
    }
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for (key, (title, el)) in &new_map {
        match old_map.get(key) {
            None => added.push(element_summary(title, el)),
            Some((_, old_el)) if state_changed(old_el, el) => {
                changed.push(changed_summary(title, old_el, el));
            }
            _ => {}
        }
    }
    for (key, (title, el)) in &old_map {
        if !new_map.contains_key(key) {
            removed.push(element_summary(title, el));
        }
    }
    json!({
        "added": added,
        "removed": removed,
        "changed": changed,
        "added_count": added.len(),
        "removed_count": removed.len(),
        "changed_count": changed.len(),
    })
}

fn element_summary(window_title: &str, el: &Element) -> Value {
    json!({
        "window": window_title,
        "role": el.role,
        "name": el.name,
        "id": el.id,
        "value": el.value,
        "checked": el.checked,
        "activated": el.activated,
    })
}

fn changed_summary(window_title: &str, old: &Element, new: &Element) -> Value {
    let mut changes = Vec::new();
    if old.value != new.value {
        changes.push(json!({"field": "value", "before": old.value, "after": new.value}));
    }
    if old.checked != new.checked {
        changes.push(json!({"field": "checked", "before": old.checked, "after": new.checked}));
    }
    if old.activated != new.activated {
        changes
            .push(json!({"field": "activated", "before": old.activated, "after": new.activated}));
    }
    if old.expanded != new.expanded {
        changes.push(json!({"field": "expanded", "before": old.expanded, "after": new.expanded}));
    }
    if old.focused != new.focused {
        changes.push(json!({"field": "focused", "before": old.focused, "after": new.focused}));
    }
    if old.bounds != new.bounds {
        changes.push(json!({"field": "bounds", "before": old.bounds, "after": new.bounds}));
    }
    json!({
        "window": window_title,
        "role": new.role,
        "name": new.name,
        "id": new.id,
        "changes": changes,
    })
}

/// Build a snapshot containing only the added + changed elements
/// of a diff, grouped under their windows. Removed elements cannot
/// appear in a new snapshot; they are in the diff only.
pub fn diff_snapshot(new: &Snapshot, diff: &Value) -> Snapshot {
    let mut wanted: Vec<(String, String, String)> = Vec::new();
    for item in diff
        .get("added")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .chain(
            diff.get("changed")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten(),
        )
    {
        let window = item
            .get("window")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let role = item
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        wanted.push((window, role, name));
    }
    let mut windows = Vec::new();
    for window in &new.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        let kept: Vec<Element> = flat
            .into_iter()
            .filter(|el| {
                wanted.iter().any(|(w, role, name)| {
                    *w == window.title && *role == el.role && *name == el.name
                })
            })
            .collect();
        if kept.is_empty() {
            continue;
        }
        let mut root = window.root.clone();
        root.children = kept;
        windows.push(Window {
            root,
            ..window.clone()
        });
    }
    Snapshot {
        windows,
        ..new.clone()
    }
}

/// Semantic groups for a snapshot: elements grouped by region,
/// dialog, toolbar, or form, so agents navigate meaning, not a
/// flat list. A group is named by the nearest grouping ancestor
/// (role `dialog`, `toolbar`, `form`, `group`, `tabGroup`,
/// `region`) or by the window itself. Each group lists its
/// addressable elements with their refs.
pub fn semantic_groups(snapshot: &Snapshot) -> Value {
    let mut groups: Vec<Value> = Vec::new();
    for window in &snapshot.windows {
        let mut map: BTreeMap<String, (String, Vec<Value>)> = BTreeMap::new();
        walk_groups(&window.root, &window.title, "window", &mut map);
        for (name, (kind, elements)) in map {
            groups.push(json!({
                "name": name,
                "kind": kind,
                "window": window.title,
                "window_id": window.id,
                "refs": elements.len(),
                "elements": elements,
            }));
        }
    }
    json!(groups)
}

const GROUP_ROLES: [&str; 6] = ["dialog", "toolbar", "form", "group", "tabGroup", "region"];

fn walk_groups(
    el: &Element,
    window_title: &str,
    current_group: &str,
    out: &mut BTreeMap<String, (String, Vec<Value>)>,
) {
    let mut group = current_group.to_string();
    let mut kind = if current_group == "window" {
        "window".to_string()
    } else {
        "region".to_string()
    };
    if GROUP_ROLES.contains(&el.role.as_str()) {
        group = if el.name.is_empty() {
            format!("{} ({})", el.role, window_title)
        } else {
            el.name.clone()
        };
        kind = el.role.clone();
    } else if el.role == "window" {
        group = if el.name.is_empty() {
            window_title.to_string()
        } else {
            el.name.clone()
        };
        kind = "window".to_string();
    }
    if el.is_addressable() && !el.id.is_empty() {
        let entry = out
            .entry(group.clone())
            .or_insert_with(|| (kind.clone(), Vec::new()));
        entry.1.push(json!({
            "ref": el.id,
            "role": el.role,
            "name": el.name,
        }));
    }
    for child in &el.children {
        walk_groups(child, window_title, &group, out);
    }
}

/// Tree-health report for one snapshot: per window, whether the
/// tree is usable, the likely cause when it is not, and the
/// suggested fallback. This is N9.
pub fn tree_health(snapshot: &Snapshot) -> Value {
    if snapshot.windows.is_empty() {
        return json!([{
            "app": snapshot.app,
            "window": null,
            "status": "no_tree",
            "cause": "no window was returned at all",
            "suggestion": "Use `snapshot --vision` for a vision fallback, or run headed if the app needs a visible window.",
        }]);
    }
    let mut out = Vec::new();
    for window in &snapshot.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        let addressable = flat.iter().filter(|el| el.is_addressable()).count();
        let total = flat.len();
        if total <= 1 {
            out.push(json!({
                "app": snapshot.app,
                "window": window.title,
                "window_id": window.id,
                "status": "empty_tree",
                "elements": total,
                "addressable": addressable,
                "cause": "the window returned an empty accessibility tree — likely custom-drawn controls, a canvas / game / WebGL UI, or a remote-desktop window",
                "suggestion": "Use `snapshot --vision` for a vision fallback; if the app is a remote window, the vision path is the only observation available.",
            }));
        } else if addressable == 0 {
            out.push(json!({
                "app": snapshot.app,
                "window": window.title,
                "window_id": window.id,
                "status": "broken_tree",
                "elements": total,
                "addressable": 0,
                "cause": "elements are present but none are addressable — likely custom controls with missing labels or roles",
                "suggestion": "Use `snapshot --vision` for a vision fallback, or run headed and use coordinate input.",
            }));
        } else {
            out.push(json!({
                "app": snapshot.app,
                "window": window.title,
                "window_id": window.id,
                "status": "ok",
                "elements": total,
                "addressable": addressable,
                "cause": null,
                "suggestion": null,
            }));
        }
    }
    json!(out)
}

/// Token-budget filters for a snapshot: `--depth`, `--region
/// x,y,w,h`, `--role`. Returns the filtered snapshot and whether
/// anything was dropped. A filtered snapshot is honestly reported
/// as `complete: false, truncated: true` by the caller.
pub fn apply_filters(
    snapshot: &Snapshot,
    depth: Option<usize>,
    region: Option<(i64, i64, i64, i64)>,
    role: Option<&str>,
) -> (Snapshot, bool) {
    if depth.is_none() && region.is_none() && role.is_none() {
        return (snapshot.clone(), false);
    }
    let mut truncated = false;
    let mut windows = Vec::new();
    for window in &snapshot.windows {
        let before = {
            let mut flat = Vec::new();
            window.root.flatten(50, &mut flat);
            flat.len()
        };
        let filtered = filter_element(&window.root, 0, depth, region, role, &mut truncated)
            .unwrap_or_else(|| {
                let mut root = window.root.clone();
                root.children = Vec::new();
                root
            });
        let after = {
            let mut flat = Vec::new();
            filtered.flatten(50, &mut flat);
            flat.len()
        };
        if after < before {
            truncated = true;
        }
        windows.push(Window {
            root: filtered,
            ..window.clone()
        });
    }
    (
        Snapshot {
            windows,
            ..snapshot.clone()
        },
        truncated,
    )
}

fn element_in_region(el: &Element, region: (i64, i64, i64, i64)) -> bool {
    let (rx, ry, rw, rh) = region;
    el.bounds.x < rx + rw
        && rx < el.bounds.x + el.bounds.width
        && el.bounds.y < ry + rh
        && ry < el.bounds.y + el.bounds.height
}

/// Keep an element if it matches the filters or has a descendant
/// that does; depth is measured from the window root (depth 0).
fn filter_element(
    el: &Element,
    depth: usize,
    max_depth: Option<usize>,
    region: Option<(i64, i64, i64, i64)>,
    role: Option<&str>,
    truncated: &mut bool,
) -> Option<Element> {
    let mut kept_children = Vec::new();
    if max_depth.map(|d| depth < d).unwrap_or(true) {
        for child in &el.children {
            match filter_element(child, depth + 1, max_depth, region, role, truncated) {
                Some(kept) => kept_children.push(kept),
                None => *truncated = true,
            }
        }
    } else if !el.children.is_empty() {
        *truncated = true;
    }
    let matches = role.map(|r| el.role == r).unwrap_or(true)
        && region.map(|reg| element_in_region(el, reg)).unwrap_or(true);
    // The window root is always kept as the container, even when
    // it does not match the role/region filter.
    if el.role == "window" || matches || !kept_children.is_empty() {
        let mut kept = el.clone();
        kept.children = kept_children;
        Some(kept)
    } else {
        *truncated = true;
        None
    }
}

/// Cross-window search over one snapshot: match by text (name or
/// value) and/or role across every window, with the identity proof
/// for each result (count of the full predicate in its window).
/// Returns JSON-ready results with window, app, ref, and proof.
pub fn search_snapshot(snapshot: &Snapshot, text: &str, role: &str) -> Value {
    let mut results = Vec::new();
    for window in &snapshot.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        for el in flat {
            if !text.is_empty() && !el.name.contains(text) && !el.value.contains(text) {
                continue;
            }
            if !role.is_empty() && el.role != role {
                continue;
            }
            let count = window.root.count_matches(&el, 50);
            let proof = match count {
                1 => "Unique",
                0 => "Unproven",
                _ => "Twins",
            };
            results.push(json!({
                "ref": if el.id.is_empty() { Value::Null } else { json!(format!("@{}:{}", snapshot.snapshot_id, el.id)) },
                "role": el.role,
                "name": el.name,
                "value": el.value,
                "window": window.title,
                "window_id": window.id,
                "app": window.app,
                "proof": proof,
                "matches": count,
                "bounds": el.bounds,
            }));
        }
    }
    let count = results.len();
    json!({"matches": results, "count": count, "complete": snapshot.complete})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Bounds;

    fn el(role: &str, name: &str, value: &str) -> Element {
        Element {
            role: role.to_string(),
            name: name.to_string(),
            value: value.to_string(),
            ..Default::default()
        }
    }

    fn snap_with(children: Vec<Element>) -> Snapshot {
        Snapshot {
            snapshot_id: "s1".to_string(),
            app: "A".to_string(),
            complete: true,
            truncated: false,
            windows: vec![Window {
                id: "w1".to_string(),
                title: "Main".to_string(),
                app: "A".to_string(),
                pid: 1,
                root: Element {
                    role: "window".to_string(),
                    name: "Main".to_string(),
                    children,
                    ..Default::default()
                },
                bounds: Bounds::default(),
            }],
            captured_at_ms: 0,
        }
    }

    #[test]
    fn diff_reports_only_changed() {
        let old = snap_with(vec![
            el("button", "Submit", ""),
            el("textField", "Name", ""),
        ]);
        let mut new = snap_with(vec![
            el("button", "Submit", ""),
            el("textField", "Name", "Tillie"),
        ]);
        new.windows[0].root.children[0].activated = true;
        let diff = diff_snapshots(&old, &new);
        assert_eq!(diff["added_count"], 0);
        assert_eq!(diff["removed_count"], 0);
        assert_eq!(diff["changed_count"], 2);
        // The diff snapshot holds only the changed elements.
        let only = diff_snapshot(&new, &diff);
        assert_eq!(only.windows[0].root.children.len(), 2);
    }

    #[test]
    fn diff_reports_added_and_removed() {
        let old = snap_with(vec![el("button", "Submit", "")]);
        let new = snap_with(vec![el("button", "Apply", "")]);
        let diff = diff_snapshots(&old, &new);
        assert_eq!(diff["added_count"], 1);
        assert_eq!(diff["removed_count"], 1);
    }

    #[test]
    fn grouping_by_window_and_dialog() {
        let dialog = Element {
            role: "dialog".to_string(),
            name: "Confirm".to_string(),
            children: vec![el("button", "OK", "")],
            ..Default::default()
        };
        let snap = snap_with(vec![el("button", "Submit", ""), dialog]);
        let mut snap = snap;
        crate::mock::assign_refs(&mut snap);
        let groups = semantic_groups(&snap);
        let groups = groups.as_array().expect("groups array");
        assert!(groups.len() >= 2, "groups: {groups:?}");
        assert!(groups.iter().any(|g| g["name"] == "Confirm"));
    }

    #[test]
    fn tree_health_empty_and_broken() {
        let empty = snap_with(vec![]);
        let health = tree_health(&empty);
        assert_eq!(health[0]["status"], "empty_tree");
        assert!(
            health[0]["suggestion"]
                .as_str()
                .unwrap_or("")
                .contains("snapshot --vision")
        );
        let broken = snap_with(vec![el("staticText", "Hello", "")]);
        let health = tree_health(&broken);
        assert_eq!(health[0]["status"], "broken_tree");
        let ok = snap_with(vec![el("button", "Submit", "")]);
        assert_eq!(tree_health(&ok)[0]["status"], "ok");
    }

    #[test]
    fn cross_window_search_finds_both_windows() {
        let mut snap = snap_with(vec![el("button", "Submit", "")]);
        snap.windows.push(Window {
            id: "w2".to_string(),
            title: "Settings".to_string(),
            app: "A".to_string(),
            pid: 1,
            root: Element {
                role: "window".to_string(),
                name: "Settings".to_string(),
                children: vec![el("button", "Apply", "")],
                ..Default::default()
            },
            bounds: Bounds::default(),
        });
        crate::mock::assign_refs(&mut snap);
        let found = search_snapshot(&snap, "Apply", "");
        assert_eq!(found["count"], 1);
        assert_eq!(found["matches"][0]["window"], "Settings");
        assert_eq!(found["matches"][0]["proof"], "Unique");
        let all = search_snapshot(&snap, "", "button");
        assert_eq!(all["count"], 2);
    }
}
