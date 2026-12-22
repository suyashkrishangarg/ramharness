//! OpenAI-compatible Chat Completions provider.
//!
//! The wire path is deliberately direct: one HTTPS request to
//! `{base_url}/chat/completions`, one SSE stream back. There is no gateway and
//! no provider SDK in the engine path. The provider retries only when it has
//! emitted nothing yet, so a retry can never duplicate visible output.
//!
//! NIM is the development provider. The key is read from the environment by
//! [`crate::provider::ProviderSpec::build`] and lives only in this struct; it is
//! never written to the session log, the index or a diagnostic.

use std::time::Duration;

use eventsource_stream::Eventsource;
use futures::StreamExt;
use ram_core::CoreError;
use ram_core::ProviderFuture;
use ram_core::TokenUsage;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use serde_json::Value;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;

/// How long the stream may stay silent before the attempt is abandoned.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Total attempts for a request that produced no output.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERROR_BODY: usize = 2048;

/// One OpenAI-compatible Chat Completions endpoint.
#[derive(Debug, Clone)]
pub struct OpenAiCompatibleProvider {
    name: String,
    base_url: String,
    model: String,
    api_key: String,
    client: reqwest::Client,
    idle_timeout: Duration,
    max_attempts: u32,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(concat!("ramharness/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            name: name.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: api_key.into(),
            client,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
        }
    }

    /// Overrides the idle timeout; tests use a short one.
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    /// Overrides the number of attempts; tests use one.
    pub fn with_max_attempts(mut self, max_attempts: u32) -> Self {
        self.max_attempts = max_attempts.max(1);
        self
    }

    fn endpoint(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn body(&self, request: &TurnRequest) -> Value {
        let mut messages = Vec::with_capacity(request.history.len() + 1);
        for message in &request.history {
            messages.push(json!({
                "role": message.role.as_str(),
                "content": message.text,
            }));
        }
        messages.push(json!({
            "role": "user",
            "content": request.prompt,
        }));
        json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
        })
    }

    async fn stream_once(
        &self,
        request: &TurnRequest,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<TurnOutcome, AttemptError> {
        let pending = self
            .client
            .post(self.endpoint())
            .bearer_auth(&self.api_key)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&self.body(request))
            .send();
        // A queued request can hold the connection open without answering.
        let response = tokio::time::timeout(self.idle_timeout, pending)
            .await
            .map_err(|_| {
                AttemptError::Retryable(format!("no response in {} s", self.idle_timeout.as_secs()))
            })?
            .map_err(|err| {
                if err.is_connect() || err.is_timeout() {
                    AttemptError::Retryable(format!("request failed: {err}"))
                } else {
                    AttemptError::Fatal(CoreError::Provider(format!("request failed: {err}")))
                }
            })?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let body = truncate(&body);
            let message = format!("HTTP {}: {body}", status.as_u16());
            return if status.as_u16() == 429 || status.is_server_error() {
                Err(AttemptError::Retryable(message))
            } else {
                Err(AttemptError::Fatal(CoreError::Provider(message)))
            };
        }

        let mut stream = response.bytes_stream().eventsource();
        let item_id = "msg-1".to_string();
        let mut text = String::new();
        let mut usage = TokenUsage::default();
        let mut started = false;

        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(AttemptError::Fatal(CoreError::Cancelled)),
                next = tokio::time::timeout(self.idle_timeout, stream.next()) => next,
            };
            let event = match next {
                Err(_) => {
                    return Err(AttemptError::stream(
                        "the provider stopped streaming",
                        started,
                    ));
                }
                Ok(None) => break,
                Ok(Some(Err(err))) => {
                    return Err(AttemptError::stream(
                        format!("SSE stream error: {err}"),
                        started,
                    ));
                }
                Ok(Some(Ok(event))) => event,
            };

            if event.data.trim() == "[DONE]" {
                break;
            }
            let chunk: Value = match serde_json::from_str(&event.data) {
                Ok(chunk) => chunk,
                Err(err) => {
                    return Err(AttemptError::Fatal(CoreError::Provider(format!(
                        "provider sent malformed JSON: {err}"
                    ))));
                }
            };
            if let Some(reported) = parse_usage(&chunk) {
                usage = reported;
            }
            let Some(choice) = chunk.get("choices").and_then(|choices| choices.get(0)) else {
                continue;
            };
            let Some(delta) = choice
                .get("delta")
                .and_then(|delta| delta.get("content"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if delta.is_empty() {
                continue;
            }
            if !started {
                started = true;
                send(
                    events,
                    cancel,
                    TurnEvent::ItemStarted {
                        item_id: item_id.clone(),
                        item_type: "message".to_string(),
                    },
                )
                .await?;
            }
            text.push_str(delta);
            send(
                events,
                cancel,
                TurnEvent::ItemDelta {
                    item_id: item_id.clone(),
                    delta: delta.to_string(),
                },
            )
            .await?;
        }

        if text.is_empty() {
            return Err(AttemptError::Fatal(CoreError::Provider(
                ProviderError::Empty {
                    provider: self.name.clone(),
                }
                .to_string(),
            )));
        }

        send(
            events,
            cancel,
            TurnEvent::ItemCompleted {
                item_id,
                text: text.clone(),
            },
        )
        .await?;

        Ok(TurnOutcome {
            message: text,
            usage,
        })
    }
}

