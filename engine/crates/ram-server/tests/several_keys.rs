//! Several keys for one provider: when one is at its limit or refused, the
//! call goes out again at once with the next.

use std::sync::Arc;
use std::sync::Mutex;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::json;

/// Refuses the keys `old` and `busy`; answers `good`. Returns its address
/// and the keys it was asked with.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip listener");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let asked = seen.clone();
    std::thread::spawn(move || {
        while let Ok(request) = server.recv() {
            let key = request
                .headers()
                .iter()
                .find(|header| header.field.equiv("Authorization"))
                .map(|header| header.value.as_str().replace("Bearer ", ""))
                .unwrap_or_default();
            asked.lock().expect("lock").push(key.clone());
            let status = match key.as_str() {
                "old" => 401,
                "busy" => 429,
                _ => 200,
            };
            let reply = "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let header =
                tiny_http::Header::from_bytes("Content-Type", "text/event-stream").expect("header");
            let body = if status == 200 { reply } else { "{}" };
            let _ = request.respond(
                tiny_http::Response::from_string(body)
                    .with_status_code(status)
                    .with_header(header),
            );
        }
    });
    (format!("http://{addr}/v1"), seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_goes_on_with_the_next_key_without_waiting() {
    let (base_url, seen) = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", temp.path());
        std::env::set_var("RAMHARNESS_TEST_KEYS", "old, busy, good");
    }
    let server = Server::new(
        ServerConfig::new(temp.path().join("root"), temp.path())
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url,
                model: "m".to_string(),
                key_env: Some("RAMHARNESS_TEST_KEYS"),
                key_required: true,
            })
            .with_checkpoints(false),
    )
    .expect("server");
    let started = std::time::Instant::now();
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    for prompt in ["hi", "again"] {
        let reply = server
            .handle(
                "session/prompt",
                Some(json!({"session_id": "s", "prompt": prompt})),
                &NullNotifier,
            )
            .await
            .expect("prompt");
        assert_eq!(reply["message"], "hello", "{reply}");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    // The second turn starts with the key that worked.
    assert_eq!(*seen.lock().expect("lock"), ["old", "busy", "good", "good"]);
}
