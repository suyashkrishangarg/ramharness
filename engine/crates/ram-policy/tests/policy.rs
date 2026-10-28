//! End-to-end policy and approval tests.
//!
//! These drive the real `ToolDispatcher`: a plan is prepared, the policy
//! engine decides, an approval is registered and resolved, and the approved
//! (possibly edited) arguments are prepared again before execution. The point
//! is that edited arguments are revalidated, not trusted.

use std::sync::Arc;
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

use pretty_assertions::assert_eq;
use ram_policy::ApprovalDecision;
use ram_policy::ApprovalError;
use ram_policy::ApprovalOutcome;
use ram_policy::ApprovalRegistry;
use ram_policy::ApprovalRequest;
use ram_policy::Decision;
use ram_policy::PermissionMode;
use ram_policy::PolicyConfig;
use ram_policy::PolicyEngine;
use ram_policy::PolicyRequest;
use ram_policy::ProjectTrust;
use ram_policy::Rule;
use ram_policy::RuleSet;
use ram_sandbox::LocalBackend;
use ram_tools::ResourceAccess;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;

fn dispatcher(temp: &tempfile::TempDir) -> ToolDispatcher {
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(temp.path(), &shells);
    policy.allow_unconfined = true;
    match ToolDispatcher::new(temp.path(), policy, Arc::new(LocalBackend::new())) {
        Ok(dispatcher) => dispatcher,
        Err(error) => panic!("dispatcher: {error:?}"),
    }
}

fn engine(temp: &tempfile::TempDir, mode: PermissionMode, rules: Vec<Rule>) -> PolicyEngine {
    match PolicyEngine::new(
        PolicyConfig::new(temp.path(), mode)
            .with_trust(ProjectTrust::Trusted)
            .with_rules(RuleSet::new(rules))
            .with_full_access(true),
    ) {
        Ok(engine) => engine,
        Err(error) => panic!("engine: {error:?}"),
    }
}

fn edit_call(arguments: serde_json::Value) -> ToolCall {
    ToolCall::new("call-1", "edit", arguments)
}

fn write(temp: &tempfile::TempDir, relative: &str, contents: &str) {
    if let Err(error) = std::fs::write(temp.path().join(relative), contents) {
        panic!("write: {error}");
    }
}

fn read(temp: &tempfile::TempDir, relative: &str) -> String {
    match std::fs::read_to_string(temp.path().join(relative)) {
        Ok(contents) => contents,
        Err(error) => panic!("read: {error}"),
    }
}

/// Consumes a policy request into an approval request.
fn approval_request(request: PolicyRequest, timeout: Duration) -> ApprovalRequest {
    let summary = request.summary();
    ApprovalRequest::new(
        request.call_id,
        request.tool,
        summary,
        request.arguments,
        timeout,
    )
}

#[test]
fn an_edited_approval_revalidates_and_runs_the_edited_arguments() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "hello\n");
    let tools = dispatcher(&temp);
    let engine = engine(&temp, PermissionMode::ReadOnly, Vec::new());

    let call = edit_call(json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "world"
    }));
    let plan = tools.prepare(&call).expect("prepare");
    let request = PolicyRequest::from_plan(&plan, call.arguments);
    let decision = engine.evaluate(&request);
    assert!(decision.requires_approval(), "{decision:?}");

    let registry = ApprovalRegistry::new();
    let id = registry
        .register(approval_request(request, Duration::from_secs(5)))
        .expect("register");
    let edited = json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "edited"
    });
    let outcome = registry
        .resolve(id, "owner", ApprovalDecision::approve_with(edited))
        .expect("resolve");
    assert!(matches!(
        outcome,
        ApprovalOutcome::Approved { edited: true, .. }
    ));

    let approved_arguments = outcome.approved_arguments().cloned().expect("arguments");
    let approved_call = edit_call(approved_arguments);
    let approved_plan = tools.prepare(&approved_call).expect("re-prepare");
    let result = tools.execute(approved_plan);

    assert!(result.ok, "{result:?}");
    assert_eq!(read(&temp, "a.txt"), "edited\n");
}

#[test]
fn an_edited_approval_cannot_reach_a_protected_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "hello\n");
    let tools = dispatcher(&temp);
    let engine = engine(&temp, PermissionMode::ReadOnly, Vec::new());

    let call = edit_call(json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "world"
    }));
    let plan = tools.prepare(&call).expect("prepare");
    let request = PolicyRequest::from_plan(&plan, call.arguments);
    assert!(engine.evaluate(&request).requires_approval());

    let registry = ApprovalRegistry::new();
    let id = registry
        .register(approval_request(request, Duration::from_secs(5)))
        .expect("register");
    let outcome = registry
        .resolve(
            id,
            "owner",
            ApprovalDecision::approve_with(json!({
                "path": ".git/config",
                "old_string": "hello",
                "new_string": "world"
            })),
        )
        .expect("resolve");
    let approved = outcome.approved_arguments().cloned().expect("arguments");

    let error = tools
        .prepare(&edit_call(approved))
        .expect_err("the protected path must be refused");

    assert_eq!(error.code.as_str(), "denied");
    assert!(error.message.contains("protected"));
    assert_eq!(read(&temp, "a.txt"), "hello\n");
}

