//! `cron_create`: a job made in one turn fires later as its own turn, and
//! the session's attached clients see it.

use std::sync::Arc;
use std::time::Duration;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

fn sse(chunks: &[String]) -> String {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn text(content: &str) -> String {
    sse(&[
        json!({"choices":[{"delta":{"content":content}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_string(),
    ])
}

fn tool_call(name: &str, arguments: Value) -> String {
    sse(&[
        json!({"choices":[{"delta":{"tool_calls":[{"index": 0, "id": "call_0", "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}}]}}]})
        .to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server(respond: fn(&str) -> String) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip listener");
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let reply = respond(&body);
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
async fn a_scheduled_prompt_runs_as_its_own_turn_and_clients_see_it() {
    let base_url = model_server(|body| {
        // Only the wakeup's own turn carries its prompt.
        if body.contains("[scheduled job-1] WAKE: report") {
            text("woke and reported")
        } else if body.contains("\"role\":\"tool\"") {
            text("set")
        } else {
            tool_call(
                "cron_create",
                json!({"delay_seconds": 1, "prompt": "WAKE: report"}),
            )
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let server = Arc::new(
        Server::new(ServerConfig::new(temp.path().join("root"), &workspace).with_provider(spec))
            .expect("server"),
    );
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    server.broadcaster().register("s", "watcher", tx);
    let first = server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": "SET: schedule a wakeup"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    assert_eq!(first["message"], "set", "{first}");

    let completed = tokio::time::timeout(Duration::from_secs(15), async {
        // The first turn's events are broadcast too; follow the scheduled one.
        let mut scheduled = None;
        loop {
            let message = rx.recv().await.expect("broadcast");
            let event = &message["params"]["event"];
            let turn = event["payload"]["turn_id"].clone();
            if event["kind"] == "turn.started"
                && event["payload"]["prompt"] == "[scheduled job-1] WAKE: report"
            {
                scheduled = Some(turn);
            } else if event["kind"] == "turn.completed" && scheduled.as_ref() == Some(&turn) {
                return event["payload"]["message"].clone();
            }
        }
    })
    .await
    .expect("the scheduled turn ran within 15 s");
    assert_eq!(completed, "woke and reported");
    let jobs = server
        .handle(
            "session/end",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await;
    assert!(jobs.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_outlives_its_server_and_runs_when_the_next_one_starts() {
    let base_url = model_server(|body| {
        if body.contains("[scheduled job-1] LATER: report") {
            text("ran after the restart")
        } else if body.contains("\"role\":\"tool\"") {
            text("set")
        } else {
            tool_call(
                "cron_create",
                json!({"delay_seconds": 2, "prompt": "LATER: report"}),
            )
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let config = ServerConfig::new(temp.path().join("root"), &workspace).with_provider(spec);
    let first = Server::new(config.clone()).expect("server");
    first
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let set = first
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": "SET: schedule it"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    assert_eq!(set["message"], "set", "{set}");
    first
        .handle(
            "session/end",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("end");
    drop(first);
    let file = temp.path().join("root/s/schedules.json");
    assert!(file.exists(), "the job was not saved");

    let second = Arc::new(Server::new(config).expect("server"));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    second.broadcaster().register("s", "watcher", tx);
    let (resumed, failed) = second.resume_scheduled().await;
    assert_eq!(resumed, vec!["s".to_string()]);
    assert!(failed.is_empty(), "{failed:?}");
    let completed = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let message = rx.recv().await.expect("broadcast");
            let event = &message["params"]["event"];
            if event["kind"] == "turn.completed" {
                return event["payload"]["message"].clone();
            }
        }
    })
    .await
    .expect("the job ran within 15 s of the restart");
    assert_eq!(completed, "ran after the restart");
    assert!(!file.exists(), "a fired one-shot job stays in the file");
    let (again, _) = second.resume_scheduled().await;
    assert!(again.is_empty(), "{again:?}");
}
