//! `UserPromptExpansion` hooks on `/command` prompts through the server:
//! one adds context to the expanded prompt, another blocks a command. One
//! test: it sets `RAMHARNESS_USER_HOME`.

use serde_json::Value;
use serde_json::json;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;

fn reply(content: &str) -> String {
    let chunks = [
        json!({"choices":[{"delta":{"content":content}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_string(),
    ];
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

/// A model that answers "ok" and hands every request body to the test.
fn model_server() -> (String, std::sync::mpsc::Receiver<String>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
    let addr = server
        .server_addr()
        .to_ip()
        .unwrap_or_else(|| panic!("no IP listener"));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let _ = tx.send(body);
            let Ok(header) = tiny_http::Header::from_bytes("Content-Type", "text/event-stream")
            else {
                return;
            };
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply("ok").into_bytes()),
                None,
                None,
            ));
        }
    });
    (format!("http://{addr}/v1"), rx)
}

async fn call(server: &Server, method: &str, params: Value) -> Result<Value, String> {
    server
        .handle(method, Some(params), &NullNotifier)
        .await
        .map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn expansion_hooks_add_context_or_block_a_command() {
    let (base_url, bodies) = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this binary has one test, so nothing reads the variable
    // while it is set.
    unsafe { std::env::set_var("RAMHARNESS_USER_HOME", &home) };
    let workspace = temp.path().join("work");
    let write = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    };
    write(
        workspace.join(".ramharness/commands/deploy.md"),
        "Deploy $ARGUMENTS to staging.",
    );
    write(
        workspace.join(".ramharness/commands/nuke.md"),
        "Delete everything.",
    );
    let echo = |json: &str| {
        if cfg!(windows) {
            format!("echo {json}")
        } else {
            format!("echo '{json}'")
        }
    };
    let deny = if cfg!(windows) {
        "echo nuking is off 1>&2 & exit /b 2"
    } else {
        "echo nuking is off >&2; exit 2"
    };
    let settings = json!({"hooks": {"UserPromptExpansion": [
        {"matcher": "deploy", "hooks": [{"type": "command", "command": echo(
            r#"{"hookSpecificOutput":{"hookEventName":"UserPromptExpansion","additionalContext":"staging is frozen until noon"}}"#
        )}]},
        {"matcher": "nuke", "hooks": [{"type": "command", "command": deny}]},
    ]}});
    write(
        workspace.join(".ramharness/settings.json"),
        &settings.to_string(),
    );
    let config = ServerConfig::new(temp.path().join("sessions"), &workspace)
        .with_provider(ProviderSpec::Chat {
            name: "compatible",
            base_url,
            model: "test-model".to_string(),
            key_env: None,
            key_required: false,
        })
        .with_trust(ram_policy::ProjectTrust::Trusted)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    call(&server, "session/start", json!({"session_id": "s"}))
        .await
        .expect("start");

    call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "/deploy api"}),
    )
    .await
    .expect("prompt");
    // The log keeps what was typed beside what it stands for.
    let history = call(&server, "session/events", json!({"session_id": "s"}))
        .await
        .expect("history");
    let started = (history["events"].as_array().into_iter().flatten())
        .find(|event| event["kind"] == "turn.started")
        .expect("a turn");
    assert_eq!(started["payload"]["typed"], "/deploy api");
    let prompt = started["payload"]["prompt"].as_str().expect("prompt");
    assert!(prompt.starts_with("Deploy api to staging."), "{prompt}");
    let body = bodies.recv().expect("request");
    assert!(body.contains("Deploy api to staging."), "{body}");
    assert!(
        body.contains("[UserPromptExpansion hook] staging is frozen until noon"),
        "{body}"
    );

    let blocked = call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "/nuke"}),
    )
    .await
    .expect_err("blocked");
    assert!(
        blocked.contains("a UserPromptExpansion hook blocked /nuke: nuking is off"),
        "{blocked}"
    );
    assert!(bodies.try_recv().is_err(), "the model was asked");
}
