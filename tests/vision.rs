//! End-to-end vision tests (Phase 4): the real CLI binary against
//! the mock adapter plus the fixture grounding adapter
//! (`LUNA_DESKTOP_VISION_FIXTURE`), with isolated state roots.

use std::process::Command;

use serde_json::Value;

fn fixture_path(name: &str) -> String {
    format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-vision-{tag}-{}", std::process::id()))
}

fn run(home: &std::path::Path, args: &[&str], extra_env: &[(&str, &str)]) -> (Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    cmd.env("LUNA_DESKTOP_MOCK", "1");
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.env_remove("LUNA_DESKTOP_VISION_FIXTURE");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd.args(args);
    let output = cmd.output().expect("run luna-desktop");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| panic!("CLI output was not a JSON envelope: {stdout}"));
    (value, output.status.code().unwrap_or(-1))
}

fn vision_env() -> Vec<(&'static str, String)> {
    // Leaked strings are fine for a test helper: the env values
    // must live as long as the run calls.
    vec![(
        "LUNA_DESKTOP_VISION_FIXTURE",
        fixture_path("vision-fixture.json"),
    )]
}

fn run_vision(home: &std::path::Path, args: &[&str]) -> (Value, i32) {
    let env = vision_env();
    let refs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    run(home, args, &refs)
}

