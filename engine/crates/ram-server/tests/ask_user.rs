//! `ask_user` end to end: offered only when the approver can answer, the
//! model's questions reach it, and the answers come back as the result.

use std::sync::Arc;
use std::time::Duration;

use ram_agent::Approver;
use ram_agent::approval::AnswerFuture;
use ram_agent::approval::ApprovalFuture;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_server::AgentOptions;
use ram_server::ProviderSpec;
use serde_json::Value;
use serde_json::json;

fn sse(chunks: &[String]) -> String {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn text(content: &str) -> String {
    sse(&[
        json!({"choices":[{"delta":{"content":content}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_string(),
    ])
}

fn ask_call() -> String {
    let arguments = json!({"questions": [{"question": "Which database?", "header": "DB",
        "multiSelect": false, "options": [
            {"label": "SQLite", "description": "a file"},
            {"label": "Postgres", "description": "a server"}]}]});
    sse(&[
        json!({"choices":[{"delta":{"tool_calls":[{"index": 0, "id": "call_ask", "type": "function",
            "function": {"name": "ask_user", "arguments": arguments.to_string()}}]}}]})
        .to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

fn model_server(respond: fn(&str) -> String) -> (String, std::sync::mpsc::Receiver<String>) {
    let Ok(server) = tiny_http::Server::http("127.0.0.1:0") else {
        panic!("tiny_http");
    };
    let Some(addr) = server.server_addr().to_ip() else {
        panic!("no address");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let reply = respond(&body);
            let _ = tx.send(body);
            let Ok(header) = tiny_http::Header::from_bytes("Content-Type", "text/event-stream")
            else {
                return;
            };
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply.into_bytes()),
                None,
                None,
            ));
        }
    });
    (format!("http://{addr}/v1"), rx)
}

/// Answers "Postgres", and records the questions it was asked.
struct User {
    can_answer: bool,
    asked: std::sync::Mutex<Vec<Value>>,
}

impl Approver for User {
    fn ask(&self, _: &str, _: &str, _: &str, _: &Value) -> ApprovalFuture {
        Box::pin(async { true })
    }
    fn can_answer_questions(&self) -> bool {
        self.can_answer
    }
    fn question(&self, questions: &Value) -> AnswerFuture {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(questions.clone());
        Box::pin(async { Some(json!({"Which database?": "Postgres"})) })
    }
}

async fn turn(can_answer: bool) -> (String, Vec<String>, Arc<User>) {
    let (base_url, bodies) = model_server(|body| {
        if body.contains("The user answered") {
            text("using Postgres")
        } else if body.contains("\"name\":\"ask_user\"") {
            ask_call()
        } else {
            text("no question tool")
        }
    });
    let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).unwrap_or_else(|err| panic!("{err}"));
    let user = Arc::new(User {
        can_answer,
        asked: std::sync::Mutex::new(Vec::new()),
    });
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        approver: Some(user.clone() as Arc<dyn Approver>),
        ..AgentOptions::default()
    };
    let provider = spec
        .build_for(&workspace, &options)
        .unwrap_or_else(|err| panic!("provider: {err}"));
    let session = SessionActor::spawn(SessionConfig::new(temp.path().join("s"), provider))
        .unwrap_or_else(|err| panic!("session: {err}"));
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt("set up storage").await?.wait().await
    })
    .await
    .unwrap_or_else(|err| panic!("in time: {err}"))
    .unwrap_or_else(|err| panic!("turn: {err}"));
    let _ = session.shutdown().await;
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    (summary.message, bodies.try_iter().collect(), user)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_asks_and_reads_the_users_answer() {
    let (message, bodies, user) = turn(true).await;
    assert_eq!(message, "using Postgres");
    let asked = user
        .asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0][0]["question"], "Which database?");
    let last = bodies.last().cloned().unwrap_or_default();
    assert!(last.contains("Which database? -> Postgres"), "{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_someone_to_answer_the_tool_is_not_offered() {
    let (message, bodies, user) = turn(false).await;
    assert_eq!(message, "no question tool");
    assert!(
        bodies
            .iter()
            .all(|body| !body.contains("\"name\":\"ask_user\""))
    );
    assert!(
        user.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
}
