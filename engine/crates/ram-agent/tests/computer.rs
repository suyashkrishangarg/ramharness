//! The `computer` tool in the loop (ADR 0048), with a fake desktop: a
//! screenshot reaches the model as a picture, a click lands in screen
//! pixels, a model that cannot see is not offered the tool, and the policy
//! stops actions it does not allow.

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
use ram_agent::computer::Button;
use ram_agent::computer::Computer;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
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
        self.requests.lock().expect("requests").push(request);
        let reply = self.replies.lock().expect("replies").pop_front();
        Box::pin(async move {
            reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))
        })
    }
}

#[derive(Default)]
struct FakeDesktop {
    log: Mutex<Vec<String>>,
}

impl Desktop for FakeDesktop {
    fn capture(&self) -> Result<Frame, String> {
        Ok(Frame {
            width: 1920,
            height: 1080,
            rgba: vec![90; 1920 * 1080 * 4],
        })
    }
    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        self.log.lock().expect("log").push(format!("move {x} {y}"));
        Ok(())
    }
    fn cursor(&self) -> Result<(i32, i32), String> {
        Ok((0, 0))
    }
    fn press(&self, button: Button) -> Result<(), String> {
        self.log
            .lock()
            .expect("log")
            .push(format!("press {button:?}"));
        Ok(())
    }
    fn release(&self, button: Button) -> Result<(), String> {
        self.log
            .lock()
            .expect("log")
            .push(format!("release {button:?}"));
        Ok(())
    }
    fn type_text(&self, text: &str) -> Result<(), String> {
        self.log.lock().expect("log").push(format!("type {text}"));
        Ok(())
    }
    fn keys(&self, keys: &[String]) -> Result<(), String> {
        self.log.lock().expect("log").push(keys.join("+"));
        Ok(())
    }
    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        self.log
            .lock()
            .expect("log")
            .push(format!("scroll {down} {right}"));
        Ok(())
    }
}

fn call(id: &str, arguments: &str) -> ModelReply {
    ModelReply {
        tool_calls: vec![ModelToolCall {
            id: id.to_string(),
            name: "computer".to_string(),
            arguments: arguments.to_string(),
            extra: None,
        }],
        ..ModelReply::default()
    }
}

fn text(reply: &str) -> ModelReply {
    ModelReply {
        text: reply.to_string(),
        ..ModelReply::default()
    }
}

/// One turn; `read_only` adds a read-only policy with no one to ask.
async fn turn(
    replies: Vec<ModelReply>,
    vision: bool,
    read_only: bool,
) -> (Vec<ModelRequest>, Vec<String>) {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .unwrap_or_else(|err| panic!("dispatcher: {}", err.render())),
    );
    let profile =
        Profile::build(ProfileKind::Standard, workspace.path(), &shells).with_vision(vision);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let desktop = Arc::new(FakeDesktop::default());
    let mut agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_computer(Arc::new(Computer::new(desktop.clone())));
    if read_only {
        let engine = ram_policy::PolicyEngine::new(
            ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
                .with_sandboxed(true),
        )
        .expect("policy");
        agent = agent.with_policy(Arc::new(engine), None);
    }
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("computer"),
    )
    .expect("spawn");
    let summary = session
        .prompt("use the computer")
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
    let requests = requests.lock().expect("requests").clone();
    let log = desktop.log.lock().expect("log").clone();
    (requests, log)
}

#[tokio::test]
async fn a_screenshot_is_seen_and_a_click_lands_on_the_screen() {
    let (requests, log) = turn(
        vec![
            call("c1", r#"{"action":"screenshot"}"#),
            call("c2", r#"{"action":"left_click","coordinate":[640,360]}"#),
            text("clicked"),
        ],
        true,
        false,
    )
    .await;
    assert!(
        requests[0].tools.iter().any(|tool| tool.name == "computer"),
        "offered to a model that sees"
    );
    // The second request carries the screenshot as a picture.
    let pictured = requests[1]
        .messages
        .iter()
        .find(|message| !message.images.is_empty())
        .expect("a picture");
    assert!(pictured.images[0].starts_with("data:image/png;base64,"));
    let result = requests[1]
        .messages
        .iter()
        .find(|message| message.tool_call_id.as_deref() == Some("c1"))
        .expect("result");
    assert!(
        result
            .content
            .contains("Screenshot 1280x720 (the screen is 1920x1080)"),
        "{}",
        result.content
    );
    // 640,360 in the 1280x720 picture is 960,540 on the screen.
    assert_eq!(log, ["move 960 540", "press Left", "release Left"]);
}

#[tokio::test]
async fn a_blind_model_is_not_offered_the_tool() {
    let (requests, log) = turn(vec![text("no tools")], false, false).await;
    assert!(!requests[0].tools.iter().any(|tool| tool.name == "computer"));
    assert!(log.is_empty());
}

#[tokio::test]
async fn read_only_mode_with_no_one_to_ask_keeps_hands_off() {
    let (requests, log) = turn(
        vec![call("c1", r#"{"action":"screenshot"}"#), text("stopped")],
        true,
        true,
    )
    .await;
    let result = requests[1]
        .messages
        .iter()
        .find(|message| message.tool_call_id.as_deref() == Some("c1"))
        .expect("result");
    assert!(result.content.contains("denied"), "{}", result.content);
    assert!(
        requests[1]
            .messages
            .iter()
            .all(|message| message.images.is_empty()),
        "no screenshot was taken"
    );
    assert!(log.is_empty());
}
