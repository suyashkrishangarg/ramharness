//! `--add-dir`: a folder added to the workspace is named to the model, runs
//! DirectoryAdded hooks at the first turn, and must exist.

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// Answers each request with the messages after the last reply (all of
/// them, system prompt included, on the first), joined.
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
            // This turn's input: the messages after the last reply.
            let messages = asked["messages"].as_array().cloned().unwrap_or_default();
            let start = messages
                .iter()
                .rposition(|message| message["role"] == "assistant")
                .map_or(0, |at| at + 1);
            let seen: Vec<String> = messages[start..]
                .iter()
                .map(|message| match &message["content"] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect();
            let reply = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content": seen.join("\n---\n")}}]}),
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
            );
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

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn an_added_folder_is_named_to_the_model_and_runs_directory_added_hooks() {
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
    let shared = temp.path().join("shared");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("workspace");
    std::fs::create_dir_all(&shared).expect("shared");
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {"DirectoryAdded": [
            {"hooks": [{"type": "command", "command": "echo shared folder is read-mostly"}]},
        ]}})
        .to_string(),
    )
    .expect("settings");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "echoer".to_string(),
        key_env: None,
        key_required: false,
    };
    let config = |dirs: Vec<std::path::PathBuf>| {
        ServerConfig::new(temp.path().join("root"), &workspace)
            .with_provider(spec.clone())
            .with_trust(ram_policy::ProjectTrust::Trusted)
            .with_checkpoints(false)
            .with_added_dirs(dirs)
    };
    let server = Server::new(config(vec![shared.clone()])).expect("server");
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let first = server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": "hi"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    let seen = first["message"].as_str().unwrap_or_default().to_string();
    let canonical = ram_server::rewind::canonical(&shared);
    assert!(
        seen.contains(&format!(
            "These folders were added to the workspace: you may also read and write in them, with absolute paths: {}.",
            canonical.display()
        )),
        "{seen}"
    );
    assert!(seen.contains("shared folder is read-mostly"), "{seen}");
    let second = server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": "again"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    let again = second["message"].as_str().unwrap_or_default();
    assert!(
        !again.contains("read-mostly"),
        "the hook runs at the first turn only: {again}"
    );
    server.shutdown().await;

    let missing = Server::new(config(vec![temp.path().join("nope")])).expect("server");
    let err = missing
        .handle(
            "session/start",
            Some(json!({"session_id": "m"})),
            &NullNotifier,
        )
        .await
        .expect_err("a missing folder stops the session");
    assert!(err.to_string().contains("--add-dir"), "{err}");
    missing.shutdown().await;
}