impl TurnProvider for OpenAiCompatibleProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let provider = self.clone();
        Box::pin(async move {
            let mut attempt = 1;
            loop {
                match provider.stream_once(&request, &events, &cancel).await {
                    Ok(outcome) => return Ok(outcome),
                    Err(AttemptError::Fatal(err)) => return Err(err),
                    Err(AttemptError::Retryable(reason)) if attempt < provider.max_attempts => {
                        let delay = Duration::from_millis(200 * u64::from(attempt));
                        attempt += 1;
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                            _ = tokio::time::sleep(delay) => {}
                        }
                        report_retry(&provider.name, attempt, &reason);
                    }
                    Err(AttemptError::Retryable(reason)) => {
                        return Err(CoreError::Provider(format!(
                            "provider {:?} gave up after {attempt} attempts: {reason}",
                            provider.name
                        )));
                    }
                }
            }
        })
    }
}

enum AttemptError {
    /// Safe to retry: nothing was emitted to the caller yet.
    Retryable(String),
    Fatal(CoreError),
}

impl AttemptError {
    fn stream(reason: impl std::fmt::Display, emitted: bool) -> Self {
        let reason = reason.to_string();
        if emitted {
            Self::Fatal(CoreError::Provider(format!(
                "{reason} after partial output; not retrying"
            )))
        } else {
            Self::Retryable(reason)
        }
    }
}

async fn send(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), AttemptError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(AttemptError::Fatal(CoreError::Cancelled)),
        sent = events.send(event) => sent.map_err(|_| {
            AttemptError::Fatal(CoreError::Provider("turn event channel closed".to_string()))
        }),
    }
}

fn parse_usage(chunk: &Value) -> Option<TokenUsage> {
    let usage = chunk.get("usage")?;
    Some(TokenUsage {
        input_tokens: usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

fn truncate(body: &str) -> String {
    let mut chars = body.chars();
    let short: String = chars.by_ref().take(MAX_ERROR_BODY).collect();
    if chars.next().is_some() {
        format!("{short}...")
    } else {
        short
    }
}

/// Retries are rare and worth a line on stderr in a headless process; the
/// engine has no logging dependency at this layer.
fn report_retry(provider: &str, attempt: u32, reason: &str) {
    ram_events::notice!(
        "{provider} did not answer ({reason}); trying again after attempt {attempt}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn usage_is_read_from_the_final_chunk() {
        let usage = parse_usage(&json!({
            "choices": [],
            "usage": {"prompt_tokens": 11, "completion_tokens": 7},
        }))
        .expect("usage");
        assert_eq!(
            usage,
            TokenUsage {
                input_tokens: 11,
                output_tokens: 7,
            }
        );
        assert!(parse_usage(&json!({"choices": []})).is_none());
    }

    #[test]
    fn the_request_carries_history_then_the_prompt() {
        let provider = OpenAiCompatibleProvider::new("nim", "https://example.test/v1", "m", "k");
        let request = TurnRequest {
            turn_id: "t1".to_string(),
            prompt: "second".to_string(),
            images: Vec::new(),
            history: vec![
                ram_core::TurnMessage::user("first"),
                ram_core::TurnMessage::assistant("reply"),
            ],
        };
        let body = provider.body(&request);
        assert_eq!(body["model"], "m");
        assert_eq!(body["stream"], true);
        assert_eq!(
            body["messages"],
            json!([
                {"role": "user", "content": "first"},
                {"role": "assistant", "content": "reply"},
                {"role": "user", "content": "second"},
            ])
        );
    }

    #[test]
    fn long_error_bodies_are_truncated() {
        let body = "x".repeat(MAX_ERROR_BODY + 10);
        let short = truncate(&body);
        assert!(short.ends_with("..."));
        assert_eq!(short.chars().count(), MAX_ERROR_BODY + 3);
    }
}
