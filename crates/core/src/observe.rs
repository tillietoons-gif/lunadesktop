//! Observation commands: snapshot, find, get, is, screenshot,
//! plus the shared strict-ref resolver used by the action pipeline.

use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::error::{Disposition, ErrorCode, LunaError};
use crate::mock::{MOCK_PNG_BASE64, assign_refs};
use crate::refs::{CaptureProof, RefKind, SavedRef, capture_proof, parse_ref, resolve_or_error};
use crate::state::{self, RefMap};

pub(crate) fn cmd_snapshot(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    if args.has("vision") && args.flag("since").is_some() {
        return Err(LunaError::invalid_args(
            "snapshot --vision cannot be combined with --since (diffs are tree snapshots)",
        ));
    }
    if args.has("vision") {
        return cmd_vision_snapshot(ctx, args);
    }
    let app = args.flag("app").map(str::to_string);
    let mut snapshot = if let Some(root) = args.flag("root") {
        // A --root drill returns TIMEOUT instead of a partial tree.
        match ctx.adapter.observe_window(root) {
            Ok(snap) => snap,
            Err(err) if err.code == ErrorCode::WindowNotFound => {
                return Err(LunaError::timeout(format!(
                    "--root window '{root}' could not be read in full"
                )));
            }
            Err(err) => return Err(err),
        }
    } else {
        ctx.adapter.observe_tree(app.as_deref())?
    };
    let snapshot_id = crate::refs::new_snapshot_id();
    snapshot.snapshot_id = snapshot_id.clone();
    snapshot.captured_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    // Full snapshot first: refs are assigned on the full tree, and
    // the full snapshot is stored so a later `--since` can diff
    // against it element-by-element.
    let full = {
        let mut snap = snapshot.clone();
        let _ = assign_refs(&mut snap);
        snap
    };
    let _ = state::store_snapshot(&ctx.root, &full);
    // `--since`: return only what changed since that snapshot of
    // the same app, with the diff in the output.
    let mut diff_value = None;
    let mut output_snapshot = full.clone();
    if let Some(since_id) = args.flag("since") {
        let old = state::load_snapshot(&ctx.root, since_id)?;
        if old.app != snapshot.app {
            return Err(LunaError::invalid_args(format!(
                "--since {since_id} is a snapshot of '{}', not '{}'",
                old.app, snapshot.app
            ))
            .with_suggestion("Diffs only work between snapshots of the same app."));
        }
        let diff = crate::smart::diff_snapshots(&old, &full);
        output_snapshot = crate::smart::diff_snapshot(&full, &diff);
        diff_value = Some(json!({"since": since_id, "diff": diff}));
    }
    // Token budgets: --depth / --region / --role filters. A
    // filtered snapshot is honestly reported as incomplete.
    let (mut filtered, was_truncated) = apply_snapshot_filters(&output_snapshot, args)?;
    if was_truncated {
        filtered.complete = false;
        filtered.truncated = true;
    }
    let elements = assign_refs(&mut filtered);
    let mut refs = Vec::new();
    for (number, element) in &elements {
        let window = filtered.windows.first().cloned().unwrap_or_default();
        let proof = capture_proof(element, &window, filtered.complete);
        let mut stored = element.clone();
        if luna_desktop_policy::redact::looks_like_secret(&stored.value) {
            stored.value = luna_desktop_policy::redact::REDACTED.to_string();
        }
        let mut saved = SavedRef::from_element(&snapshot_id, *number, &stored, &window, proof);
        saved.app = filtered.app.clone();
        refs.push(saved);
    }
    let map = RefMap {
        snapshot_id: snapshot_id.clone(),
        refs,
    };
    state::store_refmap(&ctx.root, &map)?;
    let mut out = json!({
        "snapshot_id": snapshot_id,
        "app": filtered.app,
        "complete": filtered.complete,
        "truncated": filtered.truncated,
        "windows": filtered.windows,
        "refs": elements.len(),
        "groups": crate::smart::semantic_groups(&filtered),
        "tree_health": crate::smart::tree_health(&filtered),
    });
    if let Some(diff) = diff_value {
        out["since"] = diff["since"].clone();
        out["diff"] = diff["diff"].clone();
    }
    Ok(out)
}

/// Parse the token-budget flags (`--depth`, `--region x,y,w,h`,
/// `--role`) and apply them to a snapshot.
fn apply_snapshot_filters(
    snapshot: &crate::snapshot::Snapshot,
    args: &Args,
) -> Result<(crate::snapshot::Snapshot, bool), LunaError> {
    let depth = args.flag_int("depth").map(|d| d.max(0) as usize);
    let role = args.flag("role");
    let region = match args.flag("region") {
        Some(raw) => Some(parse_region(raw)?),
        None => None,
    };
    Ok(crate::smart::apply_filters(snapshot, depth, region, role))
}

