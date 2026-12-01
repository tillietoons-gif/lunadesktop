//! Dispatch policy tests, moved out of `dispatch.rs` in the
//! Phase 6 cleanup pass: same tests, as an integration test.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use luna_desktop_core::PlatformAdapter;
use luna_desktop_core::dispatch::{Context, dispatch};
use luna_desktop_core::error::Envelope;
use luna_desktop_core::mock::MockAdapter;
use luna_desktop_core::policy::{InteractionPolicy, PolicyEngine};
use luna_desktop_policy::{ApprovalDecision, ApprovalRequest};

fn tmp_root(tag: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("luna-dispatch-policy-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::create_dir_all(&root);
    root
}

fn write_policy(root: &Path, text: &str) {
    luna_desktop_policy::write_private(
        &luna_desktop_policy::file::policy_path(root),
        text.as_bytes(),
    )
    .expect("write policy");
}

/// Build a dispatch context over the mock adapter.
fn ctx<'a>(
    adapter: &'a dyn PlatformAdapter,
    root: &'a Path,
    engine: Arc<PolicyEngine>,
) -> Context<'a> {
    Context {
        adapter,
        root: root.to_path_buf(),
        policy: InteractionPolicy::headless(),
        session_id: None,
        mock: true,
        daemon_mode: false,
        engine,
        dry_run: false,
        approval_id: None,
        approver: None,
        agent_id: None,
    }
}

fn err_code(envelope: &Envelope) -> Option<&str> {
    envelope.error.as_ref().map(|e| e.code.as_str())
}

