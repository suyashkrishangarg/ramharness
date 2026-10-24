//! Streaming parser for the OpenAI-compatible Chat Completions API.
//!
//! The wire dialect differs from the Responses API: there is no `event:` name
//! and no `type` field, text arrives under `choices[].delta.content`, tool
//! arguments arrive as fragments under `choices[].delta.tool_calls[]`, usage
//! arrives in a trailing chunk when `stream_options.include_usage` is set, and
//! the stream terminates with `data: [DONE]`.
//!
//! The parser converts that dialect into the same [`ResponseEvent`] stream the
//! Responses API produces, so the turn loop, interceptors, telemetry and
//! `LastResponse` bookkeeping are shared by both wires.

use crate::chat::ChatUsage;
use crate::common::ResponseEvent;
use crate::common::ResponseStream;
use crate::error::ApiError;
use crate::telemetry::SseTelemetry;
use codex_client::ByteStream;
use codex_client::StreamResponse;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::TokenUsage;
use eventsource_stream::Eventsource;
use futures::StreamExt;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio::time::timeout;
use tracing::debug;
use tracing::trace;
use tracing::warn;
use uuid::Uuid;

const REQUEST_ID_HEADER: &str = "x-request-id";
const OPENAI_MODEL_HEADER: &str = "openai-model";

