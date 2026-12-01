//! App skills generation (Phase 6, N7): learn a per-app skill
//! from observed snapshots, so an agent starts informed instead
//! of rediscovering the app every run.
//!
//! A generated skill is markdown, stored versioned per app
//! version under `<state root>/skills/<app>/<version>.md`
//! (plus a `latest.md` copy), user-editable, and shareable by
//! copying the file. It records main flows (one per window),
//! stable element descriptions (role / name / description —
//! the identities a replay or a task step resolves against),
//! known dialogs (other windows), and shortcuts.
//!
//! A skill never bypasses policy or identity proof; it only
//! guides observation. That is stated in every generated skill
//! and enforced in code: generation only ever reads (a snapshot),
//! and using a skill still goes through the policy choke point
//! and still needs a proved-unique ref for every action.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::dispatch::{Context, parse_args};
use crate::error::LunaError;
use crate::state;

/// Subdirectory of the state root holding generated app skills.
pub const SKILLS_DIR: &str = "skills";

/// Directory holding one app's versioned skills.
pub fn app_skills_dir(root: &Path, app: &str) -> PathBuf {
    root.join(SKILLS_DIR).join(sanitize_app(app))
}

/// File name characters allowed in an app directory name.
fn sanitize_app(app: &str) -> String {
    let cleaned: String = app
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "app".to_string()
    } else {
        trimmed.to_string()
    }
}

/// One addressable element observed in a snapshot.
#[derive(Clone, Debug)]
struct ObservedElement {
    /// Role, e.g. `button`.
    role: String,
    /// Accessible name.
    name: String,
    /// Accessible description.
    description: String,
    /// Window title it lives in.
    window: String,
}

/// Walk a snapshot window tree and collect addressable elements
/// (elements that were assigned a ref, i.e. have an `id`).
fn collect_elements(window_title: &str, element: &Value, out: &mut Vec<ObservedElement>) {
    if element
        .get("id")
        .and_then(|v| v.as_str())
        .is_some_and(|id| !id.is_empty())
    {
        out.push(ObservedElement {
            role: element
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            name: element
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            description: element
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            window: window_title.to_string(),
        });
    }
    if let Some(children) = element.get("children").and_then(|v| v.as_array()) {
        for child in children {
            collect_elements(window_title, child, out);
        }
    }
}

/// Generate a skill for one app from a fresh snapshot, store it
/// versioned, and return the report (including the markdown
/// text, so the caller can show it).
pub fn generate_skill(ctx: &Context<'_>, app: &str, version: &str) -> Result<Value, LunaError> {
    if app.trim().is_empty() {
        return Err(LunaError::invalid_args(
            "skills generate needs an app (--app <App>)",
        ));
    }
    let version = if version.trim().is_empty() {
        "unknown"
    } else {
        version
    };
    if version.contains('/') || version.contains("..") {
        return Err(LunaError::invalid_args(
            "skill version must not contain '/' or '..'",
        ));
    }
    // Observation only: one snapshot of the app, through the
    // same snapshot path the CLI uses.
    let args = parse_args(&["--app".to_string(), app.to_string()]);
    let data = crate::observe::cmd_snapshot(ctx, &args)?;
    let windows = data
        .get("windows")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let snapshot_id = data
        .get("snapshot_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut elements = Vec::new();
    let mut window_titles = Vec::new();
    for window in &windows {
        let title = window
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        window_titles.push(title.clone());
        if let Some(root) = window.get("root") {
            collect_elements(&title, root, &mut elements);
        }
    }
    let text = render_skill(app, version, &snapshot_id, &window_titles, &elements);
    let dir = app_skills_dir(&ctx.root, app);
    state::create_dir_private(&dir)?;
    let path = dir.join(format!("{version}.md"));
    state::write_atomic(&path, text.as_bytes())?;
    let latest = dir.join("latest.md");
    state::write_atomic(&latest, text.as_bytes())?;
    Ok(json!({
        "app": app,
        "version": version,
        "path": path.to_string_lossy(),
        "latest_path": latest.to_string_lossy(),
        "snapshot_id": snapshot_id,
        "windows": window_titles,
        "elements": elements.len(),
        "text": text,
    }))
}

/// List generated app skills: one entry per app, with its
/// stored versions.
pub fn list_app_skills(root: &Path) -> Vec<Value> {
    let dir = root.join(SKILLS_DIR);
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let app_dir = entry.path();
        if !app_dir.is_dir() {
            continue;
        }
        let app = entry.file_name().to_string_lossy().to_string();
        let mut versions = Vec::new();
        if let Ok(files) = std::fs::read_dir(&app_dir) {
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                if name.ends_with(".md") && name != "latest.md" {
                    versions.push(name.trim_end_matches(".md").to_string());
                }
            }
        }
        versions.sort();
        out.push(json!({"app": app, "versions": versions}));
    }
    out.sort_by(|a, b| {
        a.get("app")
            .and_then(|v| v.as_str())
            .cmp(&b.get("app").and_then(|v| v.as_str()))
    });
    out
}