fn snapshot_id(envelope: &Value) -> String {
    envelope
        .get("data")
        .and_then(|d| d.get("snapshot_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn error_code(envelope: &Value) -> Option<&str> {
    envelope
        .get("error")
        .and_then(|e| e.get("code"))
        .and_then(|v| v.as_str())
}

#[test]
fn vision_snapshot_returns_vision_refs_with_confidence() {
    let home = luna_home("snap");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, code) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    assert_eq!(code, 0, "vision snapshot failed: {snap}");
    let data = snap.get("data").expect("data");
    assert_eq!(data.get("source").and_then(|v| v.as_str()), Some("vision"));
    assert_eq!(data.get("refs").and_then(|v| v.as_u64()), Some(4));
    let elements = data
        .get("vision_elements")
        .and_then(|v| v.as_array())
        .expect("vision_elements");
    assert_eq!(
        elements[0]
            .get("ref")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        format!("@{}:v1", snapshot_id(&snap))
    );
    assert_eq!(
        elements[0].get("confidence").and_then(|v| v.as_f64()),
        Some(0.95)
    );
    assert_eq!(
        elements[0].get("proof").and_then(|v| v.as_str()),
        Some("Unique")
    );
    assert_eq!(
        elements[0].get("source").and_then(|v| v.as_str()),
        Some("vision")
    );
    assert!(
        data.get("groups")
            .and_then(|v| v.as_array())
            .map(|g| !g.is_empty())
            .unwrap_or(false)
    );
    assert_eq!(
        data.get("tree_health")
            .and_then(|v| v.get(0))
            .and_then(|h| h.get("status"))
            .and_then(|v| v.as_str()),
        Some("ok")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_click_above_threshold_verifies() {
    let home = luna_home("click");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    let id = snapshot_id(&snap);
    // Submit is 0.95 confidence: above the 0.7 threshold and the
    // 0.9 headed threshold, so a headless click may run.
    let (clicked, code) = run_vision(&home, &["click", &format!("@{id}:v1")]);
    assert_eq!(code, 0, "vision click failed: {clicked}");
    assert_eq!(
        clicked
            .get("data")
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str()),
        Some("delivered_verified"),
        "vision click was not verified: {clicked}"
    );
    assert_eq!(
        clicked
            .get("data")
            .and_then(|d| d.get("source"))
            .and_then(|v| v.as_str()),
        Some("vision")
    );
    // Verify-after-action via the tree: Submit is now activated.
    let (tree, _) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    let tree_id = snapshot_id(&tree);
    let (got, _) = run(&home, &["get", &format!("@{tree_id}:e1")], &[]);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_click_low_confidence_is_refused() {
    let home = luna_home("lowconf");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    let id = snapshot_id(&snap);
    // Cancel is 0.45 confidence: below the 0.7 threshold.
    let (clicked, code) = run_vision(&home, &["click", &format!("@{id}:v4")]);
    assert_eq!(code, 1, "low-confidence click must fail: {clicked}");
    assert_eq!(error_code(&clicked), Some("ACTION_FAILED"));
    assert!(clicked.to_string().contains("low_confidence"));
    // The mock tree did not change: Submit is still not activated.
    let (tree, _) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    let tree_id = snapshot_id(&tree);
    let (got, _) = run(&home, &["get", &format!("@{tree_id}:e1")], &[]);
    assert_eq!(
        got.get("data")
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_mid_confidence_needs_headed() {
    let home = luna_home("midconf");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    let id = snapshot_id(&snap);
    // Name is 0.82: above the threshold, below the 0.9 headed bar.
    let (clicked, code) = run_vision(&home, &["click", &format!("@{id}:v2")]);
    assert_eq!(
        code, 1,
        "mid-confidence headless click must fail: {clicked}"
    );
    assert_eq!(error_code(&clicked), Some("ACTION_FAILED"));
    assert!(clicked.to_string().contains("headed"));
    // With --headed it runs and verifies (Name is backed by the tree).
    let (clicked, code) = run_vision(&home, &["--headed", "click", &format!("@{id}:v2")]);
    assert_eq!(code, 0, "headed vision click failed: {clicked}");
    assert_eq!(
        clicked
            .get("data")
            .and_then(|d| d.get("delivery"))
            .and_then(|v| v.as_str()),
        Some("delivered_verified")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_identical_labels_are_ambiguous() {
    let home = luna_home("ambig");
    let _ = std::fs::remove_dir_all(&home);
    let fixture = home.join("twin-fixture.json");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::write(
        &fixture,
        r#"{"app": "FixtureApp", "elements": [
            {"text": "OK", "role": "button", "x": 10, "y": 10, "width": 50, "height": 20, "confidence": 0.95},
            {"text": "OK", "role": "button", "x": 200, "y": 10, "width": 50, "height": 20, "confidence": 0.93}
        ]}"#,
    )
    .expect("write twin fixture");
    let env = [(
        "LUNA_DESKTOP_VISION_FIXTURE",
        fixture.to_string_lossy().into_owned(),
    )];
    let refs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (snap, code) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "--vision"],
        &refs,
    );
    assert_eq!(code, 0, "twin vision snapshot failed: {snap}");
    let elements = snap
        .get("data")
        .and_then(|d| d.get("vision_elements"))
        .and_then(|v| v.as_array())
        .expect("vision_elements");
    assert_eq!(
        elements[0].get("proof").and_then(|v| v.as_str()),
        Some("Twins")
    );
    let id = snapshot_id(&snap);
    let (clicked, code) = run(&home, &["click", &format!("@{id}:v1")], &refs);
    assert_eq!(code, 1, "twin vision click must fail: {clicked}");
    assert_eq!(error_code(&clicked), Some("AMBIGUOUS_TARGET"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_ref_goes_stale_when_fixture_changes() {
    let home = luna_home("stale");
    let _ = std::fs::remove_dir_all(&home);
    let fixture = home.join("changing-fixture.json");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::write(
        &fixture,
        r#"{"app": "FixtureApp", "elements": [
            {"text": "Submit", "role": "button", "x": 120, "y": 140, "width": 120, "height": 36, "confidence": 0.95}
        ]}"#,
    )
    .expect("write fixture");
    let env = [(
        "LUNA_DESKTOP_VISION_FIXTURE",
        fixture.to_string_lossy().into_owned(),
    )];
    let refs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (snap, _) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "--vision"],
        &refs,
    );
    let id = snapshot_id(&snap);
    // The screen changes: Submit disappears from the grounding.
    std::fs::write(
        &fixture,
        r#"{"app": "FixtureApp", "elements": [
            {"text": "Other", "role": "button", "x": 10, "y": 10, "width": 50, "height": 20, "confidence": 0.95}
        ]}"#,
    )
    .expect("rewrite fixture");
    let (clicked, code) = run(&home, &["click", &format!("@{id}:v1")], &refs);
    assert_eq!(code, 1, "stale vision click must fail: {clicked}");
    assert_eq!(error_code(&clicked), Some("STALE_REF"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_find_returns_vision_refs() {
    let home = luna_home("find");
    let _ = std::fs::remove_dir_all(&home);
    let (found, code) = run_vision(&home, &["find", "--vision", "--text", "Submit"]);
    assert_eq!(code, 0, "vision find failed: {found}");
    assert_eq!(
        found
            .get("data")
            .and_then(|d| d.get("count"))
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    let first = found
        .get("data")
        .and_then(|d| d.get("matches"))
        .and_then(|v| v.get(0))
        .expect("first match");
    assert!(
        first
            .get("ref")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains(":v1")
    );
    assert_eq!(first.get("source").and_then(|v| v.as_str()), Some("vision"));
    assert_eq!(first.get("proof").and_then(|v| v.as_str()), Some("Unique"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn snapshot_diff_returns_only_changed_elements() {
    let home = luna_home("diff");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    assert_eq!(code, 0, "first snapshot failed: {snap}");
    let id = snapshot_id(&snap);
    let (clicked, code) = run(&home, &["click", &format!("@{id}:e1")], &[]);
    assert_eq!(code, 0, "click failed: {clicked}");
    let (snap2, code) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "--since", &id],
        &[],
    );
    assert_eq!(code, 0, "diff snapshot failed: {snap2}");
    let data = snap2.get("data").expect("data");
    assert_eq!(
        data.get("diff")
            .and_then(|d| d.get("changed_count"))
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    assert_eq!(
        data.get("diff")
            .and_then(|d| d.get("added_count"))
            .and_then(|v| v.as_u64()),
        Some(0)
    );
    // Only the changed element is in the returned windows.
    let children = data
        .get("windows")
        .and_then(|w| w.get(0))
        .and_then(|w| w.get("root"))
        .and_then(|r| r.get("children"))
        .and_then(|v| v.as_array())
        .expect("diff children");
    assert_eq!(children.len(), 1);
    assert_eq!(
        children[0].get("name").and_then(|v| v.as_str()),
        Some("Submit")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn snapshot_semantic_grouping_and_token_budget() {
    let home = luna_home("groups");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    assert_eq!(code, 0, "snapshot failed: {snap}");
    let groups = snap
        .get("data")
        .and_then(|d| d.get("groups"))
        .and_then(|v| v.as_array())
        .expect("groups");
    assert!(!groups.is_empty());
    assert!(groups.iter().any(|g| {
        g.get("elements")
            .and_then(|e| e.as_array())
            .map(|els| {
                els.iter()
                    .any(|el| el.get("name").and_then(|v| v.as_str()) == Some("Submit"))
            })
            .unwrap_or(false)
    }));
    // Token budget: role filter keeps only buttons and reports
    // the snapshot as incomplete.
    let (limited, code) = run(
        &home,
        &["snapshot", "--app", "FixtureApp", "--role", "button"],
        &[],
    );
    assert_eq!(code, 0, "role-filtered snapshot failed: {limited}");
    assert_eq!(
        limited
            .get("data")
            .and_then(|d| d.get("complete"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    assert_eq!(
        limited
            .get("data")
            .and_then(|d| d.get("truncated"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        limited
            .get("data")
            .and_then(|d| d.get("refs"))
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn cross_window_find_searches_both_windows() {
    let home = luna_home("xwin");
    let _ = std::fs::remove_dir_all(&home);
    let env = [("LUNA_DESKTOP_MOCK_EXTRA_WINDOW", "1")];
    let (found, code) = run(&home, &["find", "--text", "Apply"], &env);
    assert_eq!(code, 0, "cross-window find failed: {found}");
    assert_eq!(
        found
            .get("data")
            .and_then(|d| d.get("count"))
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    let first = found
        .get("data")
        .and_then(|d| d.get("matches"))
        .and_then(|v| v.get(0))
        .expect("first match");
    assert_eq!(
        first.get("window").and_then(|v| v.as_str()),
        Some("FixtureApp — Settings")
    );
    assert_eq!(first.get("proof").and_then(|v| v.as_str()), Some("Unique"));
    assert!(
        first
            .get("ref")
            .and_then(|v| v.as_str())
            .map(|r| r.contains(":e4"))
            .unwrap_or(false)
    );
    // A search with no app filter finds the main window too.
    let (found, _) = run(&home, &["find", "--role", "button"], &env);
    assert_eq!(
        found
            .get("data")
            .and_then(|d| d.get("count"))
            .and_then(|v| v.as_u64()),
        Some(2)
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn tree_health_names_empty_tree_and_suggests_vision() {
    let home = luna_home("notree");
    let _ = std::fs::remove_dir_all(&home);
    let no_tree_path = fixture_path("no-tree-app.json");
    let env = [("LUNA_DESKTOP_MOCK_FIXTURE", no_tree_path.as_str())];
    let (snap, code) = run(&home, &["snapshot", "--app", "CanvasApp"], &env);
    assert_eq!(code, 0, "no-tree snapshot failed: {snap}");
    let health = snap
        .get("data")
        .and_then(|d| d.get("tree_health"))
        .and_then(|v| v.get(0))
        .expect("tree_health");
    assert_eq!(
        health.get("status").and_then(|v| v.as_str()),
        Some("empty_tree")
    );
    assert!(
        health
            .get("cause")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("empty accessibility tree")
    );
    assert!(
        health
            .get("suggestion")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("snapshot --vision")
    );
    // `status` reports the same health.
    let (status, code) = run(&home, &["status"], &env);
    assert_eq!(code, 0, "status failed: {status}");
    let health = status
        .get("data")
        .and_then(|d| d.get("tree_health"))
        .and_then(|v| v.get(0))
        .expect("status tree_health");
    assert_eq!(
        health.get("status").and_then(|v| v.as_str()),
        Some("empty_tree")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn policy_denies_vision_snapshot_and_vision_click() {
    let home = luna_home("polvision");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    let id = snapshot_id(&snap);
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::write(
        home.join("policy.toml"),
        "version = 1\n[deny]\napps = [\"FixtureApp\"]\n",
    )
    .expect("write policy");
    let (denied, code) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    assert_eq!(code, 1, "denied vision snapshot must fail: {denied}");
    assert_eq!(error_code(&denied), Some("POLICY_DENIED"));
    // The same choke point denies the vision click.
    let (denied, code) = run_vision(&home, &["click", &format!("@{id}:v1")]);
    assert_eq!(code, 1, "denied vision click must fail: {denied}");
    assert_eq!(error_code(&denied), Some("POLICY_DENIED"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn tesseract_absent_fails_closed_without_fixture() {
    let home = luna_home("noocr");
    let _ = std::fs::remove_dir_all(&home);
    // No LUNA_DESKTOP_VISION_FIXTURE here: the tesseract adapter
    // must fail closed, and this VM has no tesseract binary.
    if std::process::Command::new("tesseract")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return;
    }
    let (snap, code) = run(&home, &["snapshot", "--app", "FixtureApp", "--vision"], &[]);
    assert_eq!(code, 1, "vision without OCR must fail: {snap}");
    assert_eq!(error_code(&snap), Some("PLATFORM_NOT_SUPPORTED"));
    assert!(snap.to_string().contains("tesseract is not installed"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn trace_export_includes_snapshot_diff_view() {
    let home = luna_home("export");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    let id = snapshot_id(&snap);
    let _ = run(&home, &["click", &format!("@{id}:e1")], &[]);
    let (_, _) = run(&home, &["snapshot", "--app", "FixtureApp"], &[]);
    let (exported, code) = run(&home, &["trace", "export"], &[]);
    assert_eq!(code, 0, "trace export failed: {exported}");
    let path = home.join("trace").join("export.html");
    let html = std::fs::read_to_string(&path).expect("export.html exists");
    assert!(html.contains("Snapshot diff"), "export has no diff view");
    assert!(
        html.contains("Submit"),
        "diff view does not name the changed element"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn vision_metrics_appear_in_trace_show() {
    let home = luna_home("metrics");
    let _ = std::fs::remove_dir_all(&home);
    let (snap, _) = run_vision(&home, &["snapshot", "--app", "FixtureApp", "--vision"]);
    let id = snapshot_id(&snap);
    let _ = run_vision(&home, &["click", &format!("@{id}:v1")]);
    let _ = run_vision(&home, &["click", &format!("@{id}:v4")]);
    let (trace, code) = run(&home, &["trace", "show"], &[]);
    assert_eq!(code, 0, "trace show failed: {trace}");
    let vision = trace
        .get("data")
        .and_then(|d| d.get("metrics"))
        .and_then(|m| m.get("per_app"))
        .and_then(|p| p.get("FixtureApp"))
        .and_then(|a| a.get("vision"))
        .expect("vision metrics in trace show");
    assert_eq!(vision.get("actions").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(vision.get("verified").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(
        vision
            .get("low_confidence_refusals")
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&home);
}
