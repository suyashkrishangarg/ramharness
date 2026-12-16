//! The agent loop through the real session actor, dispatcher and log, with a
//! scripted model so the test needs no network.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;

use pretty_assertions::assert_eq;
use ram_agent::AgentLoop;
use ram_agent::ModelClient;
use ram_agent::ModelReply;
use ram_agent::ModelRequest;
use ram_agent::ModelToolCall;
use ram_agent::Profile;
use ram_agent::ProfileKind;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TokenUsage;
use ram_core::TurnStatus;
use ram_events::kinds;
use ram_events::segment::replay_session;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use tokio_util::sync::CancellationToken;

/// Returns scripted replies in order and records every request.
struct ScriptedModel {
    replies: Mutex<VecDeque<ModelReply>>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

impl ModelClient for ScriptedModel {
    fn name(&self) -> &str {
        "scripted"
    }

    fn model(&self) -> &str {
        "script"
    }

    fn complete(
        &self,
        request: ModelRequest,
        _stream: StreamTarget,
        _cancel: CancellationToken,
    ) -> ModelFuture {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request);
        let reply = self
            .replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        Box::pin(async move {
            reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))
        })
    }
}

fn call(id: &str, name: &str, arguments: &str) -> ModelToolCall {
    ModelToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
    }
}

fn tools_reply(calls: Vec<ModelToolCall>) -> ModelReply {
    ModelReply {
        tool_calls: calls,
        usage: TokenUsage {
            input_tokens: 100,
            output_tokens: 10,
        },
        cached_input_tokens: 80,
        ..ModelReply::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_reads_edits_and_answers_with_every_call_logged_before_it_runs() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("greet.txt"), "hello world\n").expect("seed");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );

    let path = workspace.path().join("greet.txt");
    let path_json = serde_json::to_string(&path.to_string_lossy()).expect("path");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            // Step 1: a read, a malformed call and a tool the profile lacks.
            tools_reply(vec![
                call("c1", "read", &format!("{{\"path\":{path_json}}}")),
                call("c2", "read", "{not json"),
                call("c3", "web_fetch", "{}"),
            ]),
            // Step 2: edit the file.
            tools_reply(vec![call(
                "c4",
                "edit",
                &format!(
                    "{{\"path\":{path_json},\"old_string\":\"hello world\",\"new_string\":\"hello ramharness\"}}"
                ),
            )]),
            // Step 3: answer.
            ModelReply {
                text: "Changed the greeting.".to_string(),
                usage: TokenUsage {
                    input_tokens: 150,
                    output_tokens: 5,
                },
                ..ModelReply::default()
            },
        ])),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);

    let config = SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("agent-loop");
    let session = SessionActor::spawn(config).expect("spawn");
    let summary = session
        .prompt("change the greeting")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed);
    assert_eq!(summary.message, "Changed the greeting.");
    assert_eq!(summary.usage.input_tokens, 350);
    assert_eq!(
        std::fs::read_to_string(&path)
            .expect("file")
            .replace("\r\n", "\n"),
        "hello ramharness\n"
    );

    // The model saw tool results, including remedies for the two bad calls,
    // and a meter line.
    let requests = requests.lock().expect("lock");
    assert_eq!(requests.len(), 3);
    let second: Vec<String> = requests[1]
        .messages
        .iter()
        .map(|m| m.content.clone())
        .collect();
    let joined = second.join("\n");
    assert!(
        joined.contains("hello world"),
        "read output missing: {joined}"
    );
    assert!(joined.contains("invalid_arguments"), "{joined}");
    assert!(joined.contains("unknown_tool"), "{joined}");
    assert!(joined.contains("[meter] step 1/"), "{joined}");

    // Every executed call has tool.started before its result; refused calls
    // never get tool.started.
    let replay = replay_session(sessions.path().join("agent-loop"), false).expect("replay");
    let tool_events: Vec<(String, String)> = replay
        .events
        .iter()
        .filter(|event| event.kind.starts_with("tool."))
        .map(|event| {
            (
                event.kind.clone(),
                event.payload["call_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = [
        (kinds::TOOL_STARTED, "c1"),
        (kinds::TOOL_FAILED, "c2"),
        (kinds::TOOL_FAILED, "c3"),
        (kinds::TOOL_COMPLETED, "c1"),
        (kinds::TOOL_STARTED, "c4"),
        (kinds::TOOL_COMPLETED, "c4"),
    ]
    .iter()
    .map(|(kind, id)| (kind.to_string(), id.to_string()))
    .collect();
    assert_eq!(tool_events, expected);
    let model_calls = replay
        .events
        .iter()
        .filter(|event| event.kind == kinds::MODEL_CALL)
        .count();
    assert_eq!(model_calls, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_outside_the_workspace_is_denied_without_running() {
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let sessions = tempfile::tempdir().expect("sessions");
    let target = outside.path().join("secret.txt");
    std::fs::write(&target, "x").expect("seed");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let target_json = serde_json::to_string(&target.to_string_lossy()).expect("path");
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call(
                "w1",
                "edit",
                &format!("{{\"path\":{target_json},\"old_string\":\"x\",\"new_string\":\"y\"}}"),
            )]),
            ModelReply {
                text: "Could not.".to_string(),
                ..ModelReply::default()
            },
        ])),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("deny"),
    )
    .expect("spawn");
    let summary = session
        .prompt("edit it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed);
    assert_eq!(std::fs::read_to_string(&target).expect("file"), "x");
    let replay = replay_session(sessions.path().join("deny"), false).expect("replay");
    assert!(
        replay
            .events
            .iter()
            .all(|event| event.kind != kinds::TOOL_STARTED)
    );
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.kind == kinds::TOOL_DENIED || event.kind == kinds::TOOL_FAILED)
    );
}
