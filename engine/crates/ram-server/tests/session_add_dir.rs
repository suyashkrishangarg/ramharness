//! `session/add_dir` (`/add-dir` during a session): from the next turn the
//! file tools may use the folder, the model is told in a note, DirectoryAdded
//! hooks run with `source: slash_command`, and roots, the session store and
//! missing folders are refused.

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

async fn add_dir(server: &Server, directory: &str) -> Result<Value, String> {
    server
        .handle(
            "session/add_dir",
            Some(json!({"session_id": "s", "directory": directory})),
            &NullNotifier,
        )
        .await
        .map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn a_folder_added_during_a_session_is_usable_from_the_next_turn() {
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
    let extra = temp.path().join("extra");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("workspace");
    std::fs::create_dir_all(&extra).expect("extra");
    std::fs::write(extra.join("notes.txt"), "EXTRA-CONTENT-31").expect("notes");
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {"DirectoryAdded": [
            {"hooks": [{"type": "command", "command": "echo hook saw the new folder"}]},
        ]}})
        .to_string(),
    )
    .expect("settings");
    let root = temp.path().join("root");
    let server = Server::new(
        ServerConfig::new(&root, &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url,
                model: "reader".to_string(),
                key_env: None,
                key_required: false,
            })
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
    let notes = extra.join("notes.txt").display().to_string();

    let before = prompt(&server, &format!("READ {notes}")).await;
    assert!(!before.contains("EXTRA-CONTENT-31"), "{before}");

    // Refused: a root, the session store, the workspace, a missing folder.
    let drive_root = std::path::Path::new(&notes)
        .ancestors()
        .last()
        .expect("root")
        .display()
        .to_string();
    for (bad, why) in [
        (drive_root.as_str(), "filesystem root"),
        (&*root.display().to_string(), "session logs"),
        (".ramharness", "already in the workspace"),
        ("no-such-folder", ""),
    ] {
        let err = add_dir(&server, bad).await.expect_err(bad);
        assert!(err.contains(why), "{bad}: {err}");
    }

    let added = add_dir(&server, &extra.display().to_string())
        .await
        .expect("add");
    assert_eq!(added["added"], true);
    let again = add_dir(&server, &extra.display().to_string())
        .await
        .expect("add again");
    assert_eq!(again["added"], false);

    let after = prompt(&server, &format!("READ {notes}")).await;
    assert!(after.contains("EXTRA-CONTENT-31"), "{after}");
    assert!(
        after.contains("to this session (/add-dir)"),
        "the model is told: {after}"
    );
    assert!(after.contains("hook saw the new folder"), "{after}");
    let later = prompt(&server, "hello").await;
    assert!(!later.contains("(/add-dir)"), "told once: {later}");
    server.shutdown().await;
    assert!(
        root.join("s").join("added_dirs.json").is_file(),
        "kept for resume"
    );
}
