//! The `task` tool: a parent session hands work to child sessions.
//!
//! A local SSE server plays the model and answers by what each request
//! holds, since the two children run at the same time.

use std::time::Duration;

use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_server::AgentOptions;
use ram_server::ProviderSpec;
use ram_server::SubagentHome;

fn sse(chunks: &[String]) -> String {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn text(content: &str) -> String {
    sse(&[
        serde_json::json!({"choices":[{"delta":{"content":content}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_string(),
    ])
}

fn two_tasks() -> String {
    let call = |index: u32, prompt: &str| {
        serde_json::json!({"index": index, "id": format!("call_{index}"), "type": "function",
            "function": {"name": "task",
                "arguments": serde_json::json!({"description": "look", "prompt": prompt}).to_string()}})
    };
    sse(&[
        serde_json::json!({"choices":[{"delta":{"tool_calls":[call(0, "CHILD-A: find the code"), call(1, "CHILD-B: find the code")]}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

/// Answers every request until the test ends; returns the base URL and the
/// request bodies.
fn model_server() -> (String, std::sync::mpsc::Receiver<String>) {
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(server) => server,
        Err(err) => panic!("tiny_http: {err}"),
    };
    let Some(addr) = server.server_addr().to_ip() else {
        panic!("tiny_http did not bind an IP listener");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let reply = if body.contains("\"role\":\"tool\"") {
                text("both children answered")
            } else if body.contains("CHILD-A") {
                text("code A is 4417")
            } else if body.contains("CHILD-B") {
                text("code B is 9902")
            } else {
                two_tasks()
            };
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

#[tokio::test(flavor = "multi_thread")]
async fn a_parent_runs_two_subagents_and_reads_their_answers() {
    let (base_url, bodies) = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    let root = temp.path().join("sessions");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        subagents: Some(SubagentHome {
            root: root.clone(),
            parent: "parent".to_string(),
        }),
        ..AgentOptions::default()
    };
    let provider = spec.build_for(&workspace, &options).expect("provider");
    let session =
        SessionActor::spawn(SessionConfig::new(&root, provider).with_session_id("parent"))
            .expect("session");
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt("PARENT: get both codes").await?.wait().await
    })
    .await
    .expect("in time")
    .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed);
    assert_eq!(summary.message, "both children answered");
    assert!(root.join("parent-task-1").is_dir());
    assert!(root.join("parent-task-2").is_dir());

    let bodies: Vec<String> = bodies.try_iter().collect();
    // The parent offered the task tool; the children did not.
    let parent_first = bodies
        .iter()
        .find(|b| b.contains("PARENT"))
        .expect("parent request");
    assert!(parent_first.contains("\"name\":\"task\""));
    for child in bodies
        .iter()
        .filter(|b| b.contains("CHILD-A: find") && !b.contains("PARENT"))
    {
        assert!(
            !child.contains("\"name\":\"task\""),
            "a child was offered subagents"
        );
    }
    // The parent's last request carries both answers as tool results.
    let last = bodies
        .iter()
        .find(|b| b.contains("\"role\":\"tool\""))
        .expect("final request");
    assert!(last.contains("code A is 4417"), "{last}");
    assert!(last.contains("code B is 9902"), "{last}");
    assert!(last.contains("[subagent session parent-task-"));
}
