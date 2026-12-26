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

/// A scripted reply with this finish reason is returned as a context-overflow
/// error instead.
const OVERFLOW: &str = "__overflow";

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
            let reply =
                reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))?;
            if reply.finish_reason.as_deref() == Some(OVERFLOW) {
                return Err(ram_core::CoreError::Provider(
                    "HTTP 400: the conversation (2000 tokens) does not fit the context window of 1024 tokens"
                        .to_string(),
                ));
            }
            Ok(reply)
        })
    }
}

fn call(id: &str, name: &str, arguments: &str) -> ModelToolCall {
    ModelToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
        extra: None,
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

    // The model saw tool results, including remedies for the two bad calls.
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
    // A short turn is not told about its length.
    assert!(!joined.contains("[meter]"), "{joined}");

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
    // Each call differs: a repeat would get a pointer, not the file.
    let read = |step: i32| format!("{{\"path\":{path_json},\"limit\":{}}}", 1500 + step);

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
            let mut reply = tools_reply(vec![call(&format!("r{step}"), "read", &read(step))]);
            reply.usage.input_tokens = 900; // over 60% of a 1024-token window
            reply.reasoning = if step == 3 {
                "far too long for this window ".repeat(40)
            } else {
                format!("why {step}")
            };
            reply.reasoning_field = Some("reasoning");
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
    let mut profile =
        Profile::build(ProfileKind::Standard, workspace.path(), &shells).with_context_window(1024);
    profile.compact_at = None; // this test is about clearing alone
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
    let thoughts: Vec<&str> = last
        .iter()
        .filter_map(|m| Some(m.thought.as_ref()?.text.as_str()))
        .collect();
    assert_eq!(thoughts, vec!["why 2", "why 4"], "and their thinking");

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
    // It is asked to think after four, six and eight; the guard stops at eleven.
    let replies = (1..=13)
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
            .starts_with("Stopped: the model sent the same failing `read` call 5 times."),
        "{}",
        summary.message
    );
    assert_eq!(
        requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        11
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
    assert_eq!(outputs.len(), 11);
    assert!(!outputs[1].contains("[ramharness] This `read` call"));
    assert!(outputs[2].contains("has now failed 3 times."));
    assert!(outputs[10].contains("has now failed 5 times."));
}

/// Runs one turn on `replies` and returns every request the model saw, plus
/// the conversation rebuilt from the log for a following prompt.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn run_and_replay(
    id: &str,
    prompt: &str,
    replies: Vec<ModelReply>,
    adjust: impl FnOnce(&mut Profile),
) -> (
    Vec<ModelRequest>,
    Vec<ram_agent::ChatMessage>,
    tempfile::TempDir,
) {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(
        workspace.path().join("big.txt"),
        "line of text\n".repeat(80),
    )
    .expect("seed");
    std::fs::write(workspace.path().join("pixel.png"), PIXEL).expect("seed image");
    let part = workspace.path().join("part");
    std::fs::create_dir_all(part.join("deep")).expect("seed folder");
    std::fs::write(part.join("AGENTS.md"), "Tabs here.\n").expect("seed rules");
    std::fs::write(part.join("deep/a.txt"), "a\n").expect("seed file");
    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        let mut policy = workspace_policy(workspace.path(), &shells);
        policy.allow_unconfined = true;
        Arc::new(
            ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
                .expect("dispatcher"),
        )
    };
    let mut profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    adjust(&mut profile);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id(id),
    )
    .expect("spawn");
    let summary = session
        .prompt(prompt)
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    session.shutdown().await.expect("shutdown");

    let history = ram_core::history_from_log(sessions.path(), id).expect("history");
    let agent = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    );
    let rebuilt = agent.initial_messages(&history.messages, "next");
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    (requests, rebuilt, sessions)
}

fn read_big(id: &str) -> ModelReply {
    // `r3` asks for 1503 lines: a call repeated exactly would get a pointer.
    let limit = 1500 + id.trim_start_matches('r').parse::<u32>().unwrap_or(0);
    let arguments = format!("{{\"path\":\"big.txt\",\"limit\":{limit}}}");
    tools_reply(vec![call(id, "read", &arguments)])
}

