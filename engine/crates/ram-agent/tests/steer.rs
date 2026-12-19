//! Steering (ADR 0049): a message the user sends while a turn runs reaches
//! the model at its next call, and one sent during the last call keeps the
//! turn going instead of being lost.

#![allow(clippy::expect_used)] // a test: a failed setup should panic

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
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_agent::steer::Steering;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use tokio_util::sync::CancellationToken;

struct ScriptedModel {
    replies: Mutex<VecDeque<ModelReply>>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    /// Sent by "the user" while the given model call runs (0-based).
    steer_during: Option<(usize, &'static str)>,
    steering: Arc<Steering>,
    accepted: Arc<Mutex<Vec<bool>>>,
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
        let mut requests = self.requests.lock().expect("requests");
        if let Some((at, text)) = self.steer_during
            && requests.len() == at
        {
            let accepted = self.steering.push(text);
            self.accepted.lock().expect("accepted").push(accepted);
        }
        requests.push(request);
        drop(requests);
        let reply = self.replies.lock().expect("replies").pop_front();
        Box::pin(async move {
            reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))
        })
    }
}

fn text(reply: &str) -> ModelReply {
    ModelReply {
        text: reply.to_string(),
        ..ModelReply::default()
    }
}

fn shell(id: &str) -> ModelReply {
    ModelReply {
        tool_calls: vec![ModelToolCall {
            id: id.to_string(),
            name: "list_dir".to_string(),
            arguments: "{\"path\":\".\"}".to_string(),
            extra: None,
        }],
        ..ModelReply::default()
    }
}

/// One turn; returns the requests the model saw and whether the steer was
/// accepted.
async fn turn(
    replies: Vec<ModelReply>,
    steer_during: Option<(usize, &'static str)>,
) -> (Vec<String>, Vec<bool>, Arc<Steering>) {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .unwrap_or_else(|err| panic!("dispatcher: {}", err.render())),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let steering = Arc::new(Steering::default());
    let accepted = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
        steer_during,
        steering: steering.clone(),
        accepted: accepted.clone(),
    };
    let agent =
        AgentLoop::new(Arc::new(model), dispatcher, profile).with_steering(steering.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("steer"),
    )
    .expect("spawn");
    let summary = session
        .prompt("tidy the folder")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(
        summary.status,
        ram_core::TurnStatus::Completed,
        "{}",
        summary.message
    );
    let seen = requests
        .lock()
        .expect("requests")
        .iter()
        .map(|request| format!("{:?}", request.messages))
        .collect();
    let accepted = accepted.lock().expect("accepted").clone();
    (seen, accepted, steering)
}

const STEER: &str = "[the user, while you worked] only touch the docs folder";

#[tokio::test]
async fn a_steer_sent_during_a_step_reaches_the_next_model_call() {
    let (seen, accepted, _) = turn(
        vec![shell("a"), text("done, docs only")],
        Some((0, "only touch the docs folder")),
    )
    .await;
    assert_eq!(accepted, vec![true]);
    assert_eq!(seen.len(), 2, "{seen:#?}");
    assert!(!seen[0].contains(STEER));
    assert!(seen[1].contains(STEER), "{}", seen[1]);
}

#[tokio::test]
async fn a_steer_sent_during_the_last_call_keeps_the_turn_going() {
    let (seen, accepted, steering) = turn(
        vec![text("all tidy"), text("ok, docs only")],
        Some((0, "only touch the docs folder")),
    )
    .await;
    assert_eq!(accepted, vec![true]);
    assert_eq!(seen.len(), 2, "the turn went on: {seen:#?}");
    assert!(seen[1].contains(STEER), "{}", seen[1]);
    assert!(!steering.push("after the turn"), "steering closed with it");
}

#[tokio::test]
async fn without_a_steer_the_turn_ends_as_before() {
    let (seen, accepted, _) = turn(vec![text("all tidy")], None).await;
    assert!(accepted.is_empty());
    assert_eq!(seen.len(), 1);
}
