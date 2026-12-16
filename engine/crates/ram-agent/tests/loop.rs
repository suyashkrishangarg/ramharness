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
        (kinds::TOOL_COMPLETED, "c1"),
        (kinds::TOOL_FAILED, "c2"),
        (kinds::TOOL_FAILED, "c3"),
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

#[tokio::test(flavor = "multi_thread")]
async fn the_next_turn_and_a_resume_see_earlier_tool_steps() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("note.txt"), "remember 42\n").expect("seed");
    let path = workspace.path().join("note.txt");
    let path_json = serde_json::to_string(&path.to_string_lossy()).expect("path");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call(
                "r1",
                "read",
                &format!("{{\"path\":{path_json}}}"),
            )]),
            ModelReply {
                text: "It says 42.".to_string(),
                ..ModelReply::default()
            },
            ModelReply {
                text: "Still 42.".to_string(),
                ..ModelReply::default()
            },
        ])),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("history"),
    )
    .expect("spawn");
    for prompt in ["read the note", "what was in it?"] {
        let summary = session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
        assert_eq!(summary.status, TurnStatus::Completed);
    }
    session.shutdown().await.expect("shutdown");

    // The second turn's request carries the first turn's call and result.
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let second_turn = &requests[2].messages;
    let roles: Vec<&str> = second_turn.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(
        roles,
        vec!["system", "user", "assistant", "tool", "assistant", "user"]
    );
    assert_eq!(second_turn[2].tool_calls[0].name, "read");
    assert!(second_turn[3].content.contains("remember 42"));
    assert_eq!(second_turn[4].content, "It says 42.");

    // A resumed session rebuilds the same conversation from the log.
    let history = ram_core::history_from_log(sessions.path(), "history").expect("history");
    let agent = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        Arc::new(
            ToolDispatcher::new(
                workspace.path(),
                {
                    let mut p = workspace_policy(workspace.path(), &shells);
                    p.allow_unconfined = true;
                    p
                },
                Arc::new(LocalBackend::new()),
            )
            .expect("dispatcher"),
        ),
        profile,
    );
    let rebuilt = agent.initial_messages(&history.messages, "what was in it?");
    let live_first_turn: Vec<_> = second_turn.clone();
    assert_eq!(rebuilt[..5], live_first_turn[..5]);
    assert_eq!(history.turns, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn cleared_tool_outputs_are_logged_and_replayed_identically() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let big = "line of text\n".repeat(80);
    std::fs::write(workspace.path().join("big.txt"), &big).expect("seed");
    let path = workspace.path().join("big.txt");
    let path_json = serde_json::to_string(&path.to_string_lossy()).expect("path");
    let read = format!("{{\"path\":{path_json}}}");

    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        let mut policy = workspace_policy(workspace.path(), &shells);
        policy.allow_unconfined = true;
        Arc::new(
            ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
                .expect("dispatcher"),
        )
    };
    let mut replies: Vec<ModelReply> = (0..5)
        .map(|step| {
            let mut reply = tools_reply(vec![call(&format!("r{step}"), "read", &read)]);
            reply.usage.input_tokens = 900; // over 60% of a 1024-token window
            reply
        })
        .collect();
    replies.push(ModelReply {
        text: "done".to_string(),
        ..ModelReply::default()
    });
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let profile =
        Profile::build(ProfileKind::Standard, workspace.path(), &shells).with_context_window(1024);
    let agent = AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("clear"),
    )
    .expect("spawn");
    let summary = session
        .prompt("read it five times")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    assert_eq!(summary.status, TurnStatus::Completed);
    session.shutdown().await.expect("shutdown");

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let last = &requests.last().expect("request").messages;
    let cleared: Vec<&str> = last
        .iter()
        .filter(|m| m.content.starts_with("[output cleared"))
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    assert_eq!(cleared, vec!["r0", "r1"], "the 3 most recent steps stay");

    let replay = replay_session(sessions.path().join("clear"), false).expect("replay");
    assert!(
        replay
            .events
            .iter()
            .any(|e| e.kind == kinds::CONTEXT_REDUCED)
    );

    // Replay rebuilds exactly what the last model call saw (minus the final reply).
    let history = ram_core::history_from_log(sessions.path(), "clear").expect("history");
    let agent = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    );
    let rebuilt = agent.initial_messages(&history.messages, "next");
    let contents = |messages: &[ram_agent::ChatMessage]| -> Vec<String> {
        messages
            .iter()
            .map(|m| m.content.lines().next().unwrap_or_default().to_string())
            .collect()
    };
    // `last` is system + prompt + 5 steps; `rebuilt` adds the final reply and the new prompt.
    assert_eq!(contents(&rebuilt[..last.len()]), contents(last));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_failing_call_is_flagged_then_the_turn_stops() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    // Seven identical calls are scripted; the guard must stop after five.
    let replies = (1..=7)
        .map(|n| {
            tools_reply(vec![call(
                &format!("m{n}"),
                "read",
                "{\"path\":\"missing.txt\"}",
            )])
        })
        .collect::<Vec<_>>();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("repeat"),
    )
    .expect("spawn");
    let summary = session
        .prompt("read it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert!(
        summary
            .message
            .starts_with("Stopped: the model sent the same failing `read` call 5 times without"),
        "{}",
        summary.message
    );
    assert_eq!(
        requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        5
    );
    let replay = replay_session(sessions.path().join("repeat"), false).expect("replay");
    let outputs: Vec<String> = replay
        .events
        .iter()
        .filter(|event| event.kind == kinds::TOOL_FAILED)
        .map(|event| {
            event.payload["output"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(outputs.len(), 5);
    assert!(!outputs[1].contains("[ramharness] This exact"));
    assert!(outputs[2].contains("has now failed 3 times."));
    assert!(outputs[4].contains("has now failed 5 times."));
}
