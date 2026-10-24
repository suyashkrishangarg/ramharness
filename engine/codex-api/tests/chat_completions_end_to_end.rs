#![allow(clippy::expect_used)]
//! End-to-end tests for the Chat Completions wire path.
//!
//! These drive the real `ChatCompletionsClient` (endpoint session, auth, SSE
//! parser) against an in-memory transport that returns a recorded Chat
//! Completions stream. No network and no gateway are involved.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use assert_matches::assert_matches;
use bytes::Bytes;
use codex_api::AuthProvider;
use codex_api::ChatCompletionsClient;
use codex_api::ChatCompletionsOptions;
use codex_api::ChatCompletionsRequest;
use codex_api::ChatMessage;
use codex_api::Provider;
use codex_api::ResponseEvent;
use codex_client::HttpTransport;
use codex_client::Request;
use codex_client::Response;
use codex_client::StreamResponse;
use codex_client::TransportError;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseItem;
use futures::StreamExt;
use http::HeaderMap;
use http::Method;
use http::StatusCode;
use pretty_assertions::assert_eq;

#[derive(Clone)]
struct ChatFixtureTransport {
    body: String,
    requests: Arc<Mutex<Vec<(Method, String)>>>,
}

impl ChatFixtureTransport {
    fn new(body: String) -> Self {
        Self {
            body,
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn requests(&self) -> Vec<(Method, String)> {
        self.requests.lock().expect("lock requests").clone()
    }
}

impl HttpTransport for ChatFixtureTransport {
    async fn execute(&self, _req: Request) -> Result<Response, TransportError> {
        Err(TransportError::Build("execute should not run".to_string()))
    }

    async fn stream(&self, req: Request) -> Result<StreamResponse, TransportError> {
        self.requests
            .lock()
            .expect("lock requests")
            .push((req.method.clone(), req.url.clone()));
        let stream = futures::stream::iter(vec![Ok::<Bytes, TransportError>(Bytes::from(
            self.body.clone(),
        ))]);
        Ok(StreamResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            bytes: Box::pin(stream),
        })
    }
}

#[derive(Clone, Default)]
struct NoAuth;

impl AuthProvider for NoAuth {
    fn add_auth_headers(&self, _headers: &mut HeaderMap) -> Result<(), codex_api::AuthError> {
        Ok(())
    }
}

fn provider() -> Provider {
    Provider {
        name: "nim".to_string(),
        base_url: "https://nim.example.com/v1".to_string(),
        query_params: None,
        headers: HeaderMap::new(),
        retry: codex_api::RetryConfig {
            max_attempts: 1,
            base_delay: Duration::from_millis(1),
            retry_429: false,
            retry_5xx: false,
            retry_transport: true,
        },
        stream_idle_timeout: Duration::from_millis(500),
    }
}

fn build_chat_body(chunks: &[serde_json::Value]) -> String {
    let mut body = String::new();
    for chunk in chunks {
        body.push_str(&format!("data: {chunk}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    body
}

async fn collect_events(
    body: String,
    options: ChatCompletionsOptions,
) -> Result<Vec<ResponseEvent>> {
    let transport = ChatFixtureTransport::new(body);
    let client = ChatCompletionsClient::new(transport, provider(), Arc::new(NoAuth));
    let request = ChatCompletionsRequest::new("nim-model", vec![ChatMessage::user("hello")]);
    let mut stream = client.stream_request(request, options).await?;

    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
}

#[tokio::test]
async fn chat_stream_parses_text_usage_and_completed_end_to_end() -> Result<()> {
    let body = build_chat_body(&[
        serde_json::json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"role": "assistant", "content": "Hel"}}],
        }),
        serde_json::json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "lo"}}],
        }),
        serde_json::json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
        }),
        serde_json::json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "choices": [],
            "usage": {
                "prompt_tokens": 9,
                "completion_tokens": 2,
                "total_tokens": 11,
                "prompt_tokens_details": {"cached_tokens": 3},
            },
        }),
    ]);

    let events = collect_events(body, ChatCompletionsOptions::default()).await?;

    assert_eq!(events.len(), 6, "unexpected event stream: {events:?}");
    assert_matches!(
        &events[0],
        ResponseEvent::Created {
            response_id: Some(id)
        } if id == "chatcmpl-1"
    );
    assert_matches!(
        &events[1],
        ResponseEvent::OutputItemAdded(ResponseItem::Message { role, content, .. })
            if role == "assistant" && content.is_empty()
    );
    assert_matches!(&events[2], ResponseEvent::OutputTextDelta(delta) if delta == "Hel");
    assert_matches!(&events[3], ResponseEvent::OutputTextDelta(delta) if delta == "lo");
    let ResponseEvent::OutputItemDone(message) = &events[4] else {
        panic!("expected completed message, got {:?}", events[4]);
    };
    assert_eq!(
        message,
        &ResponseItem::Message {
            encrypted_content: None,
            status: None,
            id: None,
            role: "assistant".to_string(),
            content: vec![ContentItem::OutputText {
                text: "Hello".to_string(),
                annotations: None,
                logprobs: None,
            }],
            phase: None,
            internal_chat_message_metadata_passthrough: None,
        }
    );

    let ResponseEvent::Completed {
        response_id,
        token_usage,
        usage_metadata,
        end_turn,
    } = &events[5]
    else {
        panic!("expected Completed, got {:?}", events[5]);
    };
    assert_eq!(response_id, "chatcmpl-1");
    let usage = token_usage.as_ref().expect("usage should be reported");
    assert_eq!(usage.input_tokens, 9);
    assert_eq!(usage.cached_input_tokens, 3);
    assert_eq!(usage.output_tokens, 2);
    assert_eq!(usage.total_tokens, 11);
    assert!(usage_metadata.is_none());
    assert!(end_turn.is_none());
    Ok(())
}

