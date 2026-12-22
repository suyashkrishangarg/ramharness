//! A provider that asks to wait is asked again, and the clients are told
//! why nothing happens meanwhile (`model.retry`).

use serde_json::json;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;

/// Answers the first request with 429 and the next one with "ok".
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("bind");
    let addr = server.server_addr().to_ip().expect("ip");
    std::thread::spawn(move || {
        let mut first = true;
        while let Ok(request) = server.recv() {
            let (code, header, body) = if std::mem::take(&mut first) {
                (429, ("Retry-After", "0"), "slow down".to_string())
            } else {
                let text = json!({"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]});
                (
                    200,
                    ("Content-Type", "text/event-stream"),
                    format!("data: {text}\n\ndata: [DONE]\n\n"),
                )
            };
            let _ = request.respond(
                tiny_http::Response::from_string(body)
                    .with_status_code(code)
                    .with_header(
                        tiny_http::Header::from_bytes(header.0, header.1).expect("header"),
                    ),
            );
        }
    });
    format!("http://{addr}/v1")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_the_provider_is_told_to_the_clients() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = ServerConfig::new(temp.path().join("sessions"), temp.path())
        .with_provider(ProviderSpec::Chat {
            name: "compatible",
            base_url: model_server(),
            model: "test-model".to_string(),
            key_env: None,
            key_required: false,
        })
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    let call = |method: &'static str, params| server.handle(method, Some(params), &NullNotifier);
    call("session/start", json!({"session_id": "s"}))
        .await
        .expect("start");
    let turn = call("session/prompt", json!({"session_id": "s", "prompt": "hi"}))
        .await
        .expect("prompt");
    assert_eq!(turn["status"], "completed", "{turn}");
    let log = call("session/events", json!({"session_id": "s"}))
        .await
        .expect("events");
    let retries: Vec<_> = log["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["kind"] == "model.retry")
        .collect();
    assert_eq!(retries.len(), 1, "{log}");
    assert_eq!(retries[0]["payload"]["limited"], true);
    assert_eq!(retries[0]["payload"]["wait_secs"], 0);
    assert_eq!(retries[0]["payload"]["attempt"], 2);
}

/// A chat on one provider opens again on a server whose own provider has no key.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_resumes_on_the_provider_it_names() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = |key_env| {
        ServerConfig::new(temp.path().join("sessions"), temp.path())
            .with_provider(ProviderSpec::Chat {
                name: "nim",
                base_url: "http://127.0.0.1:9".to_string(),
                model: "test-model".to_string(),
                key_env,
                key_required: key_env.is_some(),
            })
            .with_checkpoints(false)
    };
    let first = Server::new(config(None)).expect("server");
    first
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    first.shutdown().await;
    let second = Server::new(config(Some("RAMHARNESS_TEST_NO_SUCH_KEY"))).expect("server");
    let refused = second
        .handle(
            "session/resume",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await;
    assert!(refused.is_err(), "the server's own provider has no key");
    second
        .handle(
            "session/resume",
            Some(json!({"session_id": "s", "provider": "ollama"})),
            &NullNotifier,
        )
        .await
        .expect("resumed on the named provider");
}