fn snapshot_id(envelope: &Envelope) -> String {
    envelope
        .data
        .as_ref()
        .and_then(|d| d.get("snapshot_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn approve_once(_req: &ApprovalRequest) -> ApprovalDecision {
    ApprovalDecision::Once
}

fn approve_session(_req: &ApprovalRequest) -> ApprovalDecision {
    ApprovalDecision::Session
}

fn deny_all(_req: &ApprovalRequest) -> ApprovalDecision {
    ApprovalDecision::Deny
}

#[test]
fn deny_app_blocks_snapshot_and_click() {
    let root = tmp_root("deny-app");
    let adapter = MockAdapter::new_with_root(&root);
    // Capture a ref under the default policy first.
    let engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    let (snap, code) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    assert_eq!(code, 0, "snapshot failed: {}", snap.to_json());
    let id = snapshot_id(&snap);
    // Now deny FixtureApp in the policy file and reload.
    write_policy(&root, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    let denied_engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, denied_engine);
    let (env, exit) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    assert!(env.to_json().contains("FixtureApp"));
    let (env, exit) = dispatch(&context, "click", &[format!("@{id}:e1")]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    // Another app is unaffected by the deny: policy allows it
    // (the mock adapter then rejects the unknown app itself).
    let (env, exit) = dispatch(&context, "snapshot", &["--app".into(), "OtherApp".into()]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("APP_NOT_FOUND"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn high_risk_needs_approval_then_proceeds_with_id() {
    let root = tmp_root("approval-id");
    let adapter = MockAdapter::new_with_root(&root);
    let engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    let (env, exit) = dispatch(
        &context,
        "clipboard-set",
        &["--value".into(), "hello".into()],
    );
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    let approval_id = env
        .error
        .as_ref()
        .and_then(|e| e.details.as_ref())
        .and_then(|d| d.get("approval_id"))
        .and_then(|v| v.as_str())
        .expect("pending approval id")
        .to_string();
    // The same id cannot be spent on a different command.
    let (env, exit) = dispatch(
        &context,
        "clipboard-clear",
        &["--approval-id".into(), approval_id.clone()],
    );
    assert_eq!(
        exit,
        0,
        "clipboard-clear is medium, not high: {}",
        env.to_json()
    );
    // Second call with the id proceeds.
    let (env, exit) = dispatch(
        &context,
        "clipboard-set",
        &[
            "--value".into(),
            "hello".into(),
            "--approval-id".into(),
            approval_id.clone(),
        ],
    );
    assert_eq!(exit, 0, "approved call failed: {}", env.to_json());
    // The id is spent: it cannot be reused.
    let (env, exit) = dispatch(
        &context,
        "clipboard-set",
        &[
            "--value".into(),
            "hello".into(),
            "--approval-id".into(),
            approval_id,
        ],
    );
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    let (env, _) = dispatch(&context, "clipboard-get", &[]);
    assert_eq!(
        env.data
            .as_ref()
            .and_then(|d| d.get("text"))
            .and_then(|v| v.as_str()),
        Some("hello")
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn approver_once_session_and_deny() {
    let root = tmp_root("approver");
    let adapter = MockAdapter::new_with_root(&root);
    let engine = Arc::new(PolicyEngine::load(&root));
    // Approve once: this call proceeds, the next needs approval again.
    let mut context = ctx(&adapter, &root, Arc::clone(&engine));
    context.approver = Some(approve_once);
    let (env, exit) = dispatch(&context, "clipboard-set", &["--value".into(), "a".into()]);
    assert_eq!(exit, 0, "approve-once failed: {}", env.to_json());
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    let (env, exit) = dispatch(&context, "clipboard-set", &["--value".into(), "b".into()]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    // Approve for session: later calls pass without an approver.
    let mut context = ctx(&adapter, &root, Arc::clone(&engine));
    context.approver = Some(approve_session);
    let (env, exit) = dispatch(&context, "clipboard-set", &["--value".into(), "c".into()]);
    assert_eq!(exit, 0, "approve-session failed: {}", env.to_json());
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    let (env, exit) = dispatch(&context, "clipboard-set", &["--value".into(), "d".into()]);
    assert_eq!(exit, 0, "session grant did not stick: {}", env.to_json());
    // Deny at the prompt: the action does not run.
    let mut context = ctx(&adapter, &root, Arc::clone(&engine));
    context.approver = Some(deny_all);
    let (env, exit) = dispatch(&context, "open-system-surface", &["settings".into()]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dry_run_click_does_not_change_mock_state() {
    let root = tmp_root("dry-run");
    let adapter = MockAdapter::new_with_root(&root);
    let engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    let (snap, _) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    let id = snapshot_id(&snap);
    let (env, exit) = dispatch(
        &context,
        "click",
        &[format!("@{id}:e1"), "--dry-run".into()],
    );
    assert_eq!(exit, 0, "dry-run click failed: {}", env.to_json());
    assert_eq!(
        env.data
            .as_ref()
            .and_then(|d| d.get("dry_run"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert!(
        env.data
            .as_ref()
            .and_then(|d| d.get("would_change"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("Submit"),
        "dry-run must name the target: {}",
        env.to_json()
    );
    // The mock state did not change: Submit is not activated.
    let (got, _) = dispatch(&context, "get", &[format!("@{id}:e1")]);
    assert_eq!(
        got.data
            .as_ref()
            .and_then(|d| d.get("element"))
            .and_then(|e| e.get("activated"))
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    // A denied action reports denied in dry-run too, not "would succeed".
    write_policy(&root, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    let denied_engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, denied_engine);
    let (env, exit) = dispatch(
        &context,
        "click",
        &[format!("@{id}:e1"), "--dry-run".into()],
    );
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn batch_cannot_bypass_policy() {
    let root = tmp_root("batch");
    let adapter = MockAdapter::new_with_root(&root);
    write_policy(&root, "version = 1\n[deny]\napps = [\"FixtureApp\"]\n");
    let engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, engine);
    let batch_path = root.join("batch.json");
    std::fs::write(
            &batch_path,
            r#"[{"command": "snapshot", "args": ["--app", "FixtureApp"]}, {"command": "status", "args": []}]"#,
        )
        .expect("write batch");
    let (env, exit) = dispatch(
        &context,
        "batch",
        &["--file".into(), batch_path.to_string_lossy().into_owned()],
    );
    assert_eq!(exit, 0, "batch failed: {}", env.to_json());
    let results = env
        .data
        .as_ref()
        .and_then(|d| d.get("results"))
        .and_then(|v| v.as_array())
        .expect("results");
    assert_eq!(results.len(), 2);
    assert_eq!(
        results[0]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str()),
        Some("POLICY_DENIED"),
        "denied app inside batch must be POLICY_DENIED: {}",
        results[0]
    );
    assert_eq!(
        results[1].get("ok").and_then(|v| v.as_bool()),
        Some(true),
        "status inside batch must still run"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn read_only_session_blocks_actions() {
    let root = tmp_root("read-only");
    let adapter = MockAdapter::new_with_root(&root);
    let engine = Arc::new(PolicyEngine::load_for(&root, None, true));
    let context = ctx(&adapter, &root, engine);
    let (snap, exit) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    assert_eq!(
        exit,
        0,
        "snapshot must run in read-only mode: {}",
        snap.to_json()
    );
    let id = snapshot_id(&snap);
    let (env, exit) = dispatch(&context, "click", &[format!("@{id}:e1")]);
    assert_eq!(exit, 1);
    assert_eq!(err_code(&env), Some("POLICY_DENIED"));
    assert!(env.to_json().contains("read-only"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pause_gate_refuses_actions_but_allows_observations() {
    let root = tmp_root("pause-gate");
    let adapter = MockAdapter::new_with_root(&root);
    let engine = Arc::new(PolicyEngine::load(&root));
    let context = ctx(&adapter, &root, Arc::clone(&engine));
    // Snapshot first (observation, works unpaused) to get a ref.
    let (snap, _) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    assert!(snap.ok, "snapshot must work: {}", snap.to_json());
    let id = snapshot_id(&snap);
    assert!(!id.is_empty());
    // Pause (as the relay host/viewer would).
    luna_desktop_core::pause::set_paused(&root, true, "viewer:test");
    // An action is refused at the choke point, with a plain reason.
    let (clicked, code) = dispatch(&context, "click", &[format!("@{id}:e1")]);
    assert!(!clicked.ok, "click while paused must fail");
    assert_eq!(code, 1);
    assert_eq!(err_code(&clicked), Some("ACTION_FAILED"));
    assert!(
        clicked.to_json().contains("paused"),
        "the refusal must say Luna is paused: {}",
        clicked.to_json()
    );
    // Observations still work while paused.
    let (snap2, _) = dispatch(&context, "snapshot", &["--app".into(), "FixtureApp".into()]);
    assert!(
        snap2.ok,
        "snapshot while paused must still work: {}",
        snap2.to_json()
    );
    // Resume: the same click now works.
    luna_desktop_core::pause::set_paused(&root, false, "");
    let (clicked, _) = dispatch(&context, "click", &[format!("@{id}:e1")]);
    assert!(
        clicked.ok,
        "click after resume must work: {}",
        clicked.to_json()
    );
    let _ = std::fs::remove_dir_all(&root);
}
