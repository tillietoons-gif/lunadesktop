//! Vision operations (Phase 4, N3): grounding a screenshot into
//! labelled vision elements, vision refs (`@<snapshot>:v<N>`),
//! strict vision resolution, and the confidence / headed gates for
//! vision actions. Vision actions go through the same policy choke
//! point as tree actions (dispatch calls `authorize` before any
//! of this runs); the gates here are in addition, not instead.
//!
//! A vision action on the wrong element is a critical failure, so:
//! - confidence below the threshold (default 0.7, configurable)
//!   refuses with `ACTION_FAILED` and reason `low_confidence`;
//! - confidence below 0.9 needs `--headed` confirmation;
//! - after acting, the screen is re-grounded and the backing tree
//!   element (when one exists) is re-read, exactly like a tree
//!   action's verify step.

use std::time::{Duration, Instant};

use luna_desktop_vision::{VisionConfig, VisionElement};
use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::error::{Delivery, Disposition, ErrorCode, LunaError};
use crate::refs::{CaptureProof, SavedRef};
use crate::snapshot::{Element, Window};

/// Vision config for one call: env defaults, overridden by a
/// `--min-confidence` flag when present.
pub fn vision_config(args: &Args) -> VisionConfig {
    let mut config = VisionConfig::from_env();
    if let Some(raw) = args.flag("min-confidence")
        && let Ok(value) = raw.parse::<f64>()
        && (0.0..=1.0).contains(&value)
    {
        config.min_confidence = value;
    }
    config
}

/// Ground the current screen with the selected adapter: the fixture
/// adapter when `LUNA_DESKTOP_VISION_FIXTURE` is set, else the
/// tesseract adapter (which fails closed when tesseract is absent).
/// Returns the elements and the adapter name.
pub fn ground_elements(ctx: &Context<'_>) -> Result<(Vec<VisionElement>, String), LunaError> {
    let adapter = luna_desktop_vision::grounding_for_env()
        .map_err(|e| LunaError::closed(ErrorCode::ActionFailed, e))?;
    let name = adapter.name().to_string();
    let image = if name == "tesseract" {
        ctx.adapter.screenshot().unwrap_or_default()
    } else {
        Vec::new()
    };
    adapter
        .ground(&image)
        .map_err(|e| {
            if e.contains("tesseract is not installed") {
                LunaError::platform_not_supported(e)
            } else {
                LunaError::closed(ErrorCode::ActionFailed, e)
            }
        })
        .map(|elements| (elements, name))
}

/// Capture proof for one vision element against a grounding.
fn proof_for(elements: &[VisionElement], target: &VisionElement) -> CaptureProof {
    match luna_desktop_vision::count_vision_matches(elements, target) {
        1 => CaptureProof::Unique,
        0 => CaptureProof::Unproven,
        _ => CaptureProof::Twins,
    }
}

/// Build saved vision refs for grounded elements in a snapshot.
pub fn vision_refs(
    snapshot_id: &str,
    elements: &[VisionElement],
    window: &Window,
) -> Vec<SavedRef> {
    elements
        .iter()
        .enumerate()
        .map(|(index, element)| {
            let number = index as u64 + 1;
            let proof = proof_for(elements, element);
            let mut saved = SavedRef::from_vision(snapshot_id, number, element, window, proof);
            saved.app = window.app.clone();
            saved
        })
        .collect()
}

/// JSON for grounded elements, with vision refs, proof, and source.
pub fn vision_elements_json(
    _snapshot_id: &str,
    elements: &[VisionElement],
    saved: &[SavedRef],
) -> Value {
    let mut out = Vec::new();
    for (element, saved_ref) in elements.iter().zip(saved.iter()) {
        out.push(json!({
            "ref": saved_ref.render(),
            "text": element.text,
            "role": element.role,
            "role_guess": element.role,
            "bounds": element.bounds,
            "confidence": element.confidence,
            "region": element.region,
            "source": "vision",
            "adapter": element.source,
            "proof": match saved_ref.proof {
                CaptureProof::Unique => "Unique",
                CaptureProof::Twins => "Twins",
                CaptureProof::Unproven => "Unproven",
            },
        }));
    }
    json!(out)
}

