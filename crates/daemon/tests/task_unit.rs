//! Task-loop tests, moved out of `task.rs` in the Phase 6
//! cleanup pass: same tests, as an integration test.

use std::path::PathBuf;
use std::sync::Arc;

use luna_desktop_core::dispatch;
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::InteractionPolicy;
use luna_desktop_daemon::task::{TaskFile, TaskRunOptions, run_task};

fn tmp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("luna-task-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn sample_file() -> TaskFile {
    serde_json::from_value(serde_json::json!({
        "name": "fixture-smoke",
        "steps": [
            {"kind": "snapshot", "app": "FixtureApp"},
            {"kind": "action", "command": "click", "ref": "@last:e1"},
            {"kind": "action", "command": "type", "ref": "@last:e2", "value": "Tillie"},
            {"kind": "action", "command": "check", "ref": "@last:e3"},
            {"kind": "verify", "ref": "@last:e2", "expect": {"value": "Tillie"}},
            {"kind": "verify", "ref": "@last:e3", "expect": {"checked": true}},
            {"kind": "wait", "ms": 10}
        ]
    }))
    .expect("sample task")
}

#[test]
fn sample_task_runs_on_mock() {
    let root = tmp_root("sample");
    let adapter = MockAdapter::new_with_root(&root);
    let report = run_task(
        &adapter,
        &root,
        &sample_file(),
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root)),
            false,
        ),
    );
    assert!(
        report.ok,
        "task failed: {}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    assert_eq!(report.steps.len(), 7);
    assert!(report.steps.iter().all(|s| s.ok));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unsafe_step_stops_task_with_full_trace() {
    let root = tmp_root("unsafe");
    let adapter = MockAdapter::new_with_root(&root);
    let file: TaskFile = serde_json::from_value(serde_json::json!({
        "name": "bad",
        "steps": [
            {"kind": "snapshot", "app": "FixtureApp"},
            {"kind": "action", "command": "click", "ref": "@last:e99", "retry": "unsafe"},
            {"kind": "action", "command": "click", "ref": "@last:e1"}
        ]
    }))
    .expect("task");
    let report = run_task(
        &adapter,
        &root,
        &file,
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root)),
            false,
        ),
    );
    assert!(!report.ok);
    assert_eq!(report.stopped_at, Some(1));
    assert_eq!(report.steps.len(), 2);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn mid_task_stale_ref_recovers() {
    let root = tmp_root("stale");
    let adapter = Arc::new(MockAdapter::new_with_root(&root));
    // Task A captures a ref to Submit. Then the UI changes: the
    // app restarts (window pid changes), so task B's first click
    // deterministically hits STALE_REF. The runner must
    // re-snapshot, re-resolve by identity, and complete the click.
    let snap_file: TaskFile = serde_json::from_value(serde_json::json!({
        "name": "capture",
        "steps": [{"kind": "snapshot", "app": "FixtureApp"}]
    }))
    .expect("task");
    let snap_report = run_task(
        adapter.as_ref(),
        &root,
        &snap_file,
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root)),
            false,
        ),
    );
    assert!(snap_report.ok);
    let snapshot_id = snap_report.steps[0]
        .result
        .as_ref()
        .and_then(|d| d.get("snapshot_id"))
        .and_then(|v| v.as_str())
        .expect("snapshot id")
        .to_string();
    // Simulate an app restart mid-task: the window pid changes,
    // so the captured ref goes stale (pid mismatch) while the
    // element identity is unchanged. The runner must re-snapshot
    // and re-resolve by identity to recover — deterministically,
    // with no timing involved.
    adapter.set_window_pid(4243);
    let file: TaskFile = serde_json::from_value(serde_json::json!({
            "name": "stale-recovery",
            "steps": [
                {"kind": "action", "command": "click", "ref": format!("@{snapshot_id}:e1"), "timeout_ms": 5000}
            ]
        }))
        .expect("task");
    let report = run_task(
        adapter.as_ref(),
        &root,
        &file,
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root)),
            false,
        ),
    );
    assert!(
        report.ok,
        "stale recovery failed: {}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    assert!(
        report.steps[0].recovered,
        "click step should report recovered=true"
    );
    assert!(report.steps[0].attempts > 1, "click should have retried");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn high_risk_step_stops_task_without_approval() {
    // The task loop is a full surface: a high-risk step without
    // an approval id is POLICY_DENIED and stops the task.
    let root = tmp_root("policy-task");
    let adapter = MockAdapter::new_with_root(&root);
    let file: TaskFile = serde_json::from_value(serde_json::json!({
        "name": "risky",
        "steps": [
            {"kind": "snapshot", "app": "FixtureApp"},
            {"kind": "action", "command": "clipboard-set", "value": "secret"}
        ]
    }))
    .expect("task");
    let report = run_task(
        &adapter,
        &root,
        &file,
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root)),
            false,
        ),
    );
    assert!(!report.ok, "task with an unapproved step must fail");
    assert_eq!(report.stopped_at, Some(1));
    let code = report.steps[1]
        .error
        .as_ref()
        .and_then(|e| e.get("code"))
        .and_then(|v| v.as_str());
    assert_eq!(code, Some("POLICY_DENIED"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn high_risk_step_proceeds_with_approval_id() {
    let root = tmp_root("policy-task-ok");
    let adapter = MockAdapter::new_with_root(&root);
    // Mint a pending approval id with one unapproved call.
    let engine = std::sync::Arc::new(luna_desktop_policy::PolicyEngine::load(&root));
    let ctx = dispatch::Context {
        adapter: &adapter,
        root: root.clone(),
        policy: InteractionPolicy::headless(),
        session_id: None,
        mock: true,
        daemon_mode: true,
        engine: std::sync::Arc::clone(&engine),
        dry_run: false,
        approval_id: None,
        approver: None,
        agent_id: None,
    };
    let (env, _) = dispatch::dispatch(&ctx, "clipboard-set", &["--value".into(), "x".into()]);
    let approval_id = env
        .error
        .as_ref()
        .and_then(|e| e.details.as_ref())
        .and_then(|d| d.get("approval_id"))
        .and_then(|v| v.as_str())
        .expect("pending approval id")
        .to_string();
    let file: TaskFile = serde_json::from_value(serde_json::json!({
            "name": "risky-ok",
            "steps": [
                {"kind": "snapshot", "app": "FixtureApp"},
                {"kind": "action", "command": "clipboard-set", "value": "hello", "approval_id": approval_id}
            ]
        }))
        .expect("task");
    let report = run_task(
        &adapter,
        &root,
        &file,
        TaskRunOptions::new(
            InteractionPolicy::headless(),
            None,
            true,
            true,
            engine,
            false,
        ),
    );
    assert!(
        report.ok,
        "task with an approved step must pass: {}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    let _ = std::fs::remove_dir_all(&root);
}
