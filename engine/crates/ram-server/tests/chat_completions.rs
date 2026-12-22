//! The Chat Completions wire path against a local SSE server.
//!
//! These tests never touch NIM. A `tiny_http` server answers with the exact
//! bytes a Chat Completions endpoint sends, so the provider's parsing, retry and
//! error mapping are covered offline.

use std::sync::mpsc;
use std::time::Duration;

use ram_agent::OpenAiChatClient;
use ram_core::TurnEvent;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use tokio_util::sync::CancellationToken;

/// Serves one HTTP response per entry, in order, and returns the request bodies.
fn sse_server(
    responses: Vec<(u16, String)>,
) -> (String, mpsc::Receiver<String>, std::thread::JoinHandle<()>) {
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(server) => server,
        Err(err) => panic!("tiny_http: {err}"),
    };
    let addr = match server.server_addr().to_ip() {
        Some(addr) => addr.to_string(),
        None => panic!("tiny_http did not bind an IP listener"),
    };
    let (body_tx, body_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        for (status, body) in responses {
            let Ok(mut request) = server.recv() else {
                return;
            };
            let mut received = String::new();
            if request.as_reader().read_to_string(&mut received).is_err() {
                return;
            }
            let _ = body_tx.send(received);
            let content_type = if status == 200 {
                "text/event-stream"
            } else {
                "text/plain"
            };
            let header = match tiny_http::Header::from_bytes("Content-Type", content_type) {
                Ok(header) => header,
                Err(()) => return,
            };
            let response = tiny_http::Response::new(
                tiny_http::StatusCode(status),
                vec![header],
                std::io::Cursor::new(body.into_bytes()),
                None,
                None,
            );
            let _ = request.respond(response);
        }
    });
    (format!("http://{addr}/v1"), body_rx, handle)
}

fn request() -> TurnRequest {
    TurnRequest {
        turn_id: "turn-1".to_string(),
        prompt: "hi".to_string(),
        history: Vec::new(),
        images: Vec::new(),
    }
}

async fn run(
    provider: OpenAiChatClient,
    request: TurnRequest,
) -> (
    Result<ram_core::TurnOutcome, ram_core::CoreError>,
    Vec<TurnEvent>,
) {
    let (events_tx, mut events_rx) = tokio::sync::mpsc::channel(32);
    let outcome = ram_server::provider::TextProvider::new(std::sync::Arc::new(provider))
        .run_turn(request, events_tx, CancellationToken::new())
        .await;
    let mut events = Vec::new();
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(100), events_rx.recv()).await
    {
        events.push(event);
    }
    (outcome, events)
}

#[tokio::test]
async fn a_stream_becomes_item_events_and_a_final_message() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"hel\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
    );
    let (base, received, server) = sse_server(vec![(200, body.to_string())]);
    let provider = OpenAiChatClient::new("nim", base, "test-model", Some("test-key".to_string()))
        .with_max_attempts(1);
    let (outcome, events) = run(provider, request()).await;
    let outcome = outcome.expect("turn");
    assert_eq!(outcome.message, "hello");
    assert_eq!(outcome.usage.input_tokens, 3);
    assert_eq!(outcome.usage.output_tokens, 2);
    assert_eq!(
        events,
        vec![
            TurnEvent::ItemStarted {
                item_id: "msg-1".to_string(),
                item_type: "message".to_string(),
            },
            TurnEvent::ItemDelta {
                item_id: "msg-1".to_string(),
                delta: "hel".to_string(),
            },
            TurnEvent::ItemDelta {
                item_id: "msg-1".to_string(),
                delta: "lo".to_string(),
            },
            TurnEvent::ItemCompleted {
                item_id: "msg-1".to_string(),
                text: "hello".to_string(),
            },
        ]
    );

    let sent: serde_json::Value =
        serde_json::from_str(&received.recv().expect("request body")).expect("json body");
    assert_eq!(sent["model"], "test-model");
    assert_eq!(sent["stream"], true);
    assert_eq!(
        sent["messages"],
        serde_json::json!([{"role": "user", "content": "hi"}])
    );
    server.join().expect("server thread");
}

#[tokio::test]
async fn a_server_error_is_retried_when_nothing_was_emitted() {
    let ok = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"recovered\"}}]}\n\n",
        "data: [DONE]\n\n",
    );
    let (base, received, server) = sse_server(vec![
        (500, "temporarily unavailable".to_string()),
        (200, ok.to_string()),
    ]);
    let provider =
        OpenAiChatClient::new("nim", base, "m", Some("k".to_string())).with_max_attempts(2);
    let (outcome, events) = run(provider, request()).await;
    assert_eq!(outcome.expect("turn").message, "recovered");
    assert!(matches!(
        events.as_slice(),
        [
            TurnEvent::ModelRetry { .. },
            TurnEvent::ItemStarted { .. },
            ..
        ]
    ));
    assert!(!received.recv().expect("first request").is_empty());
    assert!(!received.recv().expect("second request").is_empty());
    server.join().expect("server thread");
}

#[tokio::test]
async fn a_client_error_is_not_retried() {
    let (base, _received, server) = sse_server(vec![(401, "bad key".to_string())]);
    let provider =
        OpenAiChatClient::new("nim", base, "m", Some("k".to_string())).with_max_attempts(3);
    let (outcome, events) = run(provider, request()).await;
    let err = outcome.expect_err("401 must fail");
    assert!(err.to_string().contains("401"), "{err}");
    assert!(events.is_empty());
    server.join().expect("server thread");
}

#[tokio::test]
async fn an_empty_stream_is_a_provider_error() {
    let (base, _received, server) = sse_server(vec![(200, "data: [DONE]\n\n".to_string())]);
    let provider =
        OpenAiChatClient::new("nim", base, "m", Some("k".to_string())).with_max_attempts(1);
    let (outcome, _events) = run(provider, request()).await;
    assert!(outcome.is_err());
    server.join().expect("server thread");
}
