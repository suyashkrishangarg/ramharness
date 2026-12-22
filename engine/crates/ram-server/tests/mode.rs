//! `session/mode`: a client switches plan and permission mode between
//! turns; the next turn tells the model, and a resume notes the difference
//! from what the log last said.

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

/// Whether a request body holds `text`.
fn has(body: &str, text: &str) -> bool {
    body.contains(text)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_persons_own_app_can_raise_the_mode() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = ServerConfig::new(temp.path().join("sessions"), temp.path())
        .with_provider(ProviderSpec::Chat {
            name: "compatible",
            base_url: "http://127.0.0.1:9".to_string(),
            model: "test-model".to_string(),
            key_env: None,
            key_required: false,
        })
        .with_permissions(Some(ram_policy::PermissionMode::ReadOnly), None)
        .with_any_permission_mode(true)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    call(&server, "session/start", json!({"session_id": "s"}))
        .await
        .expect("start");
    for mode in ["workspace-write", "danger-full-access"] {
        let set = call(
            &server,
            "session/mode",
            json!({"session_id": "s", "permission_mode": mode}),
        )
        .await
        .expect("raised");
        assert_eq!(set["permission_mode"], mode);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_switches_the_mode_and_the_next_turn_is_told() {
    let (base_url, bodies) = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let config = ServerConfig::new(temp.path().join("sessions"), &workspace)
        .with_provider(ProviderSpec::Chat {
            name: "compatible",
            base_url,
            model: "test-model".to_string(),
            key_env: None,
            key_required: false,
        })
        .with_permissions(Some(ram_policy::PermissionMode::WorkspaceWrite), None)
        .with_trust(ram_policy::ProjectTrust::Trusted)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    call(&server, "session/start", json!({"session_id": "s"}))
        .await
        .expect("start");

    let read = call(&server, "session/mode", json!({"session_id": "s"}))
        .await
        .expect("read");
    assert_eq!(read["plan"], false);
    assert_eq!(read["permission_mode"], "workspace-write");
    assert_eq!(read["changed"], false);

    // More than the server was started with is refused, and changes nothing.
    let raise = call(
        &server,
        "session/mode",
        json!({"session_id": "s", "plan": true, "permission_mode": "sandbox-only"}),
    )
    .await;
    assert!(raise.expect_err("refused").contains("cannot raise"));
    let unknown = call(
        &server,
        "session/mode",
        json!({"session_id": "s", "permission_mode": "yolo"}),
    )
    .await;
    assert!(unknown.is_err());

    let mut told = server.broadcaster().attach("s", "watcher");
    let set = call(
        &server,
        "session/mode",
        json!({"session_id": "s", "plan": true, "permission_mode": "read-only"}),
    )
    .await
    .expect("set");
    assert_eq!(set["changed"], true);
    assert_eq!(set["permission_mode"], "read-only");
    let told = told.recv().await.expect("the clients hear of it");
    assert_eq!(told["method"], "session/mode");
    assert_eq!(told["params"]["plan"], true);

    call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "plan it"}),
    )
    .await
    .expect("prompt");
    let body = bodies.recv().expect("request");
    assert!(has(&body, "plan mode on, permissions read-only"), "{body}");
    assert!(has(&body, "Plan mode is on"), "plan prompt: {body}");
    assert!(!has(&body, r#""name":"edit""#), "edit offered: {body}");

    // A resume runs in the server's mode, and the first turn says so.
    call(&server, "session/end", json!({"session_id": "s"}))
        .await
        .expect("end");
    call(&server, "session/resume", json!({"session_id": "s"}))
        .await
        .expect("resume");
    call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "do it"}),
    )
    .await
    .expect("prompt");
    let body = bodies.recv().expect("request");
    assert!(
        has(&body, "plan mode off, permissions workspace-write"),
        "{body}"
    );
    assert!(has(&body, r#""name":"edit""#), "edit back: {body}");

    // An unchanged mode adds no note to the next turn.
    call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "again"}),
    )
    .await
    .expect("prompt");
    let body = bodies.recv().expect("request");
    assert_eq!(
        body.matches("The user changed this session's mode").count(),
        2,
        "the two earlier notes only: {body}"
    );
}
