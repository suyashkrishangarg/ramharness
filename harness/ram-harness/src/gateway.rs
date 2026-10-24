//! Local compatibility gateway: Responses and Anthropic Messages to NIM Chat.
//!
//! The gateway is for the Harness Lab only. It is never in the engine path.
//! Every request writes one redacted translation record to `gateway.jsonl`.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

use crate::redact::Redactor;
#[cfg(test)]
use crate::translate::ChatRequest;
use crate::translate::{
    AnthropicEmitter, CollectedToolCall, ResponsesEmitter, TokenUsage, ToolCallDelta,
    TranslationSummary, anthropic_to_chat, collect_tool_calls, parse_chat_chunk, responses_to_chat,
};

/// Gateway configuration.
#[derive(Debug, Clone)]
pub struct GatewayConfig {
    /// NIM base URL including `/v1`.
    pub upstream_base: String,
    pub api_key: String,
    /// Forces one model for every request when set.
    pub model: Option<String>,
    pub log_path: PathBuf,
}

/// A running gateway bound to an ephemeral localhost port.
pub struct GatewayHandle {
    pub port: u16,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl GatewayHandle {
    /// Base URL the harnesses should use.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for GatewayHandle {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Responses,
    Anthropic,
}

impl Protocol {
    fn name(self) -> &'static str {
        match self {
            Protocol::Responses => "responses",
            Protocol::Anthropic => "anthropic",
        }
    }
}

struct GatewayState {
    client: reqwest::Client,
    upstream: String,
    api_key: String,
    model: Option<String>,
    log: Mutex<std::fs::File>,
    redactor: Redactor,
}

/// Start the gateway on an ephemeral port.
pub fn start(config: GatewayConfig) -> Result<GatewayHandle, String> {
    if let Some(parent) = config.log_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create gateway log directory: {error}"))?;
    }
    let log = std::fs::File::create(&config.log_path)
        .map_err(|error| format!("could not create {}: {error}", config.log_path.display()))?;

    let state = Arc::new(GatewayState {
        client: reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|error| format!("could not build HTTP client: {error}"))?,
        upstream: config.upstream_base.trim_end_matches('/').to_string(),
        api_key: config.api_key,
        model: config.model,
        log: Mutex::new(log),
        redactor: Redactor::from_env(),
    });

    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/responses", post(responses_handler))
        .route("/v1/messages", post(anthropic_handler))
        .with_state(state);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("could not build gateway runtime: {error}"))?;
    let listener = runtime
        .block_on(TcpListener::bind("127.0.0.1:0"))
        .map_err(|error| format!("could not bind gateway: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("could not read gateway address: {error}"))?
        .port();

    let (shutdown, shutdown_rx) = oneshot::channel();
    let thread = std::thread::spawn(move || {
        runtime.block_on(async move {
            let served = axum::serve(listener, app).with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            });
            if let Err(error) = served.await {
                eprintln!("ram-harness gateway stopped: {error}");
            }
        });
    });

    Ok(GatewayHandle {
        port,
        shutdown: Some(shutdown),
        thread: Some(thread),
    })
}

async fn responses_handler(State(state): State<Arc<GatewayState>>, body: Bytes) -> Response {
    handle(state, body, Protocol::Responses).await
}

async fn anthropic_handler(State(state): State<Arc<GatewayState>>, body: Bytes) -> Response {
    handle(state, body, Protocol::Anthropic).await
}

