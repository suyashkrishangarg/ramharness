//! `session/rewind`: an open session's workspace goes back to the checkpoint
//! a turn took before its first change, through the session's own actor (no
//! second process opens its log), and the model reads a note about it on the
//! next turn. Clients such as the VS Code extension and the desktop app use
//! it for "Undo changes".

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// A turn whose prompt holds `WRITE <path>` first gets a `read` of the file,
/// then a `write` that puts "changed" in it; otherwise the reply is this
/// turn's input (since the last final reply), joined.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip listener");
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            let messages = asked["messages"].as_array().cloned().unwrap_or_default();
            let start = messages
                .iter()
                .rposition(|message| {
                    message["role"] == "assistant"
                        && message["tool_calls"].as_array().is_none_or(Vec::is_empty)
                })
                .map_or(0, |at| at + 1);
            let turn = &messages[start..];
            let text = |message: &Value| match &message["content"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let answered = turn
                .iter()
                .filter(|message| message["role"] == "tool")
                .count();
            let path = turn
                .iter()
                .filter(|message| message["role"] == "user")
                .find_map(|message| {
                    let text = text(message);
                    let at = text.find("WRITE ")? + "WRITE ".len();
                    text[at..]
                        .lines()
                        .next()
                        .map(|path| path.trim().to_string())
                })
                .filter(|_| answered < 2);
            let reply = match path {
                Some(path) => {
                    // The write tool overwrites only a file read this session.
                    let (name, arguments) = if answered == 0 {
                        ("read", json!({"path": path}))
                    } else {
                        ("write", json!({"path": path, "content": "changed\n"}))
                    };
                    let call = json!({"choices":[{"delta":{"tool_calls":[{
                        "index": 0, "id": format!("call_{answered}"), "type": "function",
                        "function": {"name": name, "arguments": arguments.to_string()}
                    }]}}]});
                    format!(
                        "data: {call}\n\ndata: {}\n\ndata: [DONE]\n\n",
                        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#
                    )
                }
                None => {
                    let seen: Vec<String> = turn.iter().map(text).collect();
                    format!(
                        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                        json!({"choices":[{"delta":{"content": seen.join("\n---\n")}}]}),
                        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
                    )
                }
            };
            let header =
                tiny_http::Header::from_bytes("Content-Type", "text/event-stream").expect("header");
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply.into_bytes()),
                None,
                None,
            ));
        }
    });
    format!("http://{addr}/v1")
}

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn prompt(server: &Server, prompt: &str) -> String {
    let answer = server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": prompt})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    answer["message"].as_str().unwrap_or_default().to_string()
}

async fn rewind(server: &Server, params: Value) -> Result<Value, String> {
    server
        .handle("session/rewind", Some(params), &NullNotifier)
        .await
        .map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn an_open_session_is_rewound_through_its_actor_and_the_model_is_told() {
    let base_url = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let file = workspace.join("greeting.txt");
    std::fs::write(&file, "hello\n").expect("file");
    // The session root sits inside the workspace (as `--root .sessions`
    // would put it): checkpoints leave it out, so the rewind does not try to
    // restore the session's own open log and index.
    let root = workspace.join(".sessions");
    let server = Server::new(
        ServerConfig::new(&root, &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url,
                model: "writer".to_string(),
                key_env: None,
                key_required: false,
            })
            .with_permissions(Some(ram_policy::PermissionMode::WorkspaceWrite), None)
            .with_trust(ram_policy::ProjectTrust::Trusted),
    )
    .expect("server");
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");

    // Nothing to rewind before a turn changed files.
    let err = rewind(&server, json!({"session_id": "s", "apply": true}))
        .await
        .expect_err("no checkpoint yet");
    assert!(err.contains("no checkpoints"), "{err}");

    prompt(&server, &format!("WRITE {}", file.display())).await;
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "changed\n");

    // The plan alone changes nothing.
    let plan = rewind(&server, json!({"session_id": "s"}))
        .await
        .expect("plan");
    assert_eq!(plan["applied"], false, "{plan}");
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "changed\n");

    // Applied: the file is back, while the session stays open.
    let done = rewind(&server, json!({"session_id": "s", "apply": true}))
        .await
        .expect("rewind");
    assert_eq!(done["applied"], true, "{done}");
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "hello\n");

    // The notice is a durable event, and the next turn's input carries it.
    let events = server
        .handle(
            "session/events",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("events");
    let notices: Vec<&Value> = events["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["kind"] == "system.notice")
        .collect();
    assert!(
        notices.iter().any(|event| event["payload"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("rewound the workspace"))),
        "{events}"
    );
    let seen = prompt(&server, "what changed?").await;
    assert!(seen.contains("rewound the workspace"), "{seen}");
}
