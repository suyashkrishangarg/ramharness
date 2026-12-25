//! `session/jobs`: a client sees what a session left running in the
//! background and stops it, and the model hears that the user did.
#![cfg(unix)]

use serde_json::Value;
use serde_json::json;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;

/// A model that first starts a command in the background and then only
/// answers "ok"; every request body goes to the test.
fn model_server() -> (String, std::sync::mpsc::Receiver<String>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
    let addr = server
        .server_addr()
        .to_ip()
        .unwrap_or_else(|| panic!("no IP listener"));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let start = json!({"command": "sleep 300", "description": "Start the web server", "run_in_background": true});
        let mut deltas = vec![
            json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
            "function": {"name": "bash", "arguments": start.to_string()}}]}),
        ];
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let _ = tx.send(body);
            let delta = deltas.pop();
            let reason = if delta.is_some() {
                "tool_calls"
            } else {
                "stop"
            };
            let delta = delta.unwrap_or_else(|| json!({"content": "ok"}));
            let answer = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices": [{"delta": delta}]}),
                json!({"choices": [{"delta": {}, "finish_reason": reason}]})
            );
            let Ok(header) = tiny_http::Header::from_bytes("Content-Type", "text/event-stream")
            else {
                return;
            };
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(answer.into_bytes()),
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
async fn a_client_sees_and_stops_what_runs_in_the_background() {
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
        .with_trust(ram_policy::ProjectTrust::Trusted)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    call(&server, "session/start", json!({"session_id": "s"}))
        .await
        .expect("start");
    let none = call(&server, "session/jobs", json!({"session_id": "s"})).await;
    assert_eq!(none.expect("jobs")["jobs"], json!([]));
    assert!(
        call(&server, "session/jobs", json!({"session_id": "nobody"}))
            .await
            .is_err()
    );

    let prompt = |text: &str| json!({"session_id": "s", "prompt": text});
    call(&server, "session/prompt", prompt("serve it"))
        .await
        .expect("turn");
    let running = call(&server, "session/jobs", json!({"session_id": "s"}))
        .await
        .expect("jobs");
    assert_eq!(running["jobs"][0]["id"], "job-1", "{running}");
    assert_eq!(running["jobs"][0]["summary"], "Start the web server");

    let left = call(
        &server,
        "session/jobs",
        json!({"session_id": "s", "stop": "job-1"}),
    )
    .await
    .expect("stop");
    assert_eq!(left["jobs"], json!([]));
    call(&server, "session/prompt", prompt("and now?"))
        .await
        .expect("turn");
    let last = bodies.try_iter().last().expect("request");
    assert!(last.contains("was stopped by the user"), "{last}");
}