#[tokio::test]
async fn chat_stream_parses_streamed_tool_call_arguments() -> Result<()> {
    let body = build_chat_body(&[
        serde_json::json!({
            "id": "chatcmpl-tool",
            "choices": [{
                "index": 0,
                "delta": {
                    "role": "assistant",
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_abc",
                        "type": "function",
                        "function": {"name": "shell", "arguments": "{\"cmd\":"},
                    }],
                },
            }],
        }),
        serde_json::json!({
            "id": "chatcmpl-tool",
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "function": {"arguments": "\"dir\"}"},
                    }],
                },
            }],
        }),
        serde_json::json!({
            "id": "chatcmpl-tool",
            "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
        }),
        serde_json::json!({
            "id": "chatcmpl-tool",
            "choices": [],
            "usage": {"prompt_tokens": 4, "completion_tokens": 6, "total_tokens": 10},
        }),
    ]);

    let events = collect_events(body, ChatCompletionsOptions::default()).await?;

    let done_items = output_items(&events);
    assert_eq!(
        done_items,
        vec![ResponseItem::FunctionCall {
            encrypted_content: None,
            status: None,
            id: None,
            name: "shell".to_string(),
            namespace: None,
            arguments: "{\"cmd\":\"dir\"}".to_string(),
            encrypted_function_args: None,
            call_id: "call_abc".to_string(),
            internal_chat_message_metadata_passthrough: None,
        }]
    );
    assert_matches!(
        events.last(),
        Some(ResponseEvent::Completed {
            response_id,
            token_usage: Some(usage),
            ..
        }) if response_id == "chatcmpl-tool" && usage.output_tokens == 6
    );
    Ok(())
}

