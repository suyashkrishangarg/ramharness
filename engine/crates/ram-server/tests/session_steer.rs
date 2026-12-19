//! `session/steer` (ADR 0049): a message sent while a turn runs reaches
//! that turn's next model call; with no turn running it is refused, so the
//! client sends it as a prompt instead.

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

/// A model that answers "ok", hands every request body to the test, and
/// holds its first answer until the test lets it go.
fn model_server() -> (
    String,
    std::sync::mpsc::Receiver<String>,
    std::sync::mpsc::Sender<()>,
) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
    let addr = server
        .server_addr()
        .to_ip()
        .unwrap_or_else(|| panic!("no IP listener"));
    let (tx, rx) = std::sync::mpsc::channel();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut first = true;
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let _ = tx.send(body);
            if first {
                first = false;
                let _ = gate.recv();
            }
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
    (format!("http://{addr}/v1"), rx, go)
}

async fn call(server: &Server, method: &str, params: Value) -> Result<Value, String> {
    server
        .handle(method, Some(params), &NullNotifier)
        .await
        .map_err(|err| err.to_string())
}

const STEER: &str = "[the user, while you worked] answer in French";

#[tokio::test(flavor = "multi_thread")]
async fn a_running_turn_is_steered_and_an_idle_session_refuses() {
    let (base_url, bodies, go) = model_server();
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

    let idle = call(
        &server,
        "session/steer",
        json!({"session_id": "s", "message": "answer in French"}),
    )
    .await;
    assert!(
        idle.expect_err("idle").contains("no turn is running"),
        "refused while idle"
    );
    let unknown = call(
        &server,
        "session/steer",
        json!({"session_id": "nobody", "message": "hi"}),
    )
    .await;
    assert!(unknown.is_err());
    let empty = call(
        &server,
        "session/steer",
        json!({"session_id": "s", "message": "  "}),
    )
    .await;
    assert!(empty.is_err());

    // `session/prompt` returns when the turn ends: steer it meanwhile.
    let prompt = call(
        &server,
        "session/prompt",
        json!({"session_id": "s", "prompt": "say hello"}),
    );
    let steer = async {
        // The model holds its first answer: the turn is running.
        let first = loop {
            if let Ok(body) = bodies.try_recv() {
                break body;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert!(!first.contains(STEER));
        let queued = call(
            &server,
            "session/steer",
            json!({"session_id": "s", "message": "answer in French"}),
        )
        .await
        .expect("steer");
        assert_eq!(queued["queued"], true);
        go.send(()).expect("release");
    };
    let (summary, ()) = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::join!(prompt, steer)
    })
    .await
    .expect("the turn ended");
    summary.expect("prompt");
    // The model said "ok" and would have ended the turn: the steer kept it
    // going, and the next call carried it.
    let second = bodies.try_recv().expect("second request");
    assert!(second.contains(STEER), "{second}");
    let after = call(
        &server,
        "session/steer",
        json!({"session_id": "s", "message": "too late"}),
    )
    .await;
    assert!(after.is_err(), "the turn has ended");
}