/// Streams a Chat Completions response as [`ResponseEvent`]s.
///
/// `freeform_tools` lists tool names that were advertised as single-`input`
/// function tools. Calls to those tools are turned back into
/// [`ResponseItem::CustomToolCall`] so freeform handlers receive raw input.
pub fn spawn_chat_stream(
    stream_response: StreamResponse,
    idle_timeout: Duration,
    telemetry: Option<Arc<dyn SseTelemetry>>,
    freeform_tools: Arc<HashSet<String>>,
) -> ResponseStream {
    let server_model = stream_response
        .headers
        .get(OPENAI_MODEL_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    let upstream_request_id = stream_response
        .headers
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    let (tx_event, rx_event) = mpsc::channel::<Result<ResponseEvent, ApiError>>(1600);
    tokio::spawn(async move {
        if let Some(model) = server_model {
            let _ = tx_event.send(Ok(ResponseEvent::ServerModel(model))).await;
        }
        process_chat_sse(
            stream_response.bytes,
            tx_event,
            idle_timeout,
            telemetry,
            freeform_tools,
        )
        .await;
    });

    ResponseStream {
        rx_event,
        upstream_request_id,
        interrupt: None,
    }
}

async fn process_chat_sse(
    stream: ByteStream,
    tx_event: mpsc::Sender<Result<ResponseEvent, ApiError>>,
    idle_timeout: Duration,
    telemetry: Option<Arc<dyn SseTelemetry>>,
    freeform_tools: Arc<HashSet<String>>,
) {
    let mut stream = stream.eventsource();
    let mut state = ChatStreamState::default();

    loop {
        let start = Instant::now();
        let response = tokio::select! {
            biased;
            _ = tx_event.closed() => return,
            response = timeout(idle_timeout, stream.next()) => response,
        };
        if let Some(telemetry) = telemetry.as_ref() {
            telemetry.on_sse_poll(&response, start.elapsed());
        }

        let sse = match response {
            Ok(Some(Ok(sse))) => sse,
            Ok(Some(Err(error))) => {
                debug!("chat completions SSE error: {error:#}");
                let error = match error {
                    eventsource_stream::EventStreamError::Transport(
                        error @ codex_client::TransportError::Policy(_),
                    ) => ApiError::Transport(error),
                    error => ApiError::Stream(error.to_string()),
                };
                let _ = tx_event.send(Err(error)).await;
                return;
            }
            Ok(None) => {
                if state
                    .finish(
                        &tx_event,
                        &freeform_tools,
                        /*allow_incomplete_stream*/ false,
                    )
                    .await
                {
                    return;
                }
                let _ = tx_event
                    .send(Err(ApiError::Stream(
                        "chat completions stream closed before the response completed".into(),
                    )))
                    .await;
                return;
            }
            Err(_) => {
                let _ = tx_event
                    .send(Err(ApiError::Stream(
                        "idle timeout waiting for chat completions SSE".into(),
                    )))
                    .await;
                return;
            }
        };

        let data = sse.data.trim();
        if data.is_empty() {
            continue;
        }
        trace!("chat completions SSE event: {data}");
        if data == "[DONE]" {
            if !state
                .finish(
                    &tx_event,
                    &freeform_tools,
                    /*allow_incomplete_stream*/ true,
                )
                .await
            {
                let _ = tx_event
                    .send(Err(ApiError::Stream(
                        "chat completions stream ended before any response was produced".into(),
                    )))
                    .await;
            }
            return;
        }

        match serde_json::from_str::<ChatCompletionChunk>(data) {
            Ok(chunk) => {
                if let Err(error) = state.handle_chunk(chunk, &tx_event, &freeform_tools).await {
                    let _ = tx_event.send(Err(error)).await;
                    return;
                }
            }
            Err(error) => {
                debug!(
                    error_category = ?error.classify(),
                    payload_bytes = data.len(),
                    "failed to parse chat completions SSE chunk"
                );
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChunk {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    choices: Vec<ChatChunkChoice>,
    #[serde(default)]
    usage: Option<ChatUsage>,
    #[serde(default)]
    error: Option<ChatError>,
}

#[derive(Debug, Deserialize)]
struct ChatChunkChoice {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    delta: Option<ChatDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChatDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ChatDeltaToolCall>>,
}

#[derive(Debug, Deserialize)]
struct ChatDeltaToolCall {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<ChatDeltaFunction>,
}

#[derive(Debug, Deserialize)]
struct ChatDeltaFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatError {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    code: Option<serde_json::Value>,
}

#[derive(Debug, Default)]
struct PendingToolCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

#[derive(Debug, Default)]
struct ChatStreamState {
    response_id: Option<String>,
    created_sent: bool,
    saw_chunk: bool,
    message_open: bool,
    message_closed: bool,
    text: String,
    tool_calls: BTreeMap<u32, PendingToolCall>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
}

impl ChatStreamState {
    async fn handle_chunk(
        &mut self,
        chunk: ChatCompletionChunk,
        tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
        freeform_tools: &HashSet<String>,
    ) -> Result<(), ApiError> {
        if let Some(error) = chunk.error {
            let message = error
                .message
                .or_else(|| error.code.map(|code| code.to_string()))
                .unwrap_or_else(|| "unknown error".to_string());
            return Err(ApiError::Stream(format!(
                "chat completions error: {message}"
            )));
        }

        self.saw_chunk = true;

        if let Some(id) = chunk.id
            && self.response_id.is_none()
            && !id.is_empty()
        {
            self.response_id = Some(id.clone());
            self.created_sent = true;
            let _ = tx_event
                .send(Ok(ResponseEvent::Created {
                    response_id: Some(id),
                }))
                .await;
        }

        if let Some(usage) = chunk.usage {
            self.usage = Some(TokenUsage::from(usage));
        }

        for choice in chunk.choices {
            // Codex asks for a single choice; ignore any extra ones rather than
            // interleaving their deltas into one assistant message.
            if choice.index != 0 {
                continue;
            }
            if let Some(delta) = choice.delta {
                if let Some(content) = delta.content
                    && !content.is_empty()
                {
                    self.push_text(&content, tx_event).await;
                }
                if let Some(tool_calls) = delta.tool_calls {
                    for tool_call in tool_calls {
                        self.push_tool_call(tool_call);
                    }
                }
            }
            if let Some(finish_reason) = choice.finish_reason {
                self.finish_reason = Some(finish_reason);
                self.flush_items(tx_event, freeform_tools).await;
            }
        }

        Ok(())
    }

    async fn push_text(
        &mut self,
        delta: &str,
        tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
    ) {
        if !self.message_open {
            self.message_open = true;
            let _ = tx_event
                .send(Ok(ResponseEvent::OutputItemAdded(assistant_message(
                    Vec::new(),
                ))))
                .await;
        }
        self.text.push_str(delta);
        let _ = tx_event
            .send(Ok(ResponseEvent::OutputTextDelta(delta.to_string())))
            .await;
    }

    fn push_tool_call(&mut self, tool_call: ChatDeltaToolCall) {
        let entry = self.tool_calls.entry(tool_call.index).or_default();
        if let Some(id) = tool_call.id.filter(|id| !id.is_empty()) {
            entry.id = Some(id);
        }
        if let Some(function) = tool_call.function {
            if let Some(name) = function.name.filter(|name| !name.is_empty()) {
                // The name is delivered once; keep the first non-empty value.
                if entry.name.is_empty() {
                    entry.name = name;
                }
            }
            if let Some(arguments) = function.arguments {
                entry.arguments.push_str(&arguments);
            }
        }
    }

    /// Emits the completed assistant message and any tool calls.
    ///
    /// Safe to call more than once; already emitted items are not repeated.
    async fn flush_items(
        &mut self,
        tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
        freeform_tools: &HashSet<String>,
    ) {
        if self.message_open && !self.message_closed {
            self.message_closed = true;
            let text = std::mem::take(&mut self.text);
            let _ = tx_event
                .send(Ok(ResponseEvent::OutputItemDone(assistant_message(vec![
                    ContentItem::OutputText {
                        text,
                        annotations: None,
                        logprobs: None,
                    },
                ]))))
                .await;
        }

        let tool_calls = std::mem::take(&mut self.tool_calls);
        for (index, tool_call) in tool_calls {
            if tool_call.name.is_empty() {
                warn!(index, "chat completions tool call without a function name");
                continue;
            }
            let call_id = tool_call
                .id
                .unwrap_or_else(|| format!("call_{}", Uuid::new_v4()));
            let arguments = if tool_call.arguments.trim().is_empty() {
                "{}".to_string()
            } else {
                tool_call.arguments
            };
            let item = if freeform_tools.contains(&tool_call.name) {
                ResponseItem::CustomToolCall {
                    encrypted_content: None,
                    id: None,
                    status: None,
                    call_id,
                    name: tool_call.name,
                    namespace: None,
                    input: freeform_input_from_arguments(&arguments),
                    internal_chat_message_metadata_passthrough: None,
                }
            } else {
                ResponseItem::FunctionCall {
                    encrypted_content: None,
                    status: None,
                    id: None,
                    name: tool_call.name,
                    namespace: None,
                    arguments,
                    encrypted_function_args: None,
                    call_id,
                    internal_chat_message_metadata_passthrough: None,
                }
            };
            let _ = tx_event.send(Ok(ResponseEvent::OutputItemDone(item))).await;
        }
    }

    /// Completes the stream. Returns false when no completion can be reported.
    ///
    /// `allow_incomplete_stream` is true for an explicit `[DONE]`, which some
    /// servers send without a `finish_reason`. A bare EOF is only accepted when
    /// the provider already reported a `finish_reason`.
    async fn finish(
        &mut self,
        tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
        freeform_tools: &HashSet<String>,
        allow_incomplete_stream: bool,
    ) -> bool {
        if self.finish_reason.is_none() && !allow_incomplete_stream {
            return false;
        }
        // An explicit terminator with no chunks at all is a protocol error.
        if !self.saw_chunk {
            return false;
        }
        self.flush_items(tx_event, freeform_tools).await;

        let response_id = self
            .response_id
            .clone()
            .unwrap_or_else(|| format!("chatcmpl-{}", Uuid::new_v4()));
        let token_usage = self.usage.take();
        let _ = tx_event
            .send(Ok(ResponseEvent::Completed {
                response_id,
                token_usage,
                usage_metadata: None,
                end_turn: None,
            }))
            .await;
        true
    }
}

fn assistant_message(content: Vec<ContentItem>) -> ResponseItem {
    ResponseItem::Message {
        encrypted_content: None,
        status: None,
        id: None,
        role: "assistant".to_string(),
        content,
        phase: None,
        internal_chat_message_metadata_passthrough: None,
    }
}

/// Freeform tools are advertised with a single `input` string argument.
fn freeform_input_from_arguments(arguments: &str) -> String {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(arguments)
    else {
        return arguments.to_string();
    };
    match map.get("input") {
        Some(serde_json::Value::String(input)) => input.clone(),
        Some(other) => other.to_string(),
        None => arguments.to_string(),
    }
}
