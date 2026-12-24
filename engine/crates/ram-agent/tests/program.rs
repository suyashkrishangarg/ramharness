//! `run_program` through the real session: what the model is offered, what it
//! reads, and that a program's calls meet the same hooks as direct ones.
#![allow(clippy::expect_used)]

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
use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::hooks::Hooks;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_agent::model::ToolSchema;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::Value;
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
        self.requests.lock().expect("requests").push(request);
        let reply = self.replies.lock().expect("replies").pop_front();
        Box::pin(async move {
            reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))
        })
    }
}

/// An MCP server with a list and prices, which notes what it was asked.
struct Shop {
    tools: &'static [&'static str],
    asked: Arc<Mutex<Vec<String>>>,
}

impl ExternalTools for Shop {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async {
            self.tools
                .iter()
                .map(|name| ToolSchema {
                    name: (*name).to_string(),
                    description: String::new(),
                    parameters: json!({"type": "object"}),
                })
                .collect()
        })
    }

    fn handles(&self, name: &str) -> bool {
        self.tools.contains(&name)
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        self.asked
            .lock()
            .expect("asked")
            .push(format!("{name} {arguments}"));
        let answer = match name {
            "mcp__shop__list" => json!(["tea", "salt", "gold"]).to_string(),
            _ => json!({"price": arguments["item"].as_str().map_or(0, str::len)}).to_string(),
        };
        Box::pin(async move { Ok(answer) })
    }
}

const BOTH: &[&str] = &["mcp__shop__list", "mcp__shop__price"];

/// One turn in which the model runs `code`; its requests and the shop's log.
async fn turn(
    tools: &'static [&'static str],
    settings: Value,
    code: &str,
) -> (Vec<ModelRequest>, Vec<String>) {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let shells = ShellInventory::discover();
    let dispatcher = ToolDispatcher::new(
        workspace.path(),
        workspace_policy(workspace.path(), &shells),
        Arc::new(LocalBackend::new()),
    )
    .expect("dispatcher");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![ModelToolCall {
                    id: "p1".to_string(),
                    name: "run_program".to_string(),
                    arguments: json!({ "code": code }).to_string(),
                    extra: None,
                }],
                ..ModelReply::default()
            },
            ModelReply {
                text: "done".to_string(),
                ..ModelReply::default()
            },
        ])),
        requests: requests.clone(),
    };
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let agent = AgentLoop::new(
        Arc::new(model),
        Arc::new(dispatcher),
        Profile::build(ProfileKind::Standard, workspace.path(), &shells),
    )
    .with_hooks(hooks)
    .with_external_tools(Arc::new(Shop {
        tools,
        asked: asked.clone(),
    }));
    let session =
        SessionActor::spawn(SessionConfig::new(sessions.path(), Arc::new(agent))).expect("spawn");
    let turn = session.prompt("prices").await.expect("prompt");
    turn.wait().await.expect("turn");
    session.shutdown().await.expect("shutdown");
    let requests = requests.lock().expect("requests").clone();
    let asked = asked.lock().expect("asked").clone();
    (requests, asked)
}

fn answer(requests: &[ModelRequest]) -> String {
    let last = requests.last().and_then(|request| request.messages.last());
    last.map(|message| message.content.clone())
        .unwrap_or_default()
}

fn offered(requests: &[ModelRequest]) -> bool {
    requests[0]
        .tools
        .iter()
        .any(|tool| tool.name == "run_program")
}

const PRICES: &str = "return tool('mcp__shop__list').map(item => { try { return item + tool('mcp__shop__price', { item }).price } catch (e) { return item + ' ' + e.message.split('\\n')[0] } })";

#[tokio::test(flavor = "multi_thread")]
async fn the_model_reads_the_end_and_not_every_answer() {
    let (requests, asked) = turn(BOTH, json!({}), PRICES).await;
    assert!(offered(&requests));
    assert_eq!(
        answer(&requests).trim_end(),
        "[called mcp__shop__list x1, mcp__shop__price x3]\n[\"tea3\",\"salt4\",\"gold4\"]"
    );
    assert_eq!(asked.len(), 4, "{asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hook_refuses_a_programs_call_like_a_direct_one() {
    let deny = if cfg!(windows) {
        "findstr gold >nul && (echo not for sale 1>&2 & exit /b 2) || exit /b 0"
    } else {
        "if grep -q gold; then echo not for sale >&2; exit 2; fi"
    };
    let settings = json!({"hooks": {"PreToolUse": [
        {"matcher": "mcp__shop__price", "hooks": [{"type": "command", "command": deny}]}
    ]}});
    let (requests, asked) = turn(BOTH, settings, PRICES).await;
    let text = answer(&requests);
    assert!(text.contains("tea3") && text.contains("salt4"), "{text}");
    assert!(text.contains("not for sale"), "{text}");
    assert!(!asked.iter().any(|call| call.contains("gold")), "{asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_reaches_nothing_but_mcp_tools_and_needs_two() {
    let (requests, asked) = turn(BOTH, json!({}), "tool('read', { path: 'a' })").await;
    assert!(
        answer(&requests).contains("not an MCP tool"),
        "{requests:?}"
    );
    assert!(asked.is_empty());
    let (requests, asked) = turn(&BOTH[..1], json!({}), PRICES).await;
    assert!(!offered(&requests));
    assert!(answer(&requests).contains("unknown_tool"));
    assert!(asked.is_empty());
}