#[test]
fn an_approval_timeout_fails_closed_and_nothing_runs() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "hello\n");
    let tools = dispatcher(&temp);
    let engine = engine(&temp, PermissionMode::ReadOnly, Vec::new());

    let call = edit_call(json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "world"
    }));
    let plan = tools.prepare(&call).expect("prepare");
    let request = PolicyRequest::from_plan(&plan, call.arguments);
    assert!(engine.evaluate(&request).requires_approval());

    let registry = ApprovalRegistry::new();
    let id = registry
        .register(approval_request(request, Duration::from_millis(40)))
        .expect("register");
    let outcome = registry.wait(id).expect("wait");

    assert_eq!(outcome, ApprovalOutcome::TimedOut);
    assert!(outcome.is_denied());
    assert_eq!(
        registry.resolve(id, "late-owner", ApprovalDecision::approve()),
        Err(ApprovalError::AlreadyResolved {
            id,
            outcome: ApprovalOutcome::TimedOut,
        })
    );
    assert_eq!(read(&temp, "a.txt"), "hello\n");
}

#[test]
fn deny_beats_ask_beats_allow_on_a_real_plan() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "hello\n");
    let tools = dispatcher(&temp);
    let call = edit_call(json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "world"
    }));
    let plan = tools.prepare(&call).expect("prepare");
    let request = PolicyRequest::from_plan(&plan, call.arguments);

    let allow = Rule::new(Decision::Allow).tool("edit");
    let ask = Rule::new(Decision::Ask).tool("edit");
    let deny = Rule::new(Decision::Deny).tool("edit");

    let allow_engine = engine(&temp, PermissionMode::ReadOnly, vec![allow.clone()]);
    assert!(allow_engine.evaluate(&request).is_allowed());

    let ask_engine = engine(
        &temp,
        PermissionMode::ReadOnly,
        vec![allow.clone(), ask.clone()],
    );
    assert!(ask_engine.evaluate(&request).requires_approval());

    let deny_engine = engine(&temp, PermissionMode::ReadOnly, vec![allow, ask, deny]);
    assert!(deny_engine.evaluate(&request).is_denied());
}

#[test]
fn two_clients_resolve_one_approval_once() {
    let registry = Arc::new(ApprovalRegistry::new());
    let id = registry
        .register(ApprovalRequest::with_default_timeout(
            "call-1",
            "bash",
            "run `cargo test`",
            json!({ "command": "cargo test" }),
        ))
        .expect("register");
    let barrier = Arc::new(Barrier::new(3));

    let mut handles = Vec::new();
    for client in ["client-a", "client-b"] {
        let registry = Arc::clone(&registry);
        let barrier = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            barrier.wait();
            registry.resolve(id, client, ApprovalDecision::approve())
        }));
    }
    barrier.wait();

    let mut winners = 0usize;
    let mut losers = 0usize;
    for handle in handles {
        match handle.join().expect("client") {
            Ok(ApprovalOutcome::Approved { .. }) => winners += 1,
            Err(ApprovalError::AlreadyResolved { .. }) => losers += 1,
            other => panic!("unexpected result: {other:?}"),
        }
    }
    assert_eq!(winners, 1);
    assert_eq!(losers, 1);

    let first = registry.wait(id).expect("wait");
    let second = registry.wait(id).expect("wait again");
    assert_eq!(first, second);
    assert!(first.is_approved());
}

#[test]
fn a_prepared_shell_plan_carries_its_command_and_summary() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let shells = ShellInventory::discover();
    if shells.shell_for("bash").is_none() {
        // No usable bash on this host; the command parser is covered by unit
        // tests and the policy decision does not depend on the binary.
        return;
    }
    let call = ToolCall::new(
        "call-1",
        "bash",
        json!({ "command": "cargo test --all", "timeout_ms": 10000 }),
    );
    let plan = tools.prepare(&call).expect("prepare");
    let request = PolicyRequest::from_plan(&plan, call.arguments);

    assert_eq!(request.class, ram_tools::ToolClass::Exec);
    let command = request.command.as_ref().expect("command");
    assert_eq!(
        command.tokens,
        vec!["cargo".to_string(), "test".to_string(), "--all".to_string()]
    );
    assert!(!command.compound);
    assert_eq!(request.summary(), "run `cargo test --all`");
}

#[test]
fn a_protected_path_is_denied_before_the_mode_baseline() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let call = edit_call(json!({
        "path": "a.txt",
        "old_string": "hello",
        "new_string": "world"
    }));
    let plan = tools.prepare(&call).expect("prepare");
    // Rebuild the request as a write to `.git/config`, which the dispatcher
    // would refuse, to prove the engine denies it independently as well.
    let mut request = PolicyRequest::from_plan(&plan, call.arguments);
    request.resources = vec![ram_tools::Resource::path(
        temp.path().join(".git").join("config"),
        ResourceAccess::Write,
    )];
    let engine = engine(
        &temp,
        PermissionMode::DangerFullAccess,
        vec![Rule::new(Decision::Allow).path("**")],
    );
    let decision = engine.evaluate(&request);
    assert!(decision.is_denied());
    assert!(decision.reason.contains("protected path"));
}
