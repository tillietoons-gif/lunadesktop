//! Phase 6 tests: record -> replay round trip on the mock
//! adapter (including an honest failure when the mock tree
//! changed), skills generation, doctor output on this headless
//! VM, and migration-guide accuracy (61 commands, 75 MCP tools).

use std::process::Command;

use serde_json::Value;

fn luna_home(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("luna-phase6-{}-{tag}", std::process::id()))
}

fn run(home: &std::path::Path, args: &[&str], mock: bool) -> (Value, i32) {
    run_env(home, args, mock, &[])
}

fn run_env(
    home: &std::path::Path,
    args: &[&str],
    mock: bool,
    extra_env: &[(&str, &str)],
) -> (Value, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_luna-desktop"));
    cmd.env("LUNA_DESKTOP_HOME", home);
    if mock {
        cmd.env("LUNA_DESKTOP_MOCK", "1");
    }
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd.env_remove("DISPLAY");
    cmd.env_remove("WAYLAND_DISPLAY");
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

fn sample_task_path() -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("sample-task.json")
        .to_string_lossy()
        .to_string()
}

fn no_subscribe_fixture() -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("fixture-app-no-subscribe.json")
        .to_string_lossy()
        .to_string()
}

/// Record the sample task, then replay the recorded script in a
/// fresh home: every step passes.
#[test]
fn record_sample_task_then_replay_passes() {
    let record_home = luna_home("record");
    let _ = std::fs::remove_dir_all(&record_home);
    let (started, code) = run(
        &record_home,
        &[
            "record",
            "start",
            "--name",
            "sample-task",
            "--app",
            "FixtureApp",
        ],
        true,
    );
    assert_eq!(code, 0, "record start failed: {started}");
    let (task, code) = run(
        &record_home,
        &["task", "run", "--steps", &sample_task_path()],
        true,
    );
    assert_eq!(code, 0, "sample task failed: {task}");
    assert_eq!(
        task.get("ok").and_then(|v| v.as_bool()),
        Some(true),
        "sample task not ok: {task}"
    );
    let (stopped, code) = run(&record_home, &["record", "stop"], true);
    assert_eq!(code, 0, "record stop failed: {stopped}");
    assert_eq!(
        stopped
            .get("data")
            .and_then(|d| d.get("steps"))
            .and_then(|v| v.as_u64()),
        Some(7),
        "recorded script should have the sample task's 7 steps: {stopped}"
    );
    // The recorded script is readable, editable JSON with
    // identity steps — never snapshot refs.
    let script_path = record_home.join("recordings").join("sample-task.json");
    let script = std::fs::read_to_string(&script_path).expect("read recorded script");
    assert!(
        script.contains("\"kind\": \"action\""),
        "script has no action steps"
    );
    assert!(
        script.contains("\"identity\""),
        "script steps lack identities"
    );
    assert!(
        !script.contains("@last"),
        "script must not contain @last refs"
    );
    assert!(
        !script.contains("\"ref\":"),
        "script must not contain snapshot refs"
    );
    // Replay in a fresh home (fresh mock tree): all steps pass.
    let replay_home = luna_home("replay");
    let _ = std::fs::remove_dir_all(&replay_home);
    std::fs::create_dir_all(replay_home.join("recordings")).expect("recordings dir");
    std::fs::copy(
        &script_path,
        replay_home.join("recordings").join("sample-task.json"),
    )
    .expect("copy script");
    let (replay, code) = run(&replay_home, &["replay", "sample-task"], true);
    assert_eq!(code, 0, "replay failed: {replay}");
    assert_eq!(
        replay.get("ok").and_then(|v| v.as_bool()),
        Some(true),
        "replay not ok: {replay}"
    );
    let steps = replay
        .get("data")
        .and_then(|d| d.get("report"))
        .and_then(|r| r.get("steps"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(steps.len(), 7, "replay should report 7 steps");
    assert!(
        steps
            .iter()
            .all(|s| s.get("ok").and_then(|v| v.as_bool()) == Some(true)),
        "every replay step must pass: {replay}"
    );
    let _ = std::fs::remove_dir_all(&record_home);
    let _ = std::fs::remove_dir_all(&replay_home);
}

/// Replay against a changed mock tree (Subscribe removed) fails
/// honestly: it stops at the check step with ELEMENT_NOT_FOUND,
/// naming the missing identity — a UI regression caught, not hidden.
#[test]
fn replay_against_changed_tree_fails_honestly() {
    let record_home = luna_home("regress-record");
    let _ = std::fs::remove_dir_all(&record_home);
    let (_, code) = run(
        &record_home,
        &[
            "record",
            "start",
            "--name",
            "sample-task",
            "--app",
            "FixtureApp",
        ],
        true,
    );
    assert_eq!(code, 0);
    let (_, code) = run(
        &record_home,
        &["task", "run", "--steps", &sample_task_path()],
        true,
    );
    assert_eq!(code, 0);
    let (_, code) = run(&record_home, &["record", "stop"], true);
    assert_eq!(code, 0);
    let script_path = record_home.join("recordings").join("sample-task.json");
    // Fresh home, but the app changed: no Subscribe checkbox.
    let replay_home = luna_home("regress-replay");
    let _ = std::fs::remove_dir_all(&replay_home);
    std::fs::create_dir_all(replay_home.join("recordings")).expect("recordings dir");
    std::fs::copy(
        &script_path,
        replay_home.join("recordings").join("sample-task.json"),
    )
    .expect("copy script");
    let fixture = no_subscribe_fixture();
    let (replay, code) = run_env(
        &replay_home,
        &["replay", "sample-task"],
        true,
        &[("LUNA_DESKTOP_MOCK_FIXTURE", fixture.as_str())],
    );
    assert_eq!(code, 1, "replay against a changed tree must fail: {replay}");
    assert_eq!(
        replay.get("ok").and_then(|v| v.as_bool()),
        Some(false),
        "replay must report ok=false: {replay}"
    );
    let report = replay
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.get("report"))
        .cloned()
        .expect("replay failure must carry the step report");
    assert_eq!(
        report.get("stopped_at").and_then(|v| v.as_u64()),
        Some(3),
        "replay must stop at the check step (index 3): {report}"
    );
    let failing = report
        .get("steps")
        .and_then(|s| s.as_array())
        .and_then(|steps| steps.get(3))
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        failing.get("ok").and_then(|v| v.as_bool()),
        Some(false),
        "the check step must fail: {failing}"
    );
    let error = failing.get("error").cloned().unwrap_or(Value::Null);
    assert_eq!(
        error.get("code").and_then(|v| v.as_str()),
        Some("ELEMENT_NOT_FOUND"),
        "the missing element must report ELEMENT_NOT_FOUND: {error}"
    );
    assert!(
        error
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("Subscribe"),
        "the error must name the missing identity: {error}"
    );
    let _ = std::fs::remove_dir_all(&record_home);
    let _ = std::fs::remove_dir_all(&replay_home);
}