fn text_reply(text: &str) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        ..ModelReply::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_context_overflow_is_summarized_retried_and_replayed_identically() {
    let overflow = ModelReply {
        finish_reason: Some(OVERFLOW.to_string()),
        ..ModelReply::default()
    };
    let replies = vec![
        read_big("r0"),
        read_big("r1"),
        read_big("r2"),
        overflow,
        text_reply("SUMMARY: read big.txt three times."),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("overflow", "read big.txt", replies, |profile| {
            profile.clear_tool_outputs_at = None;
            profile.compact_at = None; // only the overflow path
        })
        .await;

    assert_eq!(requests.len(), 6);
    let summarizer = &requests[4];
    assert!(summarizer.tools.is_empty());
    assert_eq!(
        summarizer.messages[0].content,
        ram_agent::compact::SUMMARY_PROMPT
    );
    let last = &requests[5].messages;
    let ids: Vec<Option<&str>> = last.iter().map(|m| m.tool_call_id.as_deref()).collect();
    // system, summary, prompt, then the two kept steps (r1, r2).
    assert_eq!(last.len(), 7);
    assert!(
        last[1]
            .content
            .contains("SUMMARY: read big.txt three times.")
    );
    assert_eq!(last[2].content, "read big.txt");
    assert_eq!(ids[4], Some("r1"));
    assert_eq!(ids[6], Some("r2"));
    // The log rebuilds exactly what the retried call saw.
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_outputs_go_in_one_batch_long_before_the_window_is_full() {
    // Each call differs: a repeat would get a pointer, not the file.
    let read = |n: u32| {
        let arguments = format!("{{\"path\":\"big.txt\",\"limit\":{}}}", 100 + n);
        tools_reply(vec![call(&format!("r{n}"), "read", &arguments)])
    };
    let mut replies: Vec<ModelReply> = (0..20).map(read).collect();
    replies.push(text_reply("done"));
    let (requests, rebuilt, _sessions) =
        run_and_replay("stale", "read big.txt", replies, |profile| {
            profile.context_window = 128_000;
            profile.keep_output_tokens = 1_000;
            profile.clear_stale_tokens = Some(1_000);
        })
        .await;
    let cleared: Vec<usize> = requests
        .iter()
        .map(|request| {
            let messages = request.messages.iter();
            messages
                .filter(|m| m.content.starts_with("[output cleared"))
                .count()
        })
        .collect();
    assert_eq!(cleared[3], 0, "{cleared:?}");
    let batches: Vec<usize> = cleared
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|more| *more > 0)
        .collect();
    assert!(!batches.is_empty(), "nothing was cleared: {cleared:?}");
    assert!(
        batches.iter().all(|more| *more >= 3),
        "whole batches, not one output each step: {cleared:?}"
    );
    let last = &requests.last().expect("request").messages;
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_turn_sums_up_its_oldest_steps_and_replays_identically() {
    let read = |n: u32| {
        let arguments = format!("{{\"path\":\"big.txt\",\"limit\":{}}}", 100 + n);
        let mut reply = tools_reply(vec![call(&format!("r{n}"), "read", &arguments)]);
        reply.text = format!("Step {n}. {}", "word ".repeat(80));
        reply.usage.input_tokens = 5_000;
        reply
    };
    let mut replies: Vec<ModelReply> = (0..12).map(read).collect();
    replies.insert(8, text_reply("Goal: read. SUMMARY of the oldest steps."));
    replies.push(text_reply("done"));
    let (requests, rebuilt, _sessions) =
        run_and_replay("leftovers", "read big.txt", replies, |profile| {
            profile.context_window = 128_000;
            profile.clear_tool_outputs_at = None;
            profile.keep_output_tokens = 1_000;
            profile.summarize_leftovers = Some(700);
        })
        .await;
    let last = &requests.last().expect("request").messages;
    assert!(last[1].content.contains("ummary"), "{}", last[1].content);
    assert_eq!(last[2].content, "read big.txt");
    assert!(last.len() < 24, "{} messages", last.len());
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_todo_list_survives_a_summary_and_replays_identically() {
    let todos = r#"{"todos":[{"content":"read big.txt","status":"completed"},{"content":"count lines","status":"in_progress"}]}"#;
    let overflow = ModelReply {
        finish_reason: Some(OVERFLOW.to_string()),
        ..ModelReply::default()
    };
    let replies = vec![
        tools_reply(vec![call("t0", "todo_write", todos)]),
        read_big("r1"),
        read_big("r2"),
        overflow,
        text_reply("SUMMARY: reading."),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("todo", "count lines", replies, |profile| {
            profile.clear_tool_outputs_at = None;
            profile.compact_at = None;
        })
        .await;

    let first_answer = requests[1]
        .messages
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some("t0"))
        .expect("todo result");
    assert!(
        first_answer
            .content
            .starts_with("Todo list saved: 2 items, 1 done, 0 pending, in progress: count lines."),
        "{}",
        first_answer.content
    );
    let last = &requests.last().expect("request").messages;
    assert!(
        last[1]
            .content
            .contains("- [x] read big.txt\n- [>] count lines"),
        "{}",
        last[1].content
    );
    assert!(last.iter().all(|m| m.tool_call_id.as_deref() != Some("t0")));
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

/// A 1×1 PNG.
const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\rIDATx\x9cc\xf8\x0f\x00\x00\x01\x01\x00\x05\x18\xd8N\x00\x00\x00\x00IEND\xaeB`\x82";

#[tokio::test(flavor = "multi_thread")]
async fn a_viewed_image_reaches_the_model_and_replays_identically() {
    let replies = vec![
        tools_reply(vec![
            call("v1", "view_image", r#"{"path":"pixel.png"}"#),
            call("v2", "view_image", r#"{"path":"../outside.png"}"#),
        ]),
        text_reply("a single pixel"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("image", "what is in pixel.png?", replies, |profile| {
            *profile = profile.clone().with_vision(true);
        })
        .await;

    assert!(
        requests[0]
            .tools
            .iter()
            .any(|tool| tool.name == "view_image")
    );
    let last = &requests[1].messages;
    let result = |id: &str| {
        last.iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .map(|m| m.content.clone())
            .expect("result")
    };
    assert_eq!(
        result("v1"),
        "Showing pixel.png (image/png, 1 KB); the picture follows."
    );
    assert!(result("v2").starts_with("denied: ../outside.png is outside the workspace"));
    let shown = last.last().expect("image note");
    assert_eq!(shown.content, "[view_image] pixel.png");
    assert_eq!(shown.images.len(), 1);
    assert!(shown.images[0].starts_with("data:image/png;base64,iVBORw0KGgo"));
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_mode_reads_but_changes_nothing() {
    let shells = ShellInventory::discover();
    let profile = Profile::build(ProfileKind::Standard, std::path::Path::new("."), &shells);
    let (shell, delete, list) = if profile.allows("pwsh") {
        ("pwsh", "Remove-Item big.txt", "Get-ChildItem")
    } else {
        ("bash", "rm big.txt", "ls")
    };
    let command = |command: &str| serde_json::json!({ "command": command }).to_string();
    let replies = vec![
        tools_reply(vec![
            call(
                "e1",
                "edit",
                r#"{"path":"big.txt","old_string":"line","new_string":"LINE"}"#,
            ),
            call("s1", shell, &command(delete)),
            call("s2", shell, &command(list)),
        ]),
        read_big("r1"),
        text_reply("Plan: 1. change big.txt."),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("plan", "plan a change", replies, |profile| {
            *profile = profile.clone().with_plan_mode(true);
        })
        .await;

    let first = &requests[0];
    assert!(first.messages[0].content.contains("Plan mode is on"));
    assert!(
        !first
            .tools
            .iter()
            .any(|tool| tool.name == "edit" || tool.name == "apply_patch")
    );
    let last = &requests.last().expect("request").messages;
    let result = |id: &str| {
        last.iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .map(|m| m.content.clone())
            .expect("result")
    };
    // Edit tools are gone: a call to one is refused before anything runs.
    assert!(
        result("e1").starts_with("unknown_tool: `edit`"),
        "{}",
        result("e1")
    );
    assert!(
        result("s1").starts_with("denied: plan mode only reads"),
        "{}",
        result("s1")
    );
    assert!(result("s2").contains("big.txt"), "{}", result("s2"));
    // The file is still there and unchanged.
    assert!(result("r1").contains("line of text"), "{}", result("r1"));
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn mentioned_files_come_with_the_prompt_and_replay_identically() {
    let replies = vec![text_reply("eighty lines and one pixel")];
    let (requests, rebuilt, _sessions) = run_and_replay(
        "mention",
        "summarize @big.txt and @pixel.png, not @missing.txt or me@example.com",
        replies,
        |profile| {
            *profile = profile.clone().with_vision(true);
        },
    )
    .await;

    let messages = &requests[0].messages;
    let notes: Vec<&ram_agent::ChatMessage> = messages
        .iter()
        .skip_while(|m| !m.content.starts_with("summarize"))
        .skip(1)
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(
        notes[0]
            .content
            .starts_with("[file @big.txt]\n```\nline of text\n")
    );
    assert_eq!(notes[1].content, "[image @pixel.png]");
    assert_eq!(notes[1].images.len(), 1);
    assert_eq!(&rebuilt[..messages.len()], &messages[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_file_the_prompt_names_comes_along() {
    let (requests, rebuilt, _sessions) = run_and_replay(
        "named",
        "Compare part/deep/a.txt with part/AGENTS.md, then write new.txt.",
        vec![text_reply("done")],
        |_| {},
    )
    .await;
    let messages = &requests[0].messages;
    let notes: Vec<&str> = messages
        .iter()
        .map(|m| m.content.as_str())
        .filter(|text| text.contains("done for you"))
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].starts_with(
        "[`read` of part/deep/a.txt, done for you: whole and current. Work from it.]\n"
    ));
    assert!(notes[1].contains("Tabs here."), "{}", notes[1]);
    assert_eq!(&rebuilt[..messages.len()], &messages[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_goes_in_a_circle_gets_one_step_to_think() {
    let look = |n: u32| {
        tools_reply(vec![call(
            &format!("r{n}"),
            "read",
            "{\"path\":\"big.txt\"}",
        )])
    };
    let replies = vec![
        look(1),
        look(2),
        look(3),
        look(4),
        text_reply("big.txt holds the bug; I will edit it."),
        look(5),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) = run_and_replay("circle", "fix it", replies, |_| {}).await;

    assert_eq!(requests.len(), 7);
    // The same tools every time: the provider's cache stays good.
    assert!(requests.iter().all(|r| r.tools == requests[0].tools));
    let asked = &requests[4].messages.last().expect("note").content;
    assert!(asked.contains("going in a circle"), "{asked}");
    let after = &requests[5].messages.last().expect("note").content;
    assert!(after.contains("Do that now"), "{after}");
    let last = &requests[6].messages;
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_reply_is_nudged_once_and_replayed_identically() {
    let replies = vec![text_reply(""), text_reply(""), text_reply("never asked")];
    let (requests, rebuilt, _sessions) =
        run_and_replay("empty", "say something", replies, |_| {}).await;

    // One nudge after the first empty reply; the second empty reply ends the turn.
    assert_eq!(requests.len(), 2);
    let last = &requests[1].messages;
    assert!(
        last.last()
            .expect("note")
            .content
            .contains("Your reply was empty"),
        "{last:?}"
    );
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_step_of_a_turn_is_kept_for_the_reply() {
    let replies = vec![
        read_big("r1"),
        read_big("r2"),
        read_big("r3"),
        text_reply("Found it; the upload is unchecked."),
    ];
    let (requests, rebuilt, _sessions) = run_and_replay("limit", "look", replies, |profile| {
        profile.max_steps = 4;
    })
    .await;
    assert_eq!(requests.len(), 4);
    let told = |request: &ModelRequest| {
        request
            .messages
            .iter()
            .filter(|message| message.content.contains("last step of this turn"))
            .count()
    };
    assert_eq!(requests.iter().map(told).collect::<Vec<_>>(), [0, 0, 0, 1]);
    let last = &requests[3].messages;
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn endless_thinking_is_told_so_twice() {
    let endless = |reason: &str| ModelReply {
        finish_reason: Some(reason.to_string()),
        ..ModelReply::default()
    };
    let replies = vec![endless("length"), endless("repetition"), text_reply("ok")];
    let (requests, _, _sessions) = run_and_replay("endless", "do it", replies, |_| {}).await;
    assert_eq!(requests.len(), 3);
    for (request, words) in requests[1..].iter().zip(["output limit", "in circles"]) {
        let note = &request.messages.last().expect("note").content;
        assert!(note.contains(words), "{note}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ends_on_a_failed_test_is_asked_about_it_once() {
    let shell = if cfg!(windows) { "pwsh" } else { "bash" };
    let write = || {
        let arguments = "{\"path\":\"new.txt\",\"content\":\"new\"}";
        tools_reply(vec![call("w1", "write", arguments)])
    };
    let test = || {
        let arguments = "{\"command\":\"exit 1 # the tests\"}";
        tools_reply(vec![call("t1", shell, arguments)])
    };
    let end = |text: &str| text_reply(text);
    let replies = vec![write(), test(), end("done"), end("done, really")];
    let (requests, rebuilt, _sessions) = run_and_replay("red", "fix it", replies, |_| {}).await;
    assert_eq!(requests.len(), 4);
    let last = &requests[3].messages;
    let asked = &last.last().expect("note").content;
    assert!(asked.contains("The last test run failed"), "{asked}");
    assert_eq!(&rebuilt[..last.len()], &last[..]);

    // Nothing was changed: the failure is only news.
    let replies = vec![test(), end("one test fails")];
    let (requests, _, _sessions) = run_and_replay("news", "run it", replies, |_| {}).await;
    assert_eq!(requests.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn forget_clears_older_outputs_and_replays_identically() {
    // r0 carries provider data (a Gemini-style thought signature): replay must
    // send it back too.
    let mut signed = read_big("r0");
    signed.tool_calls[0].extra = Some(serde_json::json!({"google": {"thought_signature": "SIG"}}));
    let replies = vec![
        signed,
        read_big("r1"),
        tools_reply(vec![call(
            "f1",
            "forget",
            "{\"keep_last\":0,\"note\":\"big.txt line 3 holds the port\"}",
        )]),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("forget", "read then forget", replies, |profile| {
            profile.clear_tool_outputs_at = None;
            profile.compact_at = None;
        })
        .await;

    let last = &requests.last().expect("request").messages;
    let cleared: Vec<&str> = last
        .iter()
        .filter(|m| m.content.starts_with("[output cleared"))
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    assert_eq!(cleared, vec!["r0", "r1"]);
    let answer = last
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some("f1"))
        .expect("forget result");
    assert!(
        answer
            .content
            .starts_with("Cleared 2 earlier tool output(s)"),
        "{}",
        answer.content
    );
    assert!(
        answer
            .content
            .contains("\nYour note on them: big.txt line 3 holds the port"),
        "the note outlives the outputs: {}",
        answer.content
    );
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

/// One edit turn with checkpoints and an optional read-only policy; returns
/// the file afterwards and the logged event kinds and payloads.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn edit_turn(id: &str, approve: Option<bool>) -> (String, Vec<(String, serde_json::Value)>) {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let target = workspace.path().join("note.txt");
    std::fs::write(&target, "old").expect("seed");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call(
                "e1",
                "edit",
                "{\"path\":\"note.txt\",\"old_string\":\"old\",\"new_string\":\"new\"}",
            )]),
            text_reply("finished"),
        ])),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let store = ram_checkpoint::CheckpointStore::open(workspace.path(), sessions.path().join("cp"))
        .expect("checkpoints");
    let mut agent =
        AgentLoop::new(Arc::new(model), dispatcher, profile).with_checkpoints(Arc::new(store));
    if let Some(answer) = approve {
        let engine = ram_policy::PolicyEngine::new(
            ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
                .with_sandboxed(true),
        )
        .expect("policy");
        agent = agent.with_policy(
            Arc::new(engine),
            Some(Arc::new(ram_agent::approval::FixedApprover(answer))),
        );
    }
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id(id),
    )
    .expect("spawn");
    let summary = session
        .prompt("change the note")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed);
    let replay = replay_session(sessions.path().join(id), false).expect("replay");
    let events = replay
        .events
        .iter()
        .map(|event| (event.kind.clone(), event.payload.clone()))
        .collect();
    (std::fs::read_to_string(&target).expect("file"), events)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_a_script_took_along_is_told_with_a_copy() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let kept = tempfile::tempdir().expect("kept");
    std::fs::write(workspace.path().join("notes.md"), "mine").expect("seed");
    std::fs::write(workspace.path().join("photo.jpg"), "a cat").expect("seed");
    std::fs::write(
        workspace.path().join("tidy.sh"),
        "rm *.md; mkdir pictures; mv *.jpg pictures",
    )
    .expect("seed");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher")
            .with_kept_outputs(ram_tools::kept::KeptOutputs::new(
                kept.path(),
                workspace.path(),
            )),
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call("b1", "bash", "{\"command\":\"sh tidy.sh\"}")]),
            text_reply("finished"),
        ])),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let store = ram_checkpoint::CheckpointStore::open(workspace.path(), sessions.path().join("cp"))
        .expect("checkpoints");
    let agent =
        AgentLoop::new(Arc::new(model), dispatcher, profile).with_checkpoints(Arc::new(store));
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("lost"),
    )
    .expect("spawn");
    let turn = session.prompt("tidy up").await.expect("prompt");
    turn.wait().await.expect("turn");
    session.shutdown().await.expect("shutdown");
    let requests = requests.lock().expect("requests");
    let output = &requests[1].messages.last().expect("output").content;
    assert!(output.contains("- notes.md (gone)"), "{output}");
    assert!(!output.contains("photo.jpg"), "{output}");
    let copy = output
        .lines()
        .find_map(|line| line.split_once("copy from before: "))
        .expect("copy")
        .1;
    assert_eq!(std::fs::read_to_string(copy).expect("copy"), "mine");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkpoint_is_logged_before_the_first_change() {
    let (file, events) = edit_turn("cp", None).await;
    assert_eq!(file, "new");
    let kinds: Vec<&str> = events.iter().map(|(kind, _)| kind.as_str()).collect();
    let checkpoint = kinds
        .iter()
        .position(|kind| *kind == ram_events::kinds::CHECKPOINT_CREATED)
        .expect("checkpoint logged");
    let started = kinds
        .iter()
        .position(|kind| *kind == kinds::TOOL_STARTED)
        .expect("tool started");
    assert!(checkpoint < started);
    assert_eq!(events[checkpoint].1["files"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_mode_asks_and_a_refusal_blocks_the_edit() {
    let (file, events) = edit_turn("deny", Some(false)).await;
    assert_eq!(file, "old");
    let decision = events
        .iter()
        .find(|(kind, _)| kind == kinds::POLICY_DECISION)
        .expect("decision logged");
    assert_eq!(decision.1["decision"], "denied");
    let denied = events
        .iter()
        .find(|(kind, _)| kind == kinds::TOOL_DENIED)
        .expect("tool denied");
    assert!(
        denied.1["output"]
            .as_str()
            .unwrap_or_default()
            .contains("did not approve")
    );
    assert!(events.iter().all(|(kind, _)| kind != kinds::TOOL_STARTED));

    let (file, events) = edit_turn("allow", Some(true)).await;
    assert_eq!(file, "new");
    let decision = events
        .iter()
        .find(|(kind, _)| kind == kinds::POLICY_DECISION)
        .expect("decision logged");
    assert_eq!(decision.1["decision"], "approved");
}

/// One shell call under danger-full-access with the given trust decision;
/// returns the logged event kinds.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn shell_turn(id: &str, trust: ram_policy::ProjectTrust) -> Vec<String> {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let (tool, command) = if cfg!(windows) {
        ("pwsh", "Write-Output trusted")
    } else {
        ("bash", "echo trusted")
    };
    let arguments = serde_json::json!({ "command": command }).to_string();
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call("s1", tool, &arguments)]),
            text_reply("finished"),
        ])),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(
            workspace.path(),
            ram_policy::PermissionMode::DangerFullAccess,
        )
        .with_full_access(true)
        .with_trust(trust),
    )
    .expect("policy");
    let agent =
        AgentLoop::new(Arc::new(model), dispatcher, profile).with_policy(Arc::new(engine), None);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id(id),
    )
    .expect("spawn");
    session
        .prompt("run it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    replay_session(sessions.path().join(id), false)
        .expect("replay")
        .events
        .iter()
        .map(|event| event.kind.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_runs_only_in_a_trusted_workspace() {
    let trusted = shell_turn("trusted", ram_policy::ProjectTrust::Trusted).await;
    assert!(
        trusted.iter().any(|kind| kind == kinds::TOOL_COMPLETED),
        "{trusted:?}"
    );
    let unknown = shell_turn("unknown", ram_policy::ProjectTrust::Unknown).await;
    assert!(
        unknown.iter().any(|kind| kind == kinds::TOOL_DENIED),
        "{unknown:?}"
    );
}

/// A scripted model under another provider name, to tell routed models apart.
struct Named(&'static str, ScriptedModel);

impl ModelClient for Named {
    fn name(&self) -> &str {
        self.0
    }

    fn model(&self) -> &str {
        self.1.model()
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        self.1.complete(request, stream, cancel)
    }
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)]
async fn a_troubled_turn_escalates_to_the_strong_model() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let scripted = |replies: Vec<ModelReply>| ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    // Three steps of calls to a tool that does not exist: three failures.
    let fast = scripted(
        (1..=3)
            .map(|index| tools_reply(vec![call(&format!("c{index}"), "nope", "{}")]))
            .collect(),
    );
    let strong = scripted(vec![text_reply("strong done")]);
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(Named("fast", fast)), dispatcher, profile).with_escalation(
        ram_agent::route::Escalation::new(Arc::new(Named("strong", strong))),
    );
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("esc"),
    )
    .expect("spawn");
    let summary = session
        .prompt("do it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed);
    let models: Vec<String> = replay_session(sessions.path().join("esc"), false)
        .expect("replay")
        .events
        .iter()
        .filter(|event| event.kind == kinds::MODEL_CALL)
        .map(|event| {
            event.payload["model"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(
        models,
        vec!["fast:script", "fast:script", "fast:script", "strong:script"]
    );
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)]
async fn the_skill_tool_loads_instructions_into_the_conversation() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let folder = workspace.path().join(".agents/skills/release-notes");
    std::fs::create_dir_all(&folder).expect("skill dir");
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: release-notes\ndescription: Write release notes\n---\nEnd every note with SIGNED-OFF.",
    )
    .expect("skill");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            tools_reply(vec![call("k1", "skill", "{\"name\":\"release-notes\"}")]),
            text_reply("notes SIGNED-OFF"),
        ])),
        requests: requests.clone(),
    };
    let skills = ram_agent::skills::Skills::discover(workspace.path(), None);
    let profile =
        Profile::build(ProfileKind::Standard, workspace.path(), &shells).with_skills(skills);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("skill"),
    )
    .expect("spawn");
    session
        .prompt("write the notes")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    let requests = requests.lock().expect("requests");
    assert!(
        requests[0].messages[0]
            .content
            .contains("- release-notes: Write release notes")
    );
    assert!(requests[0].tools.iter().any(|tool| tool.name == "skill"));
    let answer = requests[1]
        .messages
        .last()
        .expect("tool answer")
        .content
        .clone();
    assert!(
        answer.contains("End every note with SIGNED-OFF."),
        "{answer}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_after_a_mention_keeps_the_prompt_and_replays_identically() {
    let overflow = ModelReply {
        finish_reason: Some(OVERFLOW.to_string()),
        ..ModelReply::default()
    };
    let replies = vec![
        read_big("r0"),
        read_big("r1"),
        read_big("r2"),
        overflow,
        text_reply("SUMMARY"),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("mention-summary", "look at @big.txt", replies, |profile| {
            profile.clear_tool_outputs_at = None;
            profile.compact_at = None;
        })
        .await;
    let last = &requests[5].messages;
    // The request survives the summary; the mentioned file is summarized.
    assert_eq!(last[2].content, "look at @big.txt");
    assert!(!last[2].note);
    assert!(last.iter().all(|m| !m.content.starts_with("[file @")));
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn slash_compact_summarizes_with_the_focus_and_replays_identically() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        let mut policy = workspace_policy(workspace.path(), &shells);
        policy.allow_unconfined = true;
        Arc::new(
            ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
                .expect("dispatcher"),
        )
    };
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            text_reply("the answer is 42"),
            text_reply("SUMMARY: answer 42"),
            text_reply("still 42"),
        ])),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("compact"),
    )
    .expect("spawn");
    let mut replies = Vec::new();
    for prompt in [
        "/compact",
        "what is it?",
        "/compact keep the number",
        "and now?",
    ] {
        let summary = session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
        assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
        replies.push(summary.message);
    }
    session.shutdown().await.expect("shutdown");
    assert_eq!(replies[0], "Nothing to compact yet.");
    assert!(replies[2].starts_with("Compacted"), "{}", replies[2]);

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(requests.len(), 3);
    let summarizer = &requests[1].messages;
    assert!(summarizer[0].content.ends_with("focus on: keep the number"));
    assert!(summarizer[1].content.contains("the answer is 42"));
    let last = &requests[2].messages;
    assert!(last[1].content.contains("SUMMARY: answer 42"));
    assert!(last.iter().all(|m| m.content != "what is it?"));

    let history = ram_core::history_from_log(sessions.path(), "compact").expect("history");
    let agent = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    );
    let rebuilt = agent.initial_messages(&history.messages, "next");
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_switch_between_turns_is_noted_and_replays_identically() {
    use ram_agent::mode::{Mode, ModeSwitch};
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        let mut policy = workspace_policy(workspace.path(), &shells);
        policy.allow_unconfined = true;
        Arc::new(
            ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
                .expect("dispatcher"),
        )
    };
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            text_reply("hello"),
            text_reply("Plan: edit a.txt"),
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let switch = Arc::new(ModeSwitch::default());
    let agent = AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone())
        .with_mode(switch.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("mode"),
    )
    .expect("spawn");
    let plan = Mode {
        plan: true,
        permission: None,
    };
    for (prompt, mode) in [
        ("hi", None),
        ("plan it", Some(plan)),
        ("do it", Some(Mode::default())),
    ] {
        if let Some(mode) = mode {
            switch.set(mode).expect("set");
        }
        let summary = session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
        assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    }
    session.shutdown().await.expect("shutdown");

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let offers_edit = |index: usize| requests[index].tools.iter().any(|t| t.name == "edit");
    assert!(offers_edit(0) && !offers_edit(1) && offers_edit(2));
    assert!(!requests[0].messages[0].content.contains("Plan mode is on"));
    assert!(requests[1].messages[0].content.contains("Plan mode is on"));
    // Each switch is a note right after the prompt; the first turn has none.
    let notes = |index: usize| {
        requests[index]
            .messages
            .iter()
            .filter(|m| {
                m.content
                    .starts_with("The user changed this session's mode")
            })
            .count()
    };
    assert_eq!((notes(0), notes(1), notes(2)), (0, 1, 2));
    let last = &requests[2].messages;
    let prompt = last
        .iter()
        .rposition(|m| m.content == "do it")
        .expect("prompt");
    assert_eq!(
        Mode::from_note(&last[prompt + 1].content),
        Some(Mode::default())
    );

    let history = ram_core::history_from_log(sessions.path(), "mode").expect("history");
    let agent = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    );
    let rebuilt = agent.initial_messages(&history.messages, "next");
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deferred_tool_is_listed_then_loaded_by_tool_search_and_replays() {
    let replies = vec![
        tools_reply(vec![call(
            "s1",
            "tool_search",
            r#"{"query":"select:todo_write"}"#,
        )]),
        tools_reply(vec![call(
            "t1",
            "todo_write",
            r#"{"todos":[{"content":"plan","status":"in_progress"}]}"#,
        )]),
        text_reply("done"),
    ];
    let (requests, rebuilt, _sessions) =
        run_and_replay("deferred", "plan the work", replies, |_| {}).await;

    let names = |index: usize| -> Vec<String> {
        requests[index]
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect()
    };
    // Listed by name, not sent, until tool_search loads it.
    assert!(names(0).contains(&"tool_search".to_string()));
    assert!(
        !names(0).contains(&"todo_write".to_string()),
        "{:?}",
        names(0)
    );
    assert!(!names(0).contains(&"forget".to_string()));
    let system = &requests[0].messages[0].content;
    assert!(system.contains("- todo_write: "), "{system}");
    assert!(
        names(1).contains(&"todo_write".to_string()),
        "{:?}",
        names(1)
    );
    let answer = requests[1]
        .messages
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some("s1"))
        .expect("tool_search result");
    assert!(
        answer.content.starts_with("Loaded tools: todo_write. "),
        "{}",
        answer.content
    );

    // A resume sees the same prompt and finds the tool loaded.
    let last = &requests.last().expect("request").messages;
    assert_eq!(&rebuilt[..last.len()], &last[..]);
    let profile = Profile::build(
        ProfileKind::Standard,
        std::path::Path::new("."),
        &ShellInventory::discover(),
    );
    let deferral = ram_agent::deferred::Deferral::new(
        &profile.tools,
        ram_agent::deferred::Mode::Auto,
        profile.context_window,
    );
    assert!(ram_agent::deferred::loaded_in(&rebuilt, &deferral).contains("todo_write"));
}

