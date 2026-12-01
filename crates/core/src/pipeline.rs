//! The ref-action pipeline: strict resolve, preflight, dispatch,
//! then a postcondition readback poll every 50 ms up to 400 ms,
//! reporting `delivered_verified`, `delivered_unverified`, or
//! `not_delivered`. There is never an unconditional success flag.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::dispatch::{Args, Context, secret_value, xy};
use crate::error::{Delivery, ErrorCode, LunaError};
use crate::refs::{SavedRef, parse_ref, resolve_or_error};
use crate::state;

/// The ref-action pipeline: strict resolve, preflight, dispatch,
/// postcondition readback poll (50 ms, up to 400 ms).
pub(crate) fn cmd_ref_action(
    ctx: &Context<'_>,
    command: &str,
    args: &Args,
) -> Result<Value, LunaError> {
    if let Some(saved) = vision_saved_ref(ctx, args)
        && saved.is_vision()
    {
        return cmd_vision_ref_action(ctx, command, args, saved);
    }
    let (saved, before) = crate::observe::resolve_ref(ctx, args)?;
    if !before.enabled || !before.visible {
        return Err(LunaError::closed(
            ErrorCode::ActionFailed,
            format!(
                "element {} is not actionable (enabled={}, visible={})",
                before.id, before.enabled, before.visible
            ),
        ));
    }
    let expected: Option<String> = match command {
        "type" | "set-value" => Some(secret_value(args)?),
        "select" => Some(
            args.flag("value")
                .or_else(|| args.positional(1))
                .unwrap_or("")
                .to_string(),
        ),
        _ => None,
    };
    let adapter = ctx.adapter;
    let dispatch_result: Result<(), LunaError> = match command {
        "click" => adapter.click_element(&saved),
        "double-click" => adapter.double_click_element(&saved),
        "triple-click" => adapter.triple_click_element(&saved),
        "right-click" => adapter.right_click_element(&saved),
        "type" => adapter.type_text(&saved, expected.as_deref().unwrap_or("")),
        "set-value" => adapter.set_value(&saved, expected.as_deref().unwrap_or("")),
        "clear" => adapter.clear_value(&saved),
        "focus" => adapter.focus_element(&saved),
        "select" => adapter.select_element(&saved, expected.as_deref().unwrap_or("")),
        "toggle" => adapter.toggle_element(&saved),
        "check" => adapter.check_element(&saved),
        "uncheck" => adapter.uncheck_element(&saved),
        "expand" => adapter.expand_element(&saved),
        "collapse" => adapter.collapse_element(&saved),
        _ => Err(LunaError::invalid_args(format!(
            "unsupported ref action '{command}'"
        ))),
    };
    dispatch_result?;
    let delivery = poll_postcondition(ctx, &saved, &before, command, expected.as_deref());
    Ok(json!({
        "delivery": delivery.as_str(),
        "ref": saved.snapshot_id.clone() + &format!(":e{}", saved.number),
        "role": saved.role,
        "name": saved.name,
    }))
}

/// Load the saved ref behind a ref positional, if any (used to
/// tell a vision ref from a tree ref before resolving).
fn vision_saved_ref(ctx: &Context<'_>, args: &Args) -> Option<SavedRef> {
    let text = args.positional(0)?;
    if !text.starts_with('@') {
        return None;
    }
    let parsed = parse_ref(text).ok()?;
    let map = state::load_refmap(&ctx.root, &parsed.snapshot_id).ok()?;
    map.refs
        .into_iter()
        .find(|r| r.number == parsed.number && crate::observe::ref_kind_matches(r, parsed.kind))
}

