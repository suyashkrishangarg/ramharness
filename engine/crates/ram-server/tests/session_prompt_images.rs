//! `session/prompt` with `images` (a picture pasted in chat): the model gets
//! them with the prompt in one logged note, a model that takes no images is
//! told they were not attached, and anything but a small data:image URL is
//! refused.

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// A turn whose prompt is `READ <path>` first gets a `read` call for the
/// path; otherwise the
/// reply is this turn's input (since the last final reply), joined.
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
            let answered = turn.iter().any(|message| message["role"] == "tool");
            let path = turn
                .iter()
                .filter(|message| message["role"] == "user")
                .find_map(|message| text(message).strip_prefix("READ ").map(str::to_string))
                .filter(|_| !answered);
            let reply = match path {
                Some(path) => {
                    let arguments = json!({"path": path}).to_string();
                    let call = json!({"choices":[{"delta":{"tool_calls":[{
                        "index": 0, "id": "call_1", "type": "function",
                        "function": {"name": "read", "arguments": arguments}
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

/// A 1x1 PNG.
const PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=";

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn server(temp: &std::path::Path, name: &str, vision: bool) -> Server {
    let workspace = temp.join(name);
    std::fs::create_dir_all(&workspace).expect("workspace");
    let server = Server::new(
        ServerConfig::new(temp.join(format!("{name}-root")), &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url: model_server(),
                model: "reader".to_string(),
                key_env: None,
                key_required: false,
            })
            .with_vision(vision)
            .with_trust(ram_policy::ProjectTrust::Trusted)
            .with_checkpoints(false),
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
    server
}

async fn prompt(server: &Server, prompt: &str, images: Vec<&str>) -> Result<String, String> {
    server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": prompt, "images": images})),
            &NullNotifier,
        )
        .await
        .map(|answer| answer["message"].as_str().unwrap_or_default().to_string())
        .map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn pasted_images_reach_the_model_with_the_prompt() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let sees = server(temp.path(), "sees", true).await;
    let seen = prompt(&sees, "what is in [Image #1]?", vec![PIXEL])
        .await
        .expect("prompt");
    assert!(seen.contains("what is in [Image #1]?"), "{seen}");
    assert!(
        seen.contains("[Image #1]: pasted with the prompt"),
        "{seen}"
    );
    assert!(seen.contains("image_url") && seen.contains(PIXEL), "{seen}");
    // Logged as a note with its images, so a resumed session has them.
    let events = sees
        .handle(
            "session/events",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("events");
    let notes: Vec<&Value> = events["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["kind"] == "context.note" && event["payload"]["source"] == "paste")
        .collect();
    assert_eq!(notes.len(), 1, "{events}");
    assert_eq!(notes[0]["payload"]["images"], json!([PIXEL]));

    // Refused before the turn starts.
    for (bad, why) in [
        ("data:text/plain;base64,AAAA", "image 1 is not a data:image"),
        ("https://example.com/a.png", "image 1 is not a data:image"),
        ("data:image/png;base64,AA AA", "not valid base64"),
    ] {
        let err = prompt(&sees, "x", vec![bad]).await.expect_err(bad);
        assert!(err.contains(why), "{bad}: {err}");
    }
    let many = vec![PIXEL; 21];
    let err = prompt(&sees, "x", many).await.expect_err("too many");
    assert!(err.contains("at most 20"), "{err}");

    // A model that takes no images is told, and gets no image.
    let blind = server(temp.path(), "blind", false).await;
    let seen = prompt(&blind, "what is in [Image #1]?", vec![PIXEL])
        .await
        .expect("prompt");
    assert!(
        seen.contains("[1 pasted image(s) not attached: this model does not take images]"),
        "{seen}"
    );
    assert!(!seen.contains("image_url"), "{seen}");

    // The model chosen later decides, not the one the session began with.
    let folder = home.join(".ramharness");
    std::fs::create_dir_all(&folder).expect("folder");
    let provider = json!({"schema": "ramharness.providers.v1", "providers": {"bed": {"title": "Bed", "base_url": model_server()}}});
    std::fs::write(folder.join("providers.json"), provider.to_string()).expect("providers");
    for (vision, model) in [(true, "bed:plain"), (false, "bed:plain")] {
        blind
            .handle(
                "session/model",
                Some(json!({"session_id": "s", "model": model, "vision": vision})),
                &NullNotifier,
            )
            .await
            .expect("switch");
        let seen = prompt(&blind, "and [Image #1]?", vec![PIXEL])
            .await
            .expect("prompt");
        assert_eq!(seen.contains("image_url"), vision, "{seen}");
    }
}