#[tokio::test]
async fn chat_stream_maps_freeform_tools_to_custom_tool_calls() -> Result<()> {
    let body = build_chat_body(&[
        serde_json::json!({
            "id": "chatcmpl-freeform",
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_patch",
                        "function": {
                            "name": "apply_patch",
                            "arguments": "{\"input\":\"*** Begin Patch\\n*** End Patch\"}",
                        },
                    }],
                },
            }],
        }),
        serde_json::json!({
            "id": "chatcmpl-freeform",
            "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
        }),
    ]);

    let mut options = ChatCompletionsOptions::default();
    options.freeform_tools = Arc::new(HashSet::from(["apply_patch".to_string()]));

    let events = collect_events(body, options).await?;

    let done_items = output_items(&events);
    assert_eq!(
        done_items,
        vec![ResponseItem::CustomToolCall {
            encrypted_content: None,
            id: None,
            status: None,
            call_id: "call_patch".to_string(),
            name: "apply_patch".to_string(),
            namespace: None,
            input: "*** Begin Patch\n*** End Patch".to_string(),
            internal_chat_message_metadata_passthrough: None,
        }]
    );
    Ok(())
}

fn output_items(events: &[ResponseEvent]) -> Vec<ResponseItem> {
    events
        .iter()
        .filter_map(|event| match event {
            ResponseEvent::OutputItemDone(item) => Some(item.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn chat_stream_requests_the_chat_completions_endpoint() -> Result<()> {
    let transport = ChatFixtureTransport::new(build_chat_body(&[serde_json::json!({
        "id": "chatcmpl-url",
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
    })]));
    let client = ChatCompletionsClient::new(transport.clone(), provider(), Arc::new(NoAuth));
    let request = ChatCompletionsRequest::new("nim-model", vec![ChatMessage::user("hello")]);

    let mut stream = client
        .stream_request(request, ChatCompletionsOptions::default())
        .await?;
    while let Some(event) = stream.next().await {
        event?;
    }

    assert_eq!(
        transport.requests(),
        vec![(
            Method::POST,
            "https://nim.example.com/v1/chat/completions".to_string()
        )]
    );
    Ok(())
}

#[tokio::test]
async fn chat_stream_surfaces_provider_errors() -> Result<()> {
    let body = build_chat_body(&[serde_json::json!({
        "error": {"message": "model is overloaded", "code": "server_error"},
    })]);

    let transport = ChatFixtureTransport::new(body);
    let client = ChatCompletionsClient::new(transport, provider(), Arc::new(NoAuth));
    let request = ChatCompletionsRequest::new("nim-model", vec![ChatMessage::user("hello")]);
    let mut stream = client
        .stream_request(request, ChatCompletionsOptions::default())
        .await?;

    let mut errors = Vec::new();
    while let Some(event) = stream.next().await {
        if let Err(error) = event {
            errors.push(error.to_string());
        }
    }
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].contains("model is overloaded"),
        "unexpected error: {}",
        errors[0]
    );
    Ok(())
}

#[tokio::test]
async fn chat_stream_rejects_truncated_streams_without_a_finish_reason() -> Result<()> {
    // No finish_reason and no `[DONE]`: a dropped connection must not be
    // reported as a completed response.
    let body = format!(
        "data: {}\n\n",
        serde_json::json!({
            "id": "chatcmpl-truncated",
            "choices": [{"index": 0, "delta": {"content": "partial"}}],
        })
    );

    let transport = ChatFixtureTransport::new(body);
    let client = ChatCompletionsClient::new(transport, provider(), Arc::new(NoAuth));
    let request = ChatCompletionsRequest::new("nim-model", vec![ChatMessage::user("hello")]);
    let mut stream = client
        .stream_request(request, ChatCompletionsOptions::default())
        .await?;

    let mut saw_completed = false;
    let mut errors = Vec::new();
    while let Some(event) = stream.next().await {
        match event {
            Ok(ResponseEvent::Completed { .. }) => saw_completed = true,
            Ok(_) => {}
            Err(error) => errors.push(error.to_string()),
        }
    }
    assert!(!saw_completed, "truncated stream must not complete");
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("closed before the response completed"));
    Ok(())
}