/// Vision ref-action pipeline: re-ground, check the confidence and
/// headed gates, act through the backing tree element when one
/// exists (or by coordinates for a vision-only element), then
/// verify by re-grounding and re-reading the tree.
fn cmd_vision_ref_action(
    ctx: &Context<'_>,
    command: &str,
    args: &Args,
    saved: SavedRef,
) -> Result<Value, LunaError> {
    let config = crate::vision_ops::vision_config(args);
    let (element, _) = crate::vision_ops::resolve_vision_ref(ctx, &saved)?;
    crate::vision_ops::check_vision_action(ctx, &saved, &element, &config)?;
    let expected: Option<String> = match command {
        "type" | "set-value" => Some(secret_value(args)?),
        "select" => Some(
            args.flag("value")
                .or_else(|| args.positional(1))
                .unwrap_or("")
                .to_string(),
        ),
        _ => None,
    };
    let tree_match = crate::vision_ops::find_tree_match(ctx, &element);
    let before = tree_match.as_ref().map(|(_, live, _)| live.clone());
    match &tree_match {
        Some((tree_saved, _, _)) => {
            dispatch_to_adapter(ctx, command, tree_saved, expected.as_deref())?;
        }
        None => {
            // Vision-only element: only a coordinate click is
            // possible, and only headed (it moves the real cursor).
            match command {
                "click" | "double-click" | "triple-click" | "right-click" => {
                    if !ctx.policy.headed {
                        return Err(LunaError::closed(ErrorCode::ActionFailed, format!(
                            "vision ref {} has no accessibility-tree backing, so it can only be clicked by coordinates, which needs --headed",
                            saved.render()
                        ))
                        .with_suggestion("Re-run with --headed, or use an app with an accessibility tree."));
                    }
                    let (x, y) = element.bounds.centre();
                    ctx.adapter.mouse_click(x, y, "left")?;
                }
                _ => {
                    return Err(LunaError::action_not_supported(format!(
                        "{command} on vision ref {} is not supported: the element has no accessibility-tree backing",
                        saved.render()
                    ))
                    .with_suggestion("Use a tree ref for this action, or click the vision element by coordinates with --headed."));
                }
            }
        }
    }
    let delivery = crate::vision_ops::verify_vision_action(
        ctx,
        &saved,
        &element,
        before.as_ref(),
        command,
        expected.as_deref(),
    );
    Ok(json!({
        "delivery": delivery.as_str(),
        "ref": saved.render(),
        "role": saved.role,
        "name": saved.name,
        "source": "vision",
        "confidence": element.confidence,
    }))
}

/// Dispatch one ref action through the adapter (shared by the
/// tree and vision pipelines).
fn dispatch_to_adapter(
    ctx: &Context<'_>,
    command: &str,
    saved: &SavedRef,
    expected: Option<&str>,
) -> Result<(), LunaError> {
    let adapter = ctx.adapter;
    match command {
        "click" => adapter.click_element(saved),
        "double-click" => adapter.double_click_element(saved),
        "triple-click" => adapter.triple_click_element(saved),
        "right-click" => adapter.right_click_element(saved),
        "type" => adapter.type_text(saved, expected.unwrap_or("")),
        "set-value" => adapter.set_value(saved, expected.unwrap_or("")),
        "clear" => adapter.clear_value(saved),
        "focus" => adapter.focus_element(saved),
        "select" => adapter.select_element(saved, expected.unwrap_or("")),
        "toggle" => adapter.toggle_element(saved),
        "check" => adapter.check_element(saved),
        "uncheck" => adapter.uncheck_element(saved),
        "expand" => adapter.expand_element(saved),
        "collapse" => adapter.collapse_element(saved),
        _ => Err(LunaError::invalid_args(format!(
            "unsupported ref action '{command}'"
        ))),
    }
}