/// Re-ground and strictly resolve a saved vision ref: zero matches
/// over a fresh grounding is `STALE_REF`, two or more is
/// `AMBIGUOUS_TARGET`. A ref captured as Twins is refused at once.
pub fn resolve_vision_ref(
    ctx: &Context<'_>,
    saved: &SavedRef,
) -> Result<(VisionElement, Vec<VisionElement>), LunaError> {
    if saved.proof == CaptureProof::Twins {
        return Err(LunaError::new(
            ErrorCode::AmbiguousTarget,
            format!(
                "vision ref {} was captured as Twins (two identical labels)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot with --vision and pick a label that is unique on screen."));
    }
    let target = VisionElement {
        text: saved.name.clone(),
        role: saved.role.clone(),
        bounds: luna_desktop_vision::VisionBounds {
            x: saved.identity.bounds.x,
            y: saved.identity.bounds.y,
            width: saved.identity.bounds.width,
            height: saved.identity.bounds.height,
        },
        confidence: saved.confidence.unwrap_or(0.0),
        region: String::new(),
        source: "vision".to_string(),
    };
    let (elements, _) = ground_elements(ctx)?;
    let count = luna_desktop_vision::count_vision_matches(&elements, &target);
    match count {
        0 => Err(LunaError::new(
            ErrorCode::StaleRef,
            format!(
                "vision ref {} no longer matches any element (saved_ref_absent)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot with --vision and use the fresh ref.")
        .with_details(json!({"reason": "saved_ref_absent", "retryable": false}))),
        1 => {
            let found = elements
                .into_iter()
                .find(|el| el.matches_identity(&target))
                .ok_or_else(|| LunaError::closed(ErrorCode::StaleRef, "vision element is gone"))?;
            Ok((found.clone(), vec![found]))
        }
        n => Err(LunaError::new(
            ErrorCode::AmbiguousTarget,
            format!(
                "vision ref {} matches {n} elements (saved_ref_ambiguous)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot with --vision and narrow the target by label.")
        .with_details(json!({"reason": "saved_ref_ambiguous", "matches": n, "retryable": false}))),
    }
}

/// Confidence and headed gates for a vision action. Refuses with
/// `ACTION_FAILED` below the confidence threshold, and requires
/// `--headed` below the headed threshold (0.9). Low-confidence
/// refusals are recorded in the vision metrics.
pub fn check_vision_action(
    ctx: &Context<'_>,
    saved: &SavedRef,
    element: &VisionElement,
    config: &VisionConfig,
) -> Result<(), LunaError> {
    let confidence = element.confidence;
    if !config.confidence_ok(confidence) {
        crate::metrics::Metrics::record_vision_event(
            &ctx.root,
            &app_of(saved),
            confidence,
            false,
            true,
        );
        return Err(LunaError::new(
            ErrorCode::ActionFailed,
            format!(
                "vision ref {} refused: confidence {confidence:.2} is below the threshold {:.2} (low_confidence)",
                saved.render(),
                config.min_confidence
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion(
            "Re-snapshot with --vision for a clearer grounding, or lower the threshold with --min-confidence (only if you accept the risk).",
        )
        .with_details(json!({
            "reason": "low_confidence",
            "confidence": confidence,
            "min_confidence": config.min_confidence,
            "retryable": false,
        })));
    }
    if config.needs_headed(confidence) && !ctx.policy.headed {
        return Err(LunaError::new(
            ErrorCode::ActionFailed,
            format!(
                "vision ref {} needs --headed confirmation: confidence {confidence:.2} is below the headed threshold {:.2}",
                saved.render(),
                config.headed_threshold
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-run with --headed so the action is confirmed on a visible screen.")
        .with_details(json!({
            "reason": "vision_needs_headed",
            "confidence": confidence,
            "headed_threshold": config.headed_threshold,
            "retryable": false,
        })));
    }
    Ok(())
}

fn app_of(saved: &SavedRef) -> String {
    if saved.app.is_empty() {
        saved.window_title.clone()
    } else {
        saved.app.clone()
    }
}

/// Find the tree element backing a vision element, by name and
/// overlapping bounds. Returns the tree element and a saved tree
/// ref for it, so the adapter can act through the tree when one
/// exists. `None` means the element is vision-only (custom-drawn
/// control with no tree backing): the action then uses coordinates.
pub fn find_tree_match(
    ctx: &Context<'_>,
    element: &VisionElement,
) -> Option<(SavedRef, Element, Window)> {
    let snapshot = ctx.adapter.observe_tree(None).ok()?;
    for window in &snapshot.windows {
        let mut flat = Vec::new();
        window.root.flatten(50, &mut flat);
        for live in flat {
            if live.name != element.text {
                continue;
            }
            let overlaps = live.bounds.x == element.bounds.x && live.bounds.y == element.bounds.y
                || (live.bounds.width > 0
                    && element.bounds.width > 0
                    && live.bounds.x < element.bounds.x + element.bounds.width
                    && element.bounds.x < live.bounds.x + live.bounds.width
                    && live.bounds.y < element.bounds.y + element.bounds.height
                    && element.bounds.y < live.bounds.y + live.bounds.height);
            if !overlaps {
                continue;
            }
            let saved =
                SavedRef::from_element("vision-tree", 0, &live, window, CaptureProof::Unique);
            return Some((saved, live, window.clone()));
        }
    }
    None
}

/// Verify a vision action after it ran: poll the backing tree
/// element (when one exists) for the postcondition, re-grounding
/// on each poll. Returns `delivered_verified` when the
/// postcondition holds, `delivered_unverified` otherwise. Records
/// the vision metrics for the action.
pub fn verify_vision_action(
    ctx: &Context<'_>,
    saved: &SavedRef,
    element: &VisionElement,
    before: Option<&Element>,
    command: &str,
    expected: Option<&str>,
) -> Delivery {
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        if let Some((_, after, _)) = find_tree_match(ctx, element)
            && let Some(before_el) = before
            && vision_postcondition_met(&after, before_el, command, expected)
        {
            record_vision_outcome(ctx, saved, element, true);
            return Delivery::DeliveredVerified;
        }
        if Instant::now() >= deadline {
            record_vision_outcome(ctx, saved, element, false);
            return Delivery::DeliveredUnverified;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn record_vision_outcome(
    ctx: &Context<'_>,
    saved: &SavedRef,
    element: &VisionElement,
    verified: bool,
) {
    crate::metrics::Metrics::record_vision_event(
        &ctx.root,
        &app_of(saved),
        element.confidence,
        verified,
        false,
    );
}

/// Postcondition for a vision action on its backing tree element:
/// the same rules as the tree pipeline.
fn vision_postcondition_met(
    after: &Element,
    before: &Element,
    command: &str,
    expected: Option<&str>,
) -> bool {
    match command {
        "click" | "double-click" | "triple-click" | "right-click" => {
            after.activated || after.value != before.value || after.checked != before.checked
        }
        "type" => expected.map(|e| after.value.ends_with(e)).unwrap_or(false),
        "set-value" | "select" => expected.map(|e| after.value == e).unwrap_or(false),
        "clear" => after.value.is_empty(),
        "focus" => after.focused,
        "toggle" => after.checked != before.checked,
        "check" => after.checked,
        "uncheck" => !after.checked,
        "expand" => after.expanded,
        "collapse" => !after.expanded,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockAdapter;
    use crate::policy::InteractionPolicy;
    use luna_desktop_policy::PolicyEngine;
    use std::sync::Arc;

    fn ctx_for<'a>(
        adapter: &'a dyn crate::PlatformAdapter,
        root: &'a std::path::Path,
    ) -> Context<'a> {
        Context {
            adapter,
            root: root.to_path_buf(),
            policy: InteractionPolicy::headless(),
            session_id: None,
            mock: true,
            daemon_mode: false,
            engine: Arc::new(PolicyEngine::load(root)),
            dry_run: false,
            approval_id: None,
            approver: None,
            agent_id: None,
        }
    }

    #[test]
    fn low_confidence_refuses_and_high_confidence_passes() {
        let root = std::env::temp_dir().join(format!("luna-vision-op-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        let adapter = MockAdapter::new_with_root(&root);
        let ctx = ctx_for(&adapter, &root);
        let config = VisionConfig::default();
        let window = adapter
            .current_snapshot()
            .windows
            .into_iter()
            .next()
            .unwrap_or_default();
        let low = VisionElement {
            text: "Cancel".to_string(),
            role: "button".to_string(),
            bounds: luna_desktop_vision::VisionBounds {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            confidence: 0.45,
            region: String::new(),
            source: "fixture".to_string(),
        };
        let saved = SavedRef::from_vision("s1", 1, &low, &window, CaptureProof::Unique);
        let err =
            check_vision_action(&ctx, &saved, &low, &config).expect_err("low conf must refuse");
        assert_eq!(err.code, ErrorCode::ActionFailed);
        assert!(
            err.message.contains("low_confidence"),
            "message: {}",
            err.message
        );
        let high = VisionElement {
            confidence: 0.95,
            ..low.clone()
        };
        assert!(check_vision_action(&ctx, &saved, &high, &config).is_ok());
        // Mid confidence needs headed.
        let mid = VisionElement {
            confidence: 0.82,
            ..low
        };
        let err =
            check_vision_action(&ctx, &saved, &mid, &config).expect_err("mid conf needs headed");
        assert!(
            err.message.contains("needs --headed"),
            "message: {}",
            err.message
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vision_ref_format_is_distinct_from_tree() {
        let window = Window::default();
        let element = VisionElement {
            text: "Submit".to_string(),
            role: "button".to_string(),
            bounds: luna_desktop_vision::VisionBounds::default(),
            confidence: 0.95,
            region: String::new(),
            source: "fixture".to_string(),
        };
        let saved = SavedRef::from_vision("sabc", 2, &element, &window, CaptureProof::Unique);
        assert_eq!(saved.render(), "@sabc:v2");
        assert_eq!(saved.source, "vision");
        assert!(saved.is_vision());
        let parsed = crate::refs::parse_ref("@sabc:v2").expect("parse vision ref");
        assert_eq!(parsed.kind, crate::refs::RefKind::Vision);
        assert_eq!(parsed.number, 2);
        assert!(
            crate::refs::parse_ref("@sabc:e2")
                .expect("parse tree ref")
                .kind
                == crate::refs::RefKind::Tree
        );
    }
}
