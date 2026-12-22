//! `session/settings`: the reasoning effort and temperature a session asks
//! with, a model that refuses one, and reasoning streamed to clients
//! (ADR 0056).

use std::sync::Arc;
use std::sync::Mutex;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// Records each request body. Like some reasoning models, it refuses any
/// `temperature`. It says inside the stream that it takes no `max` effort.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server(seen: Arc<Mutex<Vec<Value>>>) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip listener");
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            let refuse = asked.get("temperature").is_some();
            let too_much = asked["reasoning_effort"] == "max";
            seen.lock().expect("seen").push(asked);
            if refuse {
                let error = r#"{"error":{"message":"'temperature' is not supported"}}"#;
                let _ =
                    request.respond(tiny_http::Response::from_string(error).with_status_code(400));
                continue;
            }
            if too_much {
                let error = "data: {\"error\":{\"code\":400,\"message\":\"Invalid request\"}}\n\n";
                let _ = request.respond(tiny_http::Response::from_string(error));
                continue;
            }
            let reply = format!(
                "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"reasoning_content": "Let me think."}}]}),
                json!({"choices":[{"delta":{"content": "done"}}]}),
                json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
            );
            let _ = request.respond(tiny_http::Response::from_string(reply));
        }
    });
    format!("http://{addr}/v1")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_asks_with_its_settings_and_drops_what_the_model_refuses() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let base_url = model_server(seen.clone());
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&workspace).expect("workspace");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
    }
    let server = Server::new(
        ServerConfig::new(temp.path().join("root"), &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url,
                model: "m".to_string(),
                key_env: None,
                key_required: false,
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
    let ask = || call("session/prompt", json!({"session_id": "s", "prompt": "hi"}));

    ask().await.expect("prompt");
    {
        let seen = seen.lock().expect("seen");
        assert!(seen[0].get("reasoning_effort").is_none(), "{}", seen[0]);
        assert!(seen[0].get("temperature").is_none(), "{}", seen[0]);
    }

    for wrong in [
        json!({"session_id": "s", "effort": "huge"}),
        json!({"session_id": "s", "temperature": 9}),
    ] {
        let err = call("session/settings", wrong)
            .await
            .expect_err("a wrong value is refused");
        assert_eq!(err.kind(), "invalid_params");
    }
    let set = call(
        "session/settings",
        json!({"session_id": "s", "effort": "low", "temperature": 0.3}),
    )
    .await
    .expect("settings");
    assert_eq!(
        set,
        json!({"session_id": "s", "effort": "low", "temperature": 0.3})
    );

    // The refused temperature is dropped, and is not tried on the next turn.
    ask().await.expect("prompt");
    ask().await.expect("prompt");
    let sent: Vec<(Value, Value)> = seen
        .lock()
        .expect("seen")
        .iter()
        .skip(1)
        .map(|body| {
            (
                body["reasoning_effort"].clone(),
                body["temperature"].clone(),
            )
        })
        .collect();
    assert_eq!(
        sent,
        [
            (json!("low"), json!(0.3)),
            (json!("low"), Value::Null),
            (json!("low"), Value::Null),
        ]
    );

    let log = call("session/events", json!({"session_id": "s"}))
        .await
        .expect("events");
    let events = log["events"].as_array().expect("events");
    let settings: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "model.call")
        .map(|event| &event["payload"]["settings"])
        .collect();
    let ignored = json!({"effort": "low", "ignored": ["temperature"]});
    assert_eq!(settings, [&Value::Null, &ignored, &ignored]);
    let thought: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "reasoning.delta")
        .map(|event| &event["payload"]["delta"])
        .collect();
    assert_eq!(thought, ["Let me think."; 3]);

    // An effort it does not take becomes the next lower, and stays so.
    let before = seen.lock().expect("seen").len();
    call(
        "session/settings",
        json!({"session_id": "s", "effort": "max"}),
    )
    .await
    .expect("settings");
    ask().await.expect("prompt");
    ask().await.expect("prompt");
    let efforts: Vec<Value> = seen.lock().expect("seen")[before..]
        .iter()
        .map(|body| body["reasoning_effort"].clone())
        .collect();
    assert_eq!(efforts, [json!("max"), json!("xhigh"), json!("xhigh")]);
}
