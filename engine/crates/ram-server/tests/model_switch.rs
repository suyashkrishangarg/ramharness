//! `session/model`: a user-requested model switch, which `PreModelSwitch`
//! hooks can refuse or make ask for confirmation (ADR 0021).

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// Answers each request with the model it asked for.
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
            let model = asked["model"].as_str().unwrap_or("?").to_string();
            if model == "gone" {
                let _ = request.respond(tiny_http::Response::empty(404));
                continue;
            }
            let reply = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content": format!("answered by {model}")}}]}),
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
async fn pre_model_switch_hooks_refuse_or_ask_and_an_allowed_switch_answers_next_turn() {
    let base_url = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_COMPATIBLE_BASE_URL", &base_url);
    }
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("workspace");
    let deny = if cfg!(windows) {
        "echo not that one 1>&2 & exit /b 2"
    } else {
        "echo not that one >&2; exit 2"
    };
    let ask =
        r#"{"hookSpecificOutput":{"hookEventName":"PreModelSwitch","permissionDecision":"ask"}}"#;
    let ask = if cfg!(windows) {
        format!("echo {ask}")
    } else {
        format!("echo '{ask}'")
    };
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {"PreModelSwitch": [
            {"matcher": "compatible:blocked.*", "hooks": [{"type": "command", "command": deny}]},
            {"matcher": "compatible:careful", "hooks": [{"type": "command", "command": ask}]},
        ]}})
        .to_string(),
    )
    .expect("settings");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "first".to_string(),
        key_env: None,
        key_required: false,
    };
    let server = Server::new(
        ServerConfig::new(temp.path().join("root"), &workspace)
            .with_provider(spec)
            .with_routing(ram_server::Routing {
                fallbacks: vec![ProviderSpec::parse_route("compatible:spare").expect("route")],
                ..Default::default()
            })
            .with_trust(ram_policy::ProjectTrust::Trusted)
            .with_checkpoints(false),
    )
    .expect("server");
    let call = |method: &'static str, params: Value| {
        let server = &server;
        async move { server.handle(method, Some(params), &NullNotifier).await }
    };
    call("session/start", json!({"session_id": "s"}))
        .await
        .expect("start");
    let first = call("session/prompt", json!({"session_id": "s", "prompt": "hi"}))
        .await
        .expect("prompt");
    assert_eq!(first["message"], "answered by first");

    let blocked = call(
        "session/model",
        json!({"session_id": "s", "model": "compatible:blocked-model"}),
    )
    .await
    .expect_err("the hook refuses");
    assert!(blocked.to_string().contains("not that one"), "{blocked}");

    let asked = call(
        "session/model",
        json!({"session_id": "s", "model": "compatible:careful"}),
    )
    .await
    .expect_err("the hook asks");
    assert!(asked.to_string().contains("confirm"), "{asked}");
    let confirmed = call(
        "session/model",
        json!({"session_id": "s", "model": "compatible:careful", "confirm": true}),
    )
    .await
    .expect("confirmed");
    assert_eq!(confirmed["from_model"], "compatible:first");
    assert_eq!(confirmed["model"], "compatible:careful");

    let switched = call(
        "session/model",
        json!({"session_id": "s", "model": "compatible:second"}),
    )
    .await
    .expect("switch");
    assert_eq!(switched["from_model"], "compatible:careful");
    let next = call(
        "session/prompt",
        json!({"session_id": "s", "prompt": "again"}),
    )
    .await
    .expect("prompt");
    assert_eq!(next["message"], "answered by second");

    // The backup models hold for a model chosen later, too.
    call(
        "session/model",
        json!({"session_id": "s", "model": "compatible:gone"}),
    )
    .await
    .expect("switch");
    let backup = call(
        "session/prompt",
        json!({"session_id": "s", "prompt": "still there?"}),
    )
    .await
    .expect("prompt");
    assert_eq!(backup["message"], "answered by spare");
}