/// Parse `--region x,y,w,h`.
fn parse_region(raw: &str) -> Result<(i64, i64, i64, i64), LunaError> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(LunaError::invalid_args(
            "--region needs x,y,width,height (e.g. --region 0,0,800,600)",
        ));
    }
    let nums: Vec<i64> = parts
        .iter()
        .map(|p| p.trim().parse())
        .collect::<Result<_, _>>()
        .map_err(|_| LunaError::invalid_args("--region values must be integers"))?;
    Ok((nums[0], nums[1], nums[2], nums[3]))
}

/// Vision snapshot: ground the screen and return vision refs
/// (`@<snapshot>:v<N>`, `source: vision`, with confidence) in the
/// same envelope as a tree snapshot. The tree windows are still
/// included for context; the refs are vision refs only.
fn cmd_vision_snapshot(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let app = args.flag("app").map(str::to_string);
    let mut snapshot = ctx.adapter.observe_tree(app.as_deref())?;
    let snapshot_id = crate::refs::new_snapshot_id();
    snapshot.snapshot_id = snapshot_id.clone();
    snapshot.captured_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let (elements, adapter_name) = crate::vision_ops::ground_elements(ctx)?;
    let window = snapshot.windows.first().cloned().unwrap_or_default();
    let saved = crate::vision_ops::vision_refs(&snapshot_id, &elements, &window);
    let map = RefMap {
        snapshot_id: snapshot_id.clone(),
        refs: saved.clone(),
    };
    state::store_refmap(&ctx.root, &map)?;
    let _ = state::store_snapshot(&ctx.root, &snapshot);
    // Vision grouping: by the region each grounded element
    // reported, falling back to the window.
    let mut groups: Vec<Value> = Vec::new();
    let mut by_region: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();
    for (element, saved_ref) in elements.iter().zip(saved.iter()) {
        let region = if element.region.is_empty() {
            window.title.clone()
        } else {
            element.region.clone()
        };
        by_region.entry(region).or_default().push(json!({
            "ref": saved_ref.render(),
            "role": element.role,
            "name": element.text,
            "confidence": element.confidence,
        }));
    }
    for (name, items) in by_region {
        let count = items.len();
        groups.push(json!({
            "name": name,
            "kind": "vision-region",
            "window": window.title,
            "window_id": window.id,
            "refs": count,
            "elements": items,
        }));
    }
    Ok(json!({
        "snapshot_id": snapshot_id,
        "app": snapshot.app,
        "complete": snapshot.complete,
        "truncated": snapshot.truncated,
        "windows": snapshot.windows,
        "refs": saved.len(),
        "source": "vision",
        "adapter": adapter_name,
        "vision_elements": crate::vision_ops::vision_elements_json(&snapshot_id, &elements, &saved),
        "groups": groups,
        "tree_health": crate::smart::tree_health(&snapshot),
    }))
}

pub(crate) fn cmd_find(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let text = args
        .flag("text")
        .or_else(|| args.flag("name"))
        .or_else(|| args.positional(0))
        .unwrap_or("");
    let role = args.flag("role").unwrap_or("");
    if args.has("vision") {
        return cmd_vision_find(ctx, args, text, role);
    }
    // Cross-window search: one call over every window of the app
    // (or every app when --app is omitted), with the identity proof
    // for every result. Refs are stored so a result can be acted on.
    let mut snapshot = ctx.adapter.observe_tree(args.flag("app"))?;
    let snapshot_id = crate::refs::new_snapshot_id();
    snapshot.snapshot_id = snapshot_id.clone();
    snapshot.captured_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let elements = assign_refs(&mut snapshot);
    let mut refs = Vec::new();
    for (number, element) in &elements {
        let window = snapshot.windows.first().cloned().unwrap_or_default();
        let proof = capture_proof(element, &window, snapshot.complete);
        let mut saved = SavedRef::from_element(&snapshot_id, *number, element, &window, proof);
        saved.app = snapshot.app.clone();
        refs.push(saved);
    }
    state::store_refmap(
        &ctx.root,
        &RefMap {
            snapshot_id: snapshot_id.clone(),
            refs,
        },
    )?;
    let _ = state::store_snapshot(&ctx.root, &snapshot);
    let mut found = crate::smart::search_snapshot(&snapshot, text, role);
    found["snapshot_id"] = json!(snapshot_id);
    Ok(found)
}

/// Vision find: ground the screen and search the grounded elements
/// by text and/or role, with a vision ref and proof per result.
fn cmd_vision_find(
    ctx: &Context<'_>,
    args: &Args,
    text: &str,
    role: &str,
) -> Result<Value, LunaError> {
    let _ = args;
    let mut snapshot = ctx.adapter.observe_tree(None)?;
    let snapshot_id = crate::refs::new_snapshot_id();
    snapshot.snapshot_id = snapshot_id.clone();
    let (elements, adapter_name) = crate::vision_ops::ground_elements(ctx)?;
    let window = snapshot.windows.first().cloned().unwrap_or_default();
    let saved = crate::vision_ops::vision_refs(&snapshot_id, &elements, &window);
    state::store_refmap(
        &ctx.root,
        &RefMap {
            snapshot_id: snapshot_id.clone(),
            refs: saved.clone(),
        },
    )?;
    let mut matches = Vec::new();
    for (element, saved_ref) in elements.iter().zip(saved.iter()) {
        if !text.is_empty() && !element.text.contains(text) {
            continue;
        }
        if !role.is_empty() && element.role != role {
            continue;
        }
        matches.push(json!({
            "ref": saved_ref.render(),
            "text": element.text,
            "role": element.role,
            "role_guess": element.role,
            "bounds": element.bounds,
            "confidence": element.confidence,
            "region": element.region,
            "source": "vision",
            "adapter": adapter_name,
            "window": window.title,
            "window_id": window.id,
            "app": snapshot.app,
            "proof": match saved_ref.proof {
                CaptureProof::Unique => "Unique",
                CaptureProof::Twins => "Twins",
                CaptureProof::Unproven => "Unproven",
            },
        }));
    }
    let count = matches.len();
    Ok(json!({
        "matches": matches,
        "count": count,
        "complete": snapshot.complete,
        "snapshot_id": snapshot_id,
        "source": "vision",
        "adapter": adapter_name,
    }))
}

