//! `/goal`: a turn that goes on until its work is done.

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
use ram_core::TurnStatus;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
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
            // A 4xx: an error that a goal does not wait out.
            reply.ok_or_else(|| ram_core::CoreError::Provider("HTTP 400: script ran out".into()))
        })
    }
}

fn says(text: &str) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        ..ModelReply::default()
    }
}

fn writes(path: &str) -> ModelReply {
    ModelReply {
        tool_calls: vec![ModelToolCall {
            id: format!("write-{path}"),
            name: "write".to_string(),
            arguments: format!("{{\"path\":\"{path}\",\"content\":\"text\\n\"}}"),
            extra: None,
        }],
        ..ModelReply::default()
    }
}

/// The turn's message, and the last message of each request.
async fn turn(prompt: &str, replies: Vec<ModelReply>) -> (String, Vec<String>) {
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("workspace: {err}"));
    let sessions = tempfile::tempdir().unwrap_or_else(|err| panic!("sessions: {err}"));
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .unwrap_or_else(|err| panic!("dispatcher: {}", err.render())),
    );
    let mut profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    // A goal is not bound to the steps of a turn.
    profile.max_steps = 2;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("goal"),
    )
    .unwrap_or_else(|err| panic!("spawn: {err}"));
    let summary = session
        .prompt(prompt)
        .await
        .unwrap_or_else(|err| panic!("prompt: {err}"))
        .wait()
        .await
        .unwrap_or_else(|err| panic!("turn: {err}"));
    session
        .shutdown()
        .await
        .unwrap_or_else(|err| panic!("shutdown: {err}"));
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let asked = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .map(|request| {
            let last = request.messages.last();
            last.map(|message| message.content.clone())
                .unwrap_or_default()
        })
        .collect();
    (summary.message, asked)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_goes_on_until_the_check_and_the_second_look_agree() {
    let (message, asked) = turn(
        "/goal --check \"cat a.txt\" write a.txt and b.txt",
        vec![
            says("Both are written."),
            writes("a.txt"),
            says("Now a.txt is there."),
            says("{\"done\": false, \"missing\": [\"b.txt\"]}"),
            writes("b.txt"),
            says("Both are there."),
            says("I looked.\n{\"done\": true}"),
        ],
    )
    .await;
    assert_eq!(
        message,
        "Both are there.\n\n[goal] Done: `cat a.txt` passed, and a second look at the files found nothing missing."
    );
    assert!(
        asked[0].starts_with("[goal] You work on this until it is done"),
        "{}",
        asked[0]
    );
    assert!(
        asked[1].contains("Not done yet. `cat a.txt` ended with exit=1."),
        "{}",
        asked[1]
    );
    assert!(
        asked[3].contains("What was asked:\nwrite a.txt and b.txt"),
        "{}",
        asked[3]
    );
    assert!(
        asked[3].contains("The worker's reply:\nNow a.txt is there."),
        "{}",
        asked[3]
    );
    assert!(asked[4].contains("Still missing:\n- b.txt"), "{}", asked[4]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_that_stands_still_ends_and_says_so() {
    let (message, _) = turn(
        "/goal --check \"cat a.txt\" write a.txt",
        vec![says("It is there."), says("It really is there.")],
    )
    .await;
    assert!(
        message.starts_with(
            "It really is there.\n\n[goal] Not finished: two replies in a row did no more work on it. `cat a.txt` ended with exit=1."
        ),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_stops_for_what_only_the_user_can_give() {
    let (message, _) = turn(
        "/goal send the invoice",
        vec![says("Which address?"), says("{\"question\": true}")],
    )
    .await;
    assert_eq!(
        message,
        "Which address?\n\n[goal] Not finished: it needs your answer. Send /goal with it to go on."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_without_a_task_says_how_to_write_one() {
    let (message, asked) = turn("/goal --for 8h", Vec::new()).await;
    assert!(message.starts_with("say what to do: /goal"), "{message}");
    assert_eq!(asked.len(), 0);
}
