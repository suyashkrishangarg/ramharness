//! A model gets its own thinking back; another model does not, and a provider
//! that refuses it is asked again without it.

#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::Mutex;

use ram_agent::model::ChatMessage;
use ram_agent::model::ModelClient;
use ram_agent::model::ModelRequest;
use ram_agent::model::StreamTarget;
use ram_agent::model::Thought;
use ram_agent::openai::OpenAiChatClient;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

const HELLO: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
const NO: &str = "{\"error\":{\"message\":\"Unknown field: reasoning_content\"}}";

/// The body of one request, read to its end.
async fn body(socket: &mut tokio::net::TcpStream) -> Value {
    let mut bytes = Vec::new();
    loop {
        let mut part = [0; 8192];
        let read = socket.read(&mut part).await.expect("read");
        bytes.extend_from_slice(&part[..read]);
        let text = String::from_utf8_lossy(&bytes);
        if let Some((_, body)) = text.split_once("\r\n\r\n")
            && let Ok(body) = serde_json::from_str(body)
        {
            return body;
        }
        assert!(read > 0, "the request ended early");
    }
}

/// Asks twice; returns what was sent as `reasoning_content`, per request.
async fn sent(strict: bool) -> Vec<Vec<Option<String>>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let body = body(&mut socket).await;
            let thoughts: Vec<Option<String>> = body["messages"]
                .as_array()
                .expect("messages")
                .iter()
                .map(|message| message["reasoning_content"].as_str().map(str::to_string))
                .collect();
            let refuse = strict && thoughts.iter().any(Option::is_some);
            log.lock().expect("lock").push(thoughts);
            let (status, kind, text) = if refuse {
                ("400 Bad Request", "application/json", NO)
            } else {
                ("200 OK", "text/event-stream", HELLO)
            };
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n{text}"
            );
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    let client = OpenAiChatClient::new("test", format!("http://{address}/v1"), "m", None);
    let thought = |text: &str, model: &str| ChatMessage {
        thought: Some(Thought {
            text: text.to_string(),
            field: "reasoning_content",
            model: model.to_string(),
        }),
        ..ChatMessage::assistant("I will look.", Vec::new())
    };
    for _ in 0..2 {
        let request = ModelRequest {
            messages: vec![
                ChatMessage::user("hi"),
                thought("mine", "test:m"),
                thought("theirs", "test:other"),
            ],
            tools: Vec::new(),
            sampling: Default::default(),
        };
        let (events, _kept) = tokio::sync::mpsc::channel(64);
        let target = StreamTarget {
            events,
            item_id: "a".to_string(),
        };
        let reply = client
            .complete(request, target, Default::default())
            .await
            .expect("reply");
        assert_eq!(reply.text, "hello");
    }
    let seen = seen.lock().expect("lock");
    seen.clone()
}

#[tokio::test]
async fn a_model_gets_its_own_thinking_back_and_nobody_elses() {
    let mine = vec![None, Some("mine".to_string()), None];
    assert_eq!(sent(false).await, vec![mine.clone(), mine]);
}

#[tokio::test]
async fn a_provider_that_refuses_it_is_asked_without_it_from_then_on() {
    let mine = vec![None, Some("mine".to_string()), None];
    let none = vec![None, None, None];
    assert_eq!(sent(true).await, vec![mine, none.clone(), none]);
}