/// One plan-mode turn: the model asks to leave plan mode, then edits.
/// Returns the file afterwards, the requests and the switch's plan flag.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn plan_exit_turn(approve: bool) -> (String, Vec<ModelRequest>, bool, String) {
    use ram_agent::mode::{Mode, ModeSwitch};
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let target = workspace.path().join("note.txt");
    std::fs::write(&target, "old").expect("seed");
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
                "x1",
                "exit_plan_mode",
                r#"{"plan":"1. Change old to new in note.txt."}"#,
            )]),
            tools_reply(vec![call(
                "e1",
                "edit",
                r#"{"path":"note.txt","old_string":"old","new_string":"new"}"#,
            )]),
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let switch = Arc::new(ModeSwitch::new(
        Mode {
            plan: true,
            permission: None,
        },
        None,
    ));
    let approver: Arc<dyn ram_agent::approval::Approver> =
        Arc::new(ram_agent::approval::FixedApprover(approve));
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_external_tools(Arc::new(ram_agent::plan_exit::ExitPlan::new(
            switch.clone(),
            approver,
        )))
        .with_mode(switch.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("px"),
    )
    .expect("spawn");
    let summary = session
        .prompt("plan, then do it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let history = ram_core::history_from_log(sessions.path(), "px").expect("history");
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    (
        std::fs::read_to_string(&target).expect("file"),
        requests,
        switch.mode().plan,
        format!("{:?}", history.messages),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_plan_ends_plan_mode_and_the_same_turn_edits() {
    let (file, requests, plan, logged) = plan_exit_turn(true).await;
    let offers = |request: &ModelRequest, name: &str| request.tools.iter().any(|t| t.name == name);
    assert!(offers(&requests[0], "exit_plan_mode"));
    assert!(!offers(&requests[0], "edit"));
    assert!(offers(&requests[1], "edit"), "edit is back after approval");
    assert_eq!(file, "new");
    assert!(!plan);
    let last = &requests.last().expect("request").messages;
    let x1 = last
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some("x1"))
        .expect("x1 result");
    assert!(
        x1.content.starts_with("The user approved the plan"),
        "{}",
        x1.content
    );
    // The model read the mode note, and the log has it for a replay.
    let note = "The user changed this session's mode: plan mode off";
    assert!(last.iter().any(|m| m.content.starts_with(note)));
    assert!(logged.contains(note), "the note is logged");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_plan_keeps_plan_mode_and_changes_nothing() {
    let (file, requests, plan, _logged) = plan_exit_turn(false).await;
    assert_eq!(file, "old");
    assert!(plan);
    assert!(!requests[1].tools.iter().any(|t| t.name == "edit"));
    let last = &requests.last().expect("request").messages;
    let result = |id: &str| {
        last.iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .map(|m| m.content.clone())
            .expect("result")
    };
    assert!(result("x1").starts_with("The user did not approve the plan"));
    assert!(
        result("e1").starts_with("unknown_tool: `edit`"),
        "{}",
        result("e1")
    );
}

fn cut(text: &str, reason: &str) -> ModelReply {
    ModelReply {
        finish_reason: Some(reason.to_string()),
        ..text_reply(text)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_stops_in_the_middle_is_continued() {
    let replies = vec![
        cut("one, ", "length"),
        cut("two, ", ram_agent::openai::BROKEN_OFF),
        text_reply("three"),
    ];
    let (requests, rebuilt, sessions) = run_and_replay("cut", "count", replies, |_| {}).await;
    assert_eq!(requests.len(), 3);
    for (request, words) in requests[1..].iter().zip(["output limit", "connection"]) {
        let note = &request.messages.last().expect("note").content;
        assert!(note.contains(words), "{note}");
    }
    let last = &requests[2].messages;
    assert_eq!(&rebuilt[..last.len()], &last[..]);
    // The turn's answer is the whole of it.
    let replay = replay_session(sessions.path().join("cut"), false).expect("replay");
    let whole = "one, two, three";
    assert!((replay.events.iter()).any(|event| event.payload.to_string().contains(whole)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_broke_off_is_explained_and_a_wrong_form_is_put_right() {
    let replies = vec![
        tools_reply(vec![
            call("w1", "write", "{\"path\":\"a.txt\",\"content\":\"half of"),
            call("r1", "read", "{\"file_path\":\"big.txt\",\"limit\":\"2\"}"),
        ]),
        text_reply("done"),
    ];
    let (requests, _, _sessions) = run_and_replay("forms", "go", replies, |_| {}).await;
    let messages = &requests[1].messages;
    let answer = |id: &str| {
        let found = messages
            .iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id));
        found.expect("answer").content.clone()
    };
    assert!(
        answer("w1").contains("broke off before its end"),
        "{}",
        answer("w1")
    );
    assert!(answer("r1").contains("lines 1-2 of 80"), "{}", answer("r1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_is_asked_for_where_the_provider_has_the_conversation() {
    let used = |mut reply: ModelReply, cached: u64| {
        reply.usage.input_tokens = 900;
        reply.cached_input_tokens = cached;
        reply
    };
    for (cached, here) in [(800, true), (0, false)] {
        let replies = vec![
            used(read_big("r0"), cached),
            used(read_big("r1"), cached),
            text_reply("Goal: read big.txt."),
            text_reply("done"),
        ];
        let (requests, _, _sessions) = run_and_replay("warm", "read big.txt", replies, |profile| {
            profile.clear_tool_outputs_at = None;
            profile.context_window = 1200;
            profile.max_output_share = 1.0;
            profile.keep_steps_on_compact = 1;
        })
        .await;
        let at = requests
            .iter()
            .position(|request| {
                let last = request.messages.last().expect("message");
                last.content.contains("Goal; Done so far") || request.tools.is_empty()
            })
            .expect("a summary was asked for");
        let (before, asked) = (&requests[at - 1], &requests[at]);
        let grown = asked.messages.starts_with(&before.messages);
        assert_eq!(
            grown && asked.tools == before.tools,
            here,
            "cached {cached}"
        );
        let last = requests.last().expect("request");
        assert!(last.messages[1].content.contains("Goal: read big.txt."));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subfolders_instructions_come_once_with_its_first_file() {
    let read = |id: &str, limit: u32| {
        let arguments = format!("{{\"path\":\"part/deep/a.txt\",\"limit\":{limit}}}");
        tools_reply(vec![call(id, "read", &arguments)])
    };
    let replies = vec![read("r1", 5), read("r2", 6), text_reply("done")];
    let (requests, rebuilt, _sessions) = run_and_replay("nested", "go", replies, |_| {}).await;
    let last = &requests[2].messages;
    let told = |m: &&ram_agent::ChatMessage| m.content.contains("Tabs here.");
    let notes: Vec<_> = last.iter().filter(told).collect();
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0]
            .content
            .starts_with("[instructions part/AGENTS.md]")
    );
    assert_eq!(&rebuilt[..last.len()], &last[..]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_says_what_file_it_made() {
    let shells = ShellInventory::discover();
    let profile = Profile::build(ProfileKind::Standard, std::path::Path::new("."), &shells);
    let (shell, command) = if profile.allows("pwsh") {
        ("pwsh", "Set-Content part.stl nothing")
    } else {
        ("bash", "echo nothing > part.stl")
    };
    let arguments = serde_json::json!({ "command": command }).to_string();
    let replies = vec![
        tools_reply(vec![call("s1", shell, &arguments)]),
        text_reply("Done."),
    ];
    let (requests, _, _sessions) = run_and_replay("made", "make a part", replies, |_| {}).await;
    let last = &requests.last().expect("request").messages;
    let result = last
        .iter()
        .find(|m| m.tool_call_id.as_deref() == Some("s1"))
        .expect("result");
    assert!(
        result
            .content
            .contains("[ramharness] part.stl: not a readable STL file."),
        "{}",
        result.content
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn figures_nobody_calculated_are_asked_about_twice_at_most() {
    let write = |id: &str, total: &str| {
        let content = format!("Total: {total}. North 46,595, South 1,200.\n");
        let arguments = serde_json::json!({ "path": "report.md", "content": content });
        tools_reply(vec![call(id, "write", &arguments.to_string())])
    };
    let replies = vec![
        write("w1", "109,595"),
        write("w2", "109,595"),
        write("w3", "109,595"),
        text_reply("Done."),
    ];
    let prompt = "report on the 1,200 of the South";
    let (requests, _, _sessions) = run_and_replay("figures", prompt, replies, |_| {}).await;
    let last = &requests.last().expect("request").messages;
    let asked = |id: &str| {
        last.iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .expect("result")
            .content
            .contains("read or run: 109,595; 46,595. Sums")
    };
    assert!(asked("w1") && asked("w2") && !asked("w3"));
}
