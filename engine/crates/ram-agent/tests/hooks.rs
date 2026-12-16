//! Hooks through the real session actor, dispatcher and log: every hook
//! point in one turn, and a replay that rebuilds what the model saw.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;

use ram_agent::AgentLoop;
use ram_agent::ModelClient;
use ram_agent::ModelReply;
use ram_agent::ModelRequest;
use ram_agent::ModelToolCall;
use ram_agent::Profile;
use ram_agent::ProfileKind;
use ram_agent::hooks::Hooks;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_events::kinds;
use ram_events::segment::replay_session;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;
use tokio_util::sync::CancellationToken;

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
        extra: None,
    }
}

fn text_reply(text: &str) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        ..ModelReply::default()
    }
}

/// The same four hooks in the shell of this platform.
fn settings() -> serde_json::Value {
    let (context, deny, note, stop) = if cfg!(windows) {
        (
            "echo the deploy key is in vault",
            "echo no new files here 1>&2 & exit /b 2",
            r#"echo {"decision":"block","reason":"cite the file you read"}"#,
            "if exist stop.flag (exit /b 0) else (type nul > stop.flag & echo run the tests first 1>&2 & exit /b 2)",
        )
    } else {
        (
            "echo the deploy key is in vault",
            "echo no new files here >&2; exit 2",
            r#"echo '{"decision":"block","reason":"cite the file you read"}'"#,
            "if [ -f stop.flag ]; then exit 0; fi; touch stop.flag; echo run the tests first >&2; exit 2",
        )
    };
    let hook = |command: &str| json!([{"hooks": [{"type": "command", "command": command}]}]);
    json!({"hooks": {
        "UserPromptSubmit": hook(context),
        "PreToolUse": [{"matcher": "write", "hooks": [{"type": "command", "command": deny}]}],
        "PostToolUse": [{"matcher": "read", "hooks": [{"type": "command", "command": note}]}],
        "Stop": hook(stop),
    }})
}

#[tokio::test(flavor = "multi_thread")]
async fn every_hook_point_acts_and_replays_identically() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha\n").expect("seed");
    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        Arc::new(
            ToolDispatcher::new(
                workspace.path(),
                workspace_policy(workspace.path(), &shells),
                Arc::new(LocalBackend::new()),
            )
            .expect("dispatcher"),
        )
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings());
    assert!(notes.is_empty(), "{notes:?}");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("w1", "write", r#"{"path":"x.txt","content":"x"}"#),
                    call("r1", "read", r#"{"path":"a.txt"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
            text_reply("done, from a.txt"),
        ])),
        requests: requests.clone(),
    };
    let agent =
        AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone()).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("hooks"),
    )
    .expect("spawn");
    let summary = session
        .prompt("make x.txt and read a.txt")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(summary.message, "done, from a.txt");
    assert!(
        !workspace.path().join("x.txt").exists(),
        "the hook let the write run"
    );

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(requests.len(), 3);
    // UserPromptSubmit: context after the prompt.
    let first = requests[0].messages.last().expect("context");
    assert_eq!(
        first.content,
        "[UserPromptSubmit hook] the deploy key is in vault"
    );
    // PreToolUse refused the write; PostToolUse added a note to the read.
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert!(results[0].contains("no new files here"), "{}", results[0]);
    assert!(results[1].contains("alpha"), "{}", results[1]);
    assert!(
        results[1].contains("[PostToolUse hook] cite the file you read"),
        "{}",
        results[1]
    );
    // Stop sent the model back once.
    let back = requests[2].messages.last().expect("stop note");
    assert_eq!(back.content, "[Stop hook] run the tests first");

    let replay = replay_session(sessions.path().join("hooks"), true).expect("replay");
    assert!(replay.events.iter().any(|event| {
        event.kind == kinds::POLICY_DECISION
            && event.payload["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("PreToolUse hook: no new files here"))
    }));
    assert_eq!(
        replay
            .events
            .iter()
            .filter(|event| event.kind == kinds::HOOK_FEEDBACK)
            .count(),
        2
    );

    // A resumed session sees what the model saw, hook text included.
    let history = ram_core::history_from_log(sessions.path(), "hooks").expect("history");
    let rebuilt = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    )
    .initial_messages(&history.messages, "next");
    let live: Vec<(String, String)> = requests[2]
        .messages
        .iter()
        .map(|m| (format!("{:?}", m.role), m.content.clone()))
        .collect();
    let replayed: Vec<(String, String)> = rebuilt[..live.len()]
        .iter()
        .map(|m| (format!("{:?}", m.role), m.content.clone()))
        .collect();
    assert_eq!(replayed, live);
}