async fn handle(state: Arc<GatewayState>, body: Bytes, protocol: Protocol) -> Response {
    let started = Instant::now();
    let request_id = format!("lab_{}", unix_millis());
    let body: Value = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(error) => {
            return error_response(
                protocol,
                StatusCode::BAD_REQUEST,
                &format!("invalid JSON body: {error}"),
            );
        }
    };

    let translated = match protocol {
        Protocol::Responses => responses_to_chat(&body),
        Protocol::Anthropic => anthropic_to_chat(&body),
    };
    let mut translated = match translated {
        Ok(translated) => translated,
        Err(message) => {
            log_request(
                &state,
                &request_id,
                protocol,
                None,
                None,
                started,
                None,
                Some(&state.redactor.redact(&message)),
            );
            return error_response(protocol, StatusCode::BAD_REQUEST, &message);
        }
    };

    if let Some(model) = &state.model {
        translated.request.model = model.clone();
    }
    let model = translated.request.model.clone();
    let summary = translated.summary.clone();
    let custom_tools: HashSet<String> = summary.custom_tools.iter().cloned().collect();

    let url = format!("{}/chat/completions", state.upstream);
    let sent = state
        .client
        .post(&url)
        .header(header::CONTENT_TYPE, "application/json")
        .bearer_auth(&state.api_key)
        .json(&translated.request)
        .send()
        .await;

    let upstream = match sent {
        Ok(upstream) => upstream,
        Err(error) => {
            let message = state
                .redactor
                .redact(&format!("upstream request failed: {error}"));
            log_request(
                &state,
                &request_id,
                protocol,
                Some(&model),
                Some(&summary),
                started,
                None,
                Some(&message),
            );
            return error_response(protocol, StatusCode::BAD_GATEWAY, &message);
        }
    };

    let status = upstream.status();
    if !status.is_success() {
        let body = upstream.text().await.unwrap_or_default();
        let message = state
            .redactor
            .redact(&format!("upstream returned {status}: {body}"));
        log_request(
            &state,
            &request_id,
            protocol,
            Some(&model),
            Some(&summary),
            started,
            None,
            Some(&message),
        );
        return error_response(protocol, StatusCode::BAD_GATEWAY, &message);
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::convert::Infallible>>(32);
    let task_state = Arc::clone(&state);
    let request_summary = summary.clone();
    let request_model = model.clone();
    let response_id = format!("resp_{}", unix_millis());
    let message_id = format!("msg_{}", unix_millis());

    tokio::spawn(async move {
        stream_upstream(
            task_state,
            protocol,
            request_id,
            request_model,
            request_summary,
            custom_tools,
            response_id,
            message_id,
            started,
            upstream,
            tx,
        )
        .await;
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[allow(clippy::too_many_arguments)]
async fn stream_upstream(
    state: Arc<GatewayState>,
    protocol: Protocol,
    request_id: String,
    model: String,
    summary: TranslationSummary,
    custom_tools: HashSet<String>,
    response_id: String,
    message_id: String,
    started: Instant,
    upstream: reqwest::Response,
    tx: mpsc::Sender<Result<Bytes, std::convert::Infallible>>,
) {
    let mut stream = upstream.bytes_stream();
    let mut buffer = String::new();
    let mut fragments: BTreeMap<usize, ToolCallDelta> = BTreeMap::new();
    let mut usage: Option<TokenUsage> = None;
    let mut finish_reason: Option<String> = None;
    let mut text_chars = 0usize;
    let mut protocol_error: Option<String> = None;

    let mut responses = (protocol == Protocol::Responses)
        .then(|| ResponsesEmitter::new(response_id.clone(), custom_tools));
    let mut anthropic = (protocol == Protocol::Anthropic)
        .then(|| AnthropicEmitter::new(message_id.clone(), model.clone()));

    let start_event = match protocol {
        Protocol::Responses => responses.as_ref().map(|emitter| emitter.start()),
        Protocol::Anthropic => anthropic.as_ref().map(|emitter| emitter.start()),
    };
    if let Some(event) = start_event
        && tx.send(Ok(Bytes::from(event))).await.is_err()
    {
        return;
    }

    'stream: while let Some(chunk) = stream.next().await {
        let bytes = match chunk {
            Ok(bytes) => bytes,
            Err(error) => {
                protocol_error = Some(format!("upstream stream failed: {error}"));
                break;
            }
        };
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        buffer = buffer.replace("\r\n", "\n");

        while let Some(position) = buffer.find("\n\n") {
            let event: String = buffer.drain(..position + 2).collect();
            let data = event
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() {
                continue;
            }
            if data == "[DONE]" {
                break 'stream;
            }

            let parsed = match parse_chat_chunk(&data) {
                Ok(parsed) => parsed,
                Err(error) => {
                    protocol_error = Some(error);
                    break 'stream;
                }
            };
            if let Some(error) = parsed.error {
                protocol_error = Some(error);
                break 'stream;
            }
            if let Some(delta) = parsed.content.as_deref() {
                let event = match protocol {
                    Protocol::Responses => responses.as_mut().map(|emitter| emitter.text(delta)),
                    Protocol::Anthropic => anthropic.as_mut().map(|emitter| emitter.text(delta)),
                };
                if let Some(event) = event
                    && tx.send(Ok(Bytes::from(event))).await.is_err()
                {
                    return;
                }
                text_chars += delta.chars().count();
            }
            for fragment in parsed.tool_calls {
                let entry = fragments.entry(fragment.index).or_default();
                if fragment.id.is_some() {
                    entry.id = fragment.id;
                }
                if fragment.name.is_some() {
                    entry.name = fragment.name;
                }
                if !fragment.arguments.is_empty() {
                    entry.arguments.push_str(&fragment.arguments);
                }
            }
            if parsed.finish_reason.is_some() {
                finish_reason = parsed.finish_reason;
            }
            if parsed.usage.is_some() {
                usage = parsed.usage;
            }
        }
    }

    let calls: Vec<CollectedToolCall> = collect_tool_calls(&fragments);
    let tool_call_count = calls.len();
    let final_event = match protocol {
        Protocol::Responses => responses
            .as_mut()
            .map(|emitter| emitter.finish(&calls, finish_reason.as_deref(), usage)),
        Protocol::Anthropic => anthropic
            .as_mut()
            .map(|emitter| emitter.finish(&calls, finish_reason.as_deref(), usage)),
    };
    if let Some(event) = final_event {
        let _ = tx.send(Ok(Bytes::from(event))).await;
    }

    if let Some(error) = &protocol_error {
        let event = protocol_error_event(protocol, error);
        let _ = tx.send(Ok(Bytes::from(event))).await;
    }

    log_request(
        &state,
        &request_id,
        protocol,
        Some(&model),
        Some(&summary),
        started,
        Some(json!({
            "finishReason": finish_reason,
            "textChars": text_chars,
            "toolCalls": tool_call_count,
            "usage": usage,
        })),
        protocol_error.as_deref(),
    );
}

fn protocol_error_event(protocol: Protocol, message: &str) -> String {
    match protocol {
        Protocol::Responses => format!(
            "data: {}\n\n",
            json!({
                "type": "response.failed",
                "response": {"status": "failed", "error": {"message": message}},
            })
        ),
        Protocol::Anthropic => format!(
            "event: error\ndata: {}\n\n",
            json!({
                "type": "error",
                "error": {"type": "api_error", "message": message},
            })
        ),
    }
}

fn error_response(protocol: Protocol, status: StatusCode, message: &str) -> Response {
    let body = match protocol {
        Protocol::Responses => json!({
            "error": {"message": message, "type": "gateway_error"},
        }),
        Protocol::Anthropic => json!({
            "type": "error",
            "error": {"type": "api_error", "message": message},
        }),
    };
    (status, axum::Json(body)).into_response()
}

#[allow(clippy::too_many_arguments)]
fn log_request(
    state: &GatewayState,
    request_id: &str,
    protocol: Protocol,
    model: Option<&str>,
    summary: Option<&TranslationSummary>,
    started: Instant,
    response: Option<Value>,
    error: Option<&str>,
) {
    let record = json!({
        "atUnixMs": unix_millis(),
        "requestId": request_id,
        "protocol": protocol.name(),
        "model": model,
        "durationMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "translation": summary,
        "response": response,
        "error": error,
    });
    if let Ok(mut log) = state.log.lock() {
        let _ = writeln!(log, "{record}");
        let _ = log.flush();
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Redact a Chat Completions request for tests without a live gateway.
#[cfg(test)]
pub fn redacted_request(request: &ChatRequest, redactor: &Redactor) -> String {
    redactor.redact(&serde_json::to_string(request).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_error_shapes_match_each_protocol() {
        let responses = error_response(Protocol::Responses, StatusCode::BAD_REQUEST, "bad");
        assert_eq!(responses.status(), StatusCode::BAD_REQUEST);
        let anthropic = error_response(Protocol::Anthropic, StatusCode::BAD_GATEWAY, "bad");
        assert_eq!(anthropic.status(), StatusCode::BAD_GATEWAY);
    }

    #[test]
    fn redacted_request_removes_the_key() {
        let mut redactor = Redactor::default();
        redactor.add_secret("nvapi-abcdefghijklmnop");
        let request = ChatRequest {
            model: "m".to_string(),
            messages: vec![json!({"role": "user", "content": "nvapi-abcdefghijklmnop"})],
            tools: None,
            tool_choice: None,
            parallel_tool_calls: None,
            stream: true,
            stream_options: crate::translate::StreamOptions {
                include_usage: true,
            },
            max_tokens: None,
            temperature: None,
            top_p: None,
        };
        let text = redacted_request(&request, &redactor);
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("abcdefghijklmnop"));
    }
}