/// Render the skill markdown. The policy sentence is part of
/// the template, not caller-supplied text, so a generated skill
/// can never omit it.
fn render_skill(
    app: &str,
    version: &str,
    snapshot_id: &str,
    windows: &[String],
    elements: &[ObservedElement],
) -> String {
    let generated_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut out = String::new();
    out.push_str(&format!("# {app} — Luna Desktop skill\n\n"));
    out.push_str(&format!(
        "Generated by `luna-desktop skills generate` from a live snapshot (`{snapshot_id}`) \
         of {app} version `{version}` (unix time {generated_at}). \
         Edit this file freely; it is yours. Regenerate it after the app updates, \
         and keep one file per app version under `skills/{app}/`.\n\n"
    ));
    out.push_str(
        "> A skill never bypasses policy or identity proof; it only guides observation. \
         Every action taken with this skill still goes through the policy engine, \
         still needs approval when it is high-risk, and still needs a proved-unique \
         ref — the identities below are what a snapshot resolves, not permission to act.\n\n",
    );
    out.push_str("## App\n\n");
    out.push_str(&format!("- Name: {app}\n- Version observed: `{version}`\n"));
    out.push_str(&format!("- Windows observed: {}\n", windows.len()));
    out.push_str(&format!(
        "- Addressable elements observed: {}\n\n",
        elements.len()
    ));
    out.push_str("## Main flows\n\n");
    out.push_str("One flow per window. Start each flow with `snapshot --app ");
    out.push_str(app);
    out.push_str("`, then act on the elements below by identity (role + name).\n\n");
    if windows.is_empty() {
        out.push_str("No windows were observed for this app.\n\n");
    }
    for title in windows {
        let label = if title.is_empty() {
            "(untitled window)"
        } else {
            title
        };
        out.push_str(&format!("### {label}\n\n"));
        let in_window: Vec<&ObservedElement> =
            elements.iter().filter(|e| &e.window == title).collect();
        if in_window.is_empty() {
            out.push_str("No addressable elements were observed in this window.\n\n");
        }
        for element in in_window {
            out.push_str(&format!(
                "- {} \"{}\"{} — act with `{}`\n",
                element.role,
                element.name,
                if element.description.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", element.description)
                },
                action_hint(&element.role),
            ));
        }
        out.push('\n');
    }
    out.push_str("## Stable element descriptions\n\n");
    out.push_str("Use these identities to find an element again after the app restarts: \
                  role + name (+ description) is the stable part; bounds and snapshot refs change.\n\n");
    if elements.is_empty() {
        out.push_str("No addressable elements were observed.\n\n");
    }
    for element in elements {
        out.push_str(&format!(
            "- {} | \"{}\" | \"{}\" | window \"{}\"\n",
            element.role, element.name, element.description, element.window
        ));
    }
    out.push('\n');
    out.push_str("## Known dialogs\n\n");
    let dialogs: Vec<&String> = windows.iter().skip(1).collect();
    if dialogs.is_empty() {
        out.push_str(
            "No separate dialog windows were observed (one window only). \
                      Add dialogs here by hand when you meet them.\n\n",
        );
    } else {
        for title in dialogs {
            let label = if title.is_empty() {
                "(untitled window)"
            } else {
                title
            };
            out.push_str(&format!("- {label}\n"));
        }
        out.push('\n');
    }
    out.push_str("## Shortcuts\n\n");
    out.push_str(
        "No keyboard shortcuts were observed from the accessibility tree — \
                  the tree does not report them. Add the shortcuts you know here by hand.\n\n",
    );
    out.push_str("## Notes for the agent\n\n");
    out.push_str("- Observe first: `snapshot --app ");
    out.push_str(app);
    out.push_str("` on every run; do not trust this file over a fresh snapshot.\n");
    out.push_str("- If an element is missing, the UI changed: re-snapshot, do not guess a ref.\n");
    out.push_str("- If the tree is empty, the app may need `snapshot --vision` instead.\n");
    out
}

/// The usual command for an element role, as a hint only.
fn action_hint(role: &str) -> &'static str {
    match role {
        "button" => "click",
        "textField" => "type",
        "checkBox" => "check / uncheck / toggle",
        _ => "get",
    }
}