pub(crate) fn cmd_get(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let (saved, element) = resolve_ref(ctx, args)?;
    let _ = saved;
    Ok(json!({"element": element}))
}

pub(crate) fn cmd_is(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let (_saved, element) = resolve_ref(ctx, args)?;
    let result = if args.has("checked") {
        element.checked
    } else if args.has("expanded") {
        element.expanded
    } else if args.has("focused") {
        element.focused
    } else if args.has("visible") {
        element.visible
    } else if args.has("enabled") {
        element.enabled
    } else if let Some(value) = args.flag("value") {
        element.value == value
    } else {
        element.enabled && element.visible
    };
    Ok(json!({"result": result, "element": element.id}))
}

pub(crate) fn cmd_screenshot(ctx: &Context<'_>, _args: &Args) -> Result<Value, LunaError> {
    let bytes = ctx.adapter.screenshot()?;
    Ok(json!({
        "format": "png",
        "bytes": bytes.len(),
        "image_base64": base64_encode(&bytes),
        "mock_png": MOCK_PNG_BASE64,
    }))
}

/// Minimal base64 encoder (no extra dependency).
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18 & 63) as usize] as char);
        out.push(TABLE[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6 & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Load the saved ref for a positional ref string and resolve it
/// strictly against a fresh full observation. Vision refs resolve
/// by re-grounding (never against the tree, and never mixed with
/// tree identity).
pub(crate) fn resolve_ref(
    ctx: &Context<'_>,
    args: &Args,
) -> Result<(SavedRef, crate::snapshot::Element), LunaError> {
    let text = args
        .positional(0)
        .ok_or_else(|| LunaError::invalid_args("this command needs a ref, e.g. @s8f3k2p9:e5"))?;
    let parsed = parse_ref(text)?;
    let map = state::load_refmap(&ctx.root, &parsed.snapshot_id)?;
    let saved = map
        .refs
        .iter()
        .find(|r| r.number == parsed.number && ref_kind_matches(r, parsed.kind))
        .cloned()
        .ok_or_else(|| {
            LunaError::closed(
                ErrorCode::ElementNotFound,
                format!(
                    "no element {}{} in snapshot {}",
                    parsed.kind.letter(),
                    parsed.number,
                    parsed.snapshot_id
                ),
            )
        })?;
    if saved.is_vision() {
        return resolve_vision_ref(ctx, &saved);
    }
    if saved.proof == CaptureProof::Twins {
        return Err(LunaError::new(
            ErrorCode::AmbiguousTarget,
            format!("ref {} was captured as Twins (not unique)", parsed.render()),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot and use a ref that was captured Unique."));
    }
    let snapshot = ctx.adapter.observe_tree(None)?;
    let element = resolve_or_error(&saved, &snapshot)?;
    Ok((saved, element))
}

/// Whether a saved ref's kind matches a parsed ref kind.
pub fn ref_kind_matches(saved: &SavedRef, kind: RefKind) -> bool {
    match kind {
        RefKind::Tree => !saved.is_vision(),
        RefKind::Vision => saved.is_vision(),
    }
}

/// Resolve a saved vision ref by re-grounding, returning the
/// vision element as a tree-shaped `Element` (role guess, text as
/// name, bounds) for the shared action pipeline.
fn resolve_vision_ref(
    ctx: &Context<'_>,
    saved: &SavedRef,
) -> Result<(SavedRef, crate::snapshot::Element), LunaError> {
    if saved.proof == CaptureProof::Twins {
        return Err(LunaError::new(
            ErrorCode::AmbiguousTarget,
            format!(
                "vision ref {} was captured as Twins (not unique)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot with --vision and use a ref that was captured Unique."));
    }
    let (element, _) = crate::vision_ops::resolve_vision_ref(ctx, saved)?;
    let live = crate::snapshot::Element {
        role: element.role.clone(),
        name: element.text.clone(),
        bounds: crate::snapshot::Bounds {
            x: element.bounds.x,
            y: element.bounds.y,
            width: element.bounds.width,
            height: element.bounds.height,
        },
        enabled: true,
        visible: true,
        ..Default::default()
    };
    Ok((saved.clone(), live))
}