/// Replay is not a side door: with FixtureApp denied in the
/// policy file, the replayed snapshot step is POLICY_DENIED.
#[test]
fn replay_goes_through_policy() {
    let home = luna_home("replay-policy");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("recordings")).expect("recordings dir");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("recorded-sample-task.json");
    std::fs::copy(script, home.join("recordings").join("sample-task.json")).expect("copy script");
    std::fs::write(
        home.join("policy.toml"),
        "version = 1\n[deny]\napps = [\"FixtureApp\"]\n",
    )
    .expect("write policy");
    let (replay, code) = run(&home, &["replay", "sample-task"], true);
    assert_eq!(code, 1, "denied replay must fail: {replay}");
    let report = replay
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.get("report"))
        .cloned()
        .expect("denied replay must carry the step report");
    let first = report
        .get("steps")
        .and_then(|s| s.as_array())
        .and_then(|steps| steps.first())
        .cloned()
        .unwrap_or(Value::Null);
    let error = first.get("error").cloned().unwrap_or(Value::Null);
    assert_eq!(
        error.get("code").and_then(|v| v.as_str()),
        Some("POLICY_DENIED"),
        "the first step must be POLICY_DENIED: {error}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// Replay dry-run reports what would happen without acting: the
/// mock tree on disk still has no typed value afterwards.
#[test]
fn replay_dry_run_does_not_act() {
    let home = luna_home("replay-dryrun");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("recordings")).expect("recordings dir");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("recorded-sample-task.json");
    std::fs::copy(script, home.join("recordings").join("sample-task.json")).expect("copy script");
    let (replay, code) = run(&home, &["replay", "--dry-run", "sample-task"], true);
    assert_eq!(code, 0, "dry-run replay failed: {replay}");
    assert_eq!(
        replay
            .get("data")
            .and_then(|d| d.get("dry_run"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "dry-run replay must report dry_run=true: {replay}"
    );
    let tree = std::fs::read_to_string(home.join("mock-tree.json")).unwrap_or_default();
    assert!(
        !tree.contains("Tillie"),
        "dry-run replay must not type into the tree: {tree}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// Skills generation against the mock FixtureApp: a versioned
/// markdown skill with the main flow, stable identities, and the
/// policy sentence.
#[test]
fn skills_generate_for_fixture_app() {
    let home = luna_home("skills");
    let _ = std::fs::remove_dir_all(&home);
    let (generated, code) = run(
        &home,
        &[
            "skills",
            "generate",
            "--app",
            "FixtureApp",
            "--version",
            "1.0",
        ],
        true,
    );
    assert_eq!(code, 0, "skills generate failed: {generated}");
    let data = generated.get("data").cloned().unwrap_or(Value::Null);
    assert_eq!(data.get("app").and_then(|v| v.as_str()), Some("FixtureApp"));
    assert_eq!(data.get("version").and_then(|v| v.as_str()), Some("1.0"));
    assert_eq!(
        data.get("elements").and_then(|v| v.as_u64()),
        Some(3),
        "FixtureApp has 3 addressable elements: {data}"
    );
    let path = home.join("skills").join("FixtureApp").join("1.0.md");
    assert!(
        path.exists(),
        "versioned skill file must exist: {}",
        path.display()
    );
    assert!(
        home.join("skills")
            .join("FixtureApp")
            .join("latest.md")
            .exists(),
        "latest.md copy must exist"
    );
    let text = std::fs::read_to_string(&path).expect("read skill");
    assert!(text.contains("FixtureApp — Luna Desktop skill"));
    assert!(text.contains("Submit"), "skill must name the Submit button");
    assert!(
        text.contains("Subscribe"),
        "skill must name the Subscribe checkbox"
    );
    assert!(
        text.contains("A skill never bypasses policy or identity proof"),
        "skill must carry the policy sentence"
    );
    assert!(
        text.contains("No keyboard shortcuts were observed"),
        "skill must be honest that no shortcuts were observed"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// Doctor on this headless VM (no mock): honestly reports
/// denied accessibility and no D-Bus bus — never a fake ok.
#[test]
fn doctor_reports_headless_vm_honestly() {
    let home = luna_home("doctor");
    let _ = std::fs::remove_dir_all(&home);
    let (doctor, code) = run(&home, &["doctor"], false);
    assert_eq!(code, 0, "doctor failed: {doctor}");
    assert_eq!(
        doctor
            .get("data")
            .and_then(|d| d.get("overall"))
            .and_then(|v| v.as_str()),
        Some("fail"),
        "doctor overall must be fail on this headless VM: {doctor}"
    );
    let checks = doctor
        .get("data")
        .and_then(|d| d.get("checks"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(checks.len() >= 9, "doctor must run at least 9 checks");
    let status_of = |id: &str| {
        checks
            .iter()
            .find(|c| c.get("id").and_then(|v| v.as_str()) == Some(id))
            .and_then(|c| c.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(status_of("accessibility"), "fail");
    assert_eq!(status_of("display"), "fail");
    assert_eq!(status_of("dbus"), "fail");
    assert_eq!(status_of("atspi"), "fail");
    // Every failing check names a fix.
    for check in &checks {
        if check.get("status").and_then(|v| v.as_str()) == Some("fail") {
            assert!(
                check
                    .get("fix")
                    .and_then(|v| v.as_str())
                    .is_some_and(|f| !f.is_empty()),
                "failing check must suggest a fix: {check}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Relay checks (R0, failing checks first): doctor must report the
/// four relay checks, honestly — encoder ok (ffmpeg + libx264 are
/// really installed), capture/viewer/test-desktop failing in this
/// headless test env (no DISPLAY, no relay session, temp state
/// root with no test-desktop pid file).
#[test]
fn doctor_reports_relay_checks_honestly() {
    let home = luna_home("doctor-relay");
    let _ = std::fs::remove_dir_all(&home);
    let (doctor, code) = run(&home, &["doctor"], false);
    assert_eq!(code, 0, "doctor failed: {doctor}");
    let checks = doctor
        .get("data")
        .and_then(|d| d.get("checks"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        checks.len() >= 13,
        "doctor must run at least 13 checks: {doctor}"
    );
    let status_of = |id: &str| {
        checks
            .iter()
            .find(|c| c.get("id").and_then(|v| v.as_str()) == Some(id))
            .and_then(|c| c.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(status_of("relay_capture"), "fail");
    assert_eq!(status_of("relay_encoder"), "ok");
    assert_eq!(status_of("relay_viewer"), "fail");
    assert_eq!(status_of("relay_test_desktop"), "fail");
    let _ = std::fs::remove_dir_all(&home);
}

/// Migration guide accuracy: the guide's headline counts must
/// match the code — 61 commands, 75 MCP tools.
#[test]
fn migration_guide_counts_match_code() {
    assert_eq!(
        luna_desktop_core::commands::COMMANDS.len(),
        61,
        "the CLI must have 61 commands"
    );
    let leaves: usize = luna_desktop_core::commands::GROUP_COMMANDS
        .iter()
        .map(|group| luna_desktop_core::commands::group_leaves(group).len())
        .sum();
    assert_eq!(leaves, 19, "group leaves must total 19");
    let tools = (61 - luna_desktop_core::commands::GROUP_COMMANDS.len()) + leaves;
    assert_eq!(tools, 75, "MCP tools must total 75");
    let guide = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("MIGRATION.md"),
    )
    .expect("read docs/MIGRATION.md");
    assert!(
        guide.contains("61 commands"),
        "guide must state 61 commands"
    );
    assert!(guide.contains("75"), "guide must state 75 MCP tools");
    assert!(
        guide.contains("2.6"),
        "guide must name the original envelope 2.6"
    );
    assert!(guide.contains("1.0"), "guide must name our envelope 1.0");
    assert!(
        guide.contains("~/.agent-desktop"),
        "guide must name the original state root"
    );
    assert!(
        guide.contains("~/.luna-desktop"),
        "guide must name our state root"
    );
    assert!(guide.contains("ld_"), "guide must name the ld_ FFI prefix");
    assert!(guide.contains("ad_"), "guide must name the ad_ FFI prefix");
}