/// Poll every 50 ms up to 400 ms until the postcondition holds.
fn poll_postcondition(
    ctx: &Context<'_>,
    saved: &SavedRef,
    before: &crate::snapshot::Element,
    command: &str,
    expected: Option<&str>,
) -> Delivery {
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        let after = ctx
            .adapter
            .observe_tree(None)
            .ok()
            .and_then(|snap| resolve_or_error(saved, &snap).ok());
        if let Some(after) = after
            && postcondition_met(&after, before, command, expected)
        {
            return Delivery::DeliveredVerified;
        }
        if Instant::now() >= deadline {
            return Delivery::DeliveredUnverified;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether the postcondition for a command holds on the live element.
fn postcondition_met(
    after: &crate::snapshot::Element,
    before: &crate::snapshot::Element,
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

pub(crate) fn cmd_ref_physical(
    ctx: &Context<'_>,
    command: &str,
    args: &Args,
) -> Result<Value, LunaError> {
    if let Some(saved) = vision_saved_ref(ctx, args)
        && saved.is_vision()
    {
        return cmd_vision_ref_physical(ctx, command, args, saved);
    }
    let (saved, _before) = crate::observe::resolve_ref(ctx, args)?;
    let result = match command {
        "hover" => ctx.adapter.hover_element(&saved),
        "drag" => {
            let (x, y) = xy(args)?;
            ctx.adapter.drag_element(&saved, x, y)
        }
        "scroll" => {
            let dx = args.flag_int("dx").unwrap_or(0);
            let dy = args.flag_int("dy").unwrap_or(0);
            ctx.adapter.scroll_element(&saved, dx, dy)
        }
        "scroll-to" => ctx.adapter.scroll_to_element(&saved),
        _ => Err(LunaError::invalid_args(format!(
            "unsupported command '{command}'"
        ))),
    };
    result?;
    Ok(
        json!({"delivery": Delivery::DeliveredUnverified.as_str(), "ref": format!("@{}:e{}", saved.snapshot_id, saved.number)}),
    )
}

/// Physical actions on a vision ref: through the backing tree
/// element when one exists, else by coordinates at the element's
/// centre (headed-only commands already require --headed).
fn cmd_vision_ref_physical(
    ctx: &Context<'_>,
    command: &str,
    args: &Args,
    saved: SavedRef,
) -> Result<Value, LunaError> {
    let config = crate::vision_ops::vision_config(args);
    let (element, _) = crate::vision_ops::resolve_vision_ref(ctx, &saved)?;
    crate::vision_ops::check_vision_action(ctx, &saved, &element, &config)?;
    let result = match crate::vision_ops::find_tree_match(ctx, &element) {
        Some((tree_saved, _, _)) => match command {
            "hover" => ctx.adapter.hover_element(&tree_saved),
            "drag" => {
                let (x, y) = xy(args)?;
                ctx.adapter.drag_element(&tree_saved, x, y)
            }
            "scroll" => {
                let dx = args.flag_int("dx").unwrap_or(0);
                let dy = args.flag_int("dy").unwrap_or(0);
                ctx.adapter.scroll_element(&tree_saved, dx, dy)
            }
            "scroll-to" => ctx.adapter.scroll_to_element(&tree_saved),
            _ => Err(LunaError::invalid_args(format!(
                "unsupported command '{command}'"
            ))),
        },
        None => {
            let (x, y) = element.bounds.centre();
            match command {
                "hover" => ctx.adapter.mouse_move(x, y),
                "scroll" => {
                    ctx.adapter.mouse_move(x, y)?;
                    let dx = args.flag_int("dx").unwrap_or(0);
                    let dy = args.flag_int("dy").unwrap_or(0);
                    ctx.adapter.mouse_wheel(dx, dy)
                }
                _ => Err(LunaError::action_not_supported(format!(
                    "{command} on vision ref {} needs an accessibility-tree backing",
                    saved.render()
                ))),
            }
        }
    };
    result?;
    let delivery =
        crate::vision_ops::verify_vision_action(ctx, &saved, &element, None, command, None);
    Ok(json!({
        "delivery": delivery.as_str(),
        "ref": saved.render(),
        "source": "vision",
        "confidence": element.confidence,
    }))
}
