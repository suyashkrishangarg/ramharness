//! Auto memory across sessions: what one session saves, the next one's
//! system prompt shows. One test: it sets `RAMHARNESS_USER_HOME`.

use std::time::Duration;

use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_server::AgentOptions;
use ram_server::ProviderSpec;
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

fn save_call() -> String {
    let arguments = json!({"op": "save", "name": "user-prefers-tabs",
        "description": "The user indents with tabs", "content": "Use tabs, never spaces."});
    sse(&[
        json!({"choices":[{"delta":{"tool_calls":[{"index": 0, "id": "call_mem", "type": "function",
            "function": {"name": "memory", "arguments": arguments.to_string()}}]}}]})
        .to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

async fn one_turn(
    base_url: &str,
    workspace: &std::path::Path,
    root: &std::path::Path,
    prompt: &str,
) {
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url: base_url.to_string(),
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    // As `run` and `serve` do: the sandbox's home and temp outside the workspace.
    let options = AgentOptions {
        profile: "standard".to_string(),
        sandbox_root: Some(root.join("sandbox")),
        ..AgentOptions::default()
    };
    let provider = spec
        .build_for(workspace, &options)
        .unwrap_or_else(|err| panic!("{err}"));
    let session = SessionActor::spawn(SessionConfig::new(root, provider))
        .unwrap_or_else(|err| panic!("{err}"));
    tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt(prompt).await?.wait().await
    })
    .await
    .unwrap_or_else(|err| panic!("in time: {err}"))
    .unwrap_or_else(|err| panic!("turn: {err}"));
    let _ = session.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_memory_reaches_the_next_session() {
    let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|err| panic!("{err}"));
    // SAFETY: the only test in this binary.
    unsafe { std::env::set_var("RAMHARNESS_USER_HOME", &home) };
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).unwrap_or_else(|err| panic!("{err}"));
    let (base_url, bodies) = model_server(|body| {
        if body.contains("REMEMBER") && !body.contains("\"role\":\"tool\"") {
            save_call()
        } else {
            text("ok")
        }
    });
    one_turn(
        &base_url,
        &workspace,
        &temp.path().join("s"),
        "REMEMBER: I use tabs",
    )
    .await;
    let first: Vec<String> = bodies.try_iter().collect();
    assert!(first[0].contains("No memories yet."), "{}", first[0]);
    assert!(
        first[1].contains("Saved memory `user-prefers-tabs`."),
        "{}",
        first[1]
    );

    one_turn(&base_url, &workspace, &temp.path().join("s"), "hello again").await;
    let second: Vec<String> = bodies.try_iter().collect();
    assert!(
        second[0]
            .contains("- [user-prefers-tabs](user-prefers-tabs.md) — The user indents with tabs"),
        "{}",
        second[0]
    );
    // The notes live in the home folder, never in the workspace.
    let entries: Vec<String> = std::fs::read_dir(&workspace)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(entries.is_empty(), "{entries:?}");
}
