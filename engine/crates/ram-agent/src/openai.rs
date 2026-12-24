//! OpenAI-compatible Chat Completions client with streaming tool calls.
//!
//! One client serves raminfer (local), NIM, OpenAI, OpenRouter, Ollama and any
//! other server that speaks `/chat/completions`. Differences handled here:
//!
//! - Tool calls arrive either whole in one chunk (raminfer) or as fragments
//!   keyed by `index` (OpenAI, NIM). Both are accumulated the same way.
//!   Gemini sends parallel calls whole, one per chunk, with no `index`: a new
//!   `id` where a call already has another one starts a new call.
//! - Prompt-cache hits are reported in `usage.prompt_tokens_details.cached_tokens`
//!   (OpenAI, Gemini), `usage.prompt_cache_hit_tokens` (DeepSeek) or
//!   `timings.cache_n` (raminfer, llama.cpp). All are read.
//! - Caching is automatic on those providers when the prompt's start is
//!   byte-identical between calls. Anthropic and Gemini models behind
//!   OpenRouter cache only at `cache_control` breakpoints, so for them the
//!   system prompt and the newest message carry one (`cache_breakpoints`).
//! - Reasoning text may stream in `delta.reasoning_content` or `delta.reasoning`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use eventsource_stream::Eventsource;
use futures::StreamExt;
use ram_core::CoreError;
use ram_core::TokenUsage;
use ram_core::TurnEvent;
use serde_json::Value;
use serde_json::json;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::guard::REPETITION_MARK;
use crate::guard::repetition_start;
use crate::guard::restates;
use crate::keys::Keys;
use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ModelClient;
use crate::model::ModelFuture;
use crate::model::ModelReply;
use crate::model::ModelRequest;
use crate::model::ModelToolCall;
use crate::model::StreamTarget;
use crate::model::Thought;
use crate::patience::Heard;
use crate::patience::Patience;
use crate::patience::Silent;
use crate::patience::next_part;
use crate::responses;
use crate::responses::Step;
use crate::responses::TokenError;
use crate::responses::TokenSource;
use crate::responses::Trouble;
use crate::sampling::Sampling;
use crate::sampling::Setting;

const MAX_ERROR_BODY: usize = 600;

/// An OpenAI-compatible endpoint.
#[derive(Clone)]
pub struct OpenAiChatClient {
    name: String,
    base_url: String,
    model: String,
    keys: Arc<Keys>,
    client: reqwest::Client,
    patience: Patience,
    max_attempts: u32,
    /// Attempts for HTTP 429; fewer when a fallback model can take over.
    rate_limit_attempts: u32,
    /// Extra body fields, such as `temperature` or `max_tokens`.
    extra: serde_json::Map<String, Value>,
    /// Mark `cache_control` breakpoints (see the module docs).
    cache_breakpoints: bool,
    /// Settings this model refused, and `effort=LEVEL` for a level it does
    /// not take; they are not sent again.
    refused: std::sync::Arc<std::sync::Mutex<BTreeSet<String>>>,
    /// Until when to leave pictures out, once the provider answered only
    /// without them. A picture service can be down while the model is not.
    blind_until: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
    /// Set for a ChatGPT plan: its account's tokens, and the Responses API
    /// in place of Chat Completions.
    plan: Option<Plan>,
}

const SILENT: &str = "the provider stopped streaming";

/// How long pictures are left out after that.
const BLIND_FOR: Duration = Duration::from_secs(300);
/// The longest a request with pictures waits in a provider's queue.
const PICTURE_QUEUE: Duration = Duration::from_secs(180);

/// The request without its pictures, each replaced by a word; `None` when it
/// has none.
fn without_pictures(request: &ModelRequest) -> Option<ModelRequest> {
    if request
        .messages
        .iter()
        .all(|message| message.images.is_empty())
    {
        return None;
    }
    let mut request = request.clone();
    for message in &mut request.messages {
        let count = std::mem::take(&mut message.images).len();
        if count > 0 {
            message.content.push_str(&format!(
                "\n[{count} picture(s) left out: the provider takes none at the moment, so you have not seen them. Go on by other means, and say so in the end if it matters.]"
            ));
        }
    }
    Some(request)
}

#[derive(Clone)]
struct Plan {
    tokens: Arc<dyn TokenSource>,
    /// Whether to send the model's thinking back to it.
    thoughts: Arc<AtomicBool>,
}

/// A client that notices when the other side is gone: silence alone does not
/// say so ([`crate::patience`]).
fn connection() -> reqwest::Client {
    let often = Duration::from_secs(30);
    reqwest::Client::builder()
        .tcp_keepalive(often)
        .http2_keep_alive_interval(often)
        .http2_keep_alive_timeout(often)
        .build()
        .unwrap_or_default()
}

/// Whether a provider and model cache only at explicit `cache_control`
/// breakpoints: Anthropic and Gemini models routed through OpenRouter.
pub fn needs_cache_breakpoints(provider: &str, model: &str) -> bool {
    provider == "openrouter"
        && (model.starts_with("anthropic/") || model.starts_with("google/gemini"))
}

impl std::fmt::Debug for OpenAiChatClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenAiChatClient")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("keys", &self.keys.len())
            .finish_non_exhaustive()
    }
}

impl OpenAiChatClient {
    /// `api_key` can hold several keys ([`crate::keys`]).
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        let (name, model) = (name.into(), model.into());
        let base_url = base_url.into().trim_end_matches('/').to_string();
        // Six attempts take half a minute, which a dropped Wi-Fi or a
        // provider's restart needs. A server on this computer that does not
        // answer is not running.
        let max_attempts = match Patience::is_near(&name, &base_url) {
            true => 3,
            false => 6,
        };
        Self {
            patience: Patience::with(&name, &base_url),
            cache_breakpoints: needs_cache_breakpoints(&name, &model),
            name,
            base_url,
            model,
            keys: Arc::new(Keys::new(api_key.as_deref())),
            client: connection(),
            max_attempts,
            rate_limit_attempts: RATE_LIMIT_ATTEMPTS,
            extra: serde_json::Map::new(),
            refused: std::sync::Arc::default(),
            blind_until: Arc::default(),
            plan: None,
        }
    }

    /// Pays with the ChatGPT plan of the account `tokens` speaks for.
    pub fn with_plan(mut self, tokens: Arc<dyn TokenSource>) -> Self {
        self.plan = Some(Plan {
            tokens,
            thoughts: Arc::new(AtomicBool::new(true)),
        });
        self
    }

    pub fn with_patience(mut self, patience: Patience) -> Self {
        self.patience = patience;
        self
    }

    pub fn with_max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = attempts.max(1);
        self
    }

    /// Attempts for a rate-limited call (default six). A client with a
    /// fallback behind it should give up early and let the fallback answer.
    pub fn with_rate_limit_attempts(mut self, attempts: u32) -> Self {
        self.rate_limit_attempts = attempts.max(1);
        self
    }

    fn endpoint(&self) -> String {
        let path = match self.plan {
            Some(_) => "responses",
            None => "chat/completions",
        };
        format!("{}/{path}", self.base_url)
    }

    /// Whether the provider reads back the `extra_content` it puts on a tool
    /// call; others refuse a field they do not know.
    fn takes_extra_content(&self) -> bool {
        let google = |text: &str| text.contains("gemini") || text.contains("google");
        google(&self.name) || google(&self.base_url) || google(&self.model)
    }

    /// The request body. Public for tests and for the Harness Lab's
    /// prefix-stability checks.
    pub fn body(&self, request: &ModelRequest) -> Value {
        if let Some(plan) = &self.plan {
            let thoughts = plan.thoughts.load(Ordering::Relaxed);
            let sampling = self.accepted(&request.sampling);
            return responses::body(&self.model, request, &sampling, thoughts);
        }
        let mut messages: Vec<Value> = request.messages.iter().map(message_json).collect();
        let wanted = self.lock_refused().contains(THOUGHTS_WANTED);
        let recent = recent_replies(request);
        let thoughts = self.own_thoughts(request).enumerate();
        for (wire, (index, thought)) in messages.iter_mut().zip(thoughts) {
            if let Some(thought) = thought {
                // A model that wants its thinking back may check it.
                let whole = wanted || index >= recent;
                wire[thought.field] = json!(if whole {
                    &thought.text
                } else {
                    conclusion(&thought.text)
                });
            } else if wanted && wire["role"] == "assistant" {
                wire["reasoning_content"] = json!("");
            }
        }
        if !self.takes_extra_content() {
            // Left by the model that answered before a switch.
            let calls = messages
                .iter_mut()
                .filter_map(|message| message.get_mut("tool_calls")?.as_array_mut())
                .flatten()
                .filter_map(Value::as_object_mut);
            calls.for_each(|call| {
                call.remove("extra_content");
            });
        }
        if self.cache_breakpoints {
            // The system prompt (with the tools before it) and the newest
            // message: the next call reads everything up to its previous end.
            let last = messages.len().saturating_sub(1);
            for index in [0, last] {
                if let Some(message) = messages.get_mut(index) {
                    mark_cache_breakpoint(message);
                }
            }
        }
        let mut body = serde_json::Map::new();
        body.insert("model".to_string(), json!(self.model));
        body.insert("messages".to_string(), Value::Array(messages));
        body.insert("stream".to_string(), json!(true));
        body.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
        if !request.tools.is_empty() {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect();
            body.insert("tools".to_string(), Value::Array(tools));
        }
        self.accepted(&request.sampling)
            .add_to_body(&self.name, &mut body);
        for (key, value) in &self.extra {
            body.insert(key.clone(), value.clone());
        }
        Value::Object(body)
    }

    /// For each message, the thinking to send back with it.
    fn own_thoughts<'a>(
        &self,
        request: &'a ModelRequest,
    ) -> impl Iterator<Item = Option<&'a Thought>> {
        let taken = !self.lock_refused().contains(THOUGHTS);
        let own = crate::route::label(self);
        request.messages.iter().map(move |message| {
            let thought = message.thought.as_ref()?;
            (taken && thought.model == own).then_some(thought)
        })
    }

    /// What to do about a refusal over earlier thinking: send it nowhere, or
    /// send the field with every reply. Each is tried once.
    fn thinking_trouble(&self, request: &ModelRequest, body: &str) -> Option<&'static str> {
        let said = body.to_ascii_lowercase();
        // The effort setting is another matter.
        let said = said
            .replace("reasoning_effort", "")
            .replace("reasoning effort", "");
        if !said.contains("reasoning") {
            return None;
        }
        let missing = ["passed back", "pass back", "missing", "required"];
        if missing.iter().any(|word| said.contains(word)) {
            let mut refused = self.lock_refused();
            refused.remove(THOUGHTS);
            return (refused.insert(THOUGHTS_WANTED.to_string()))
                .then_some("it wants its earlier thinking with every reply");
        }
        self.own_thoughts(request).flatten().next()?;
        self.lock_refused().insert(THOUGHTS.to_string());
        Some("it does not take its earlier thinking")
    }

    /// `sampling` without the settings this model has refused.
    fn accepted(&self, sampling: &Sampling) -> Sampling {
        let refused = self.lock_refused();
        let mut left = sampling.without(refused.iter());
        if self.plan.is_some() {
            let other = |name: &&String| {
                !Setting::named(name).is_some_and(|setting| setting.taken_by(&self.name))
            };
            left = left.without(left.names().filter(other));
        }
        while let Some(effort) = left.effort()
            && refused.contains(&format!("effort={effort}"))
        {
            left = left.lower_effort();
        }
        left
    }

    fn lock_refused(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.refused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The key or token to send. `refused` is one that was just refused.
    async fn bearer(&self, refused: Option<String>) -> Result<Option<String>, Attempt> {
        let Some(plan) = &self.plan else {
            return Ok(self.keys.pick());
        };
        match plan.tokens.token(refused).await {
            Ok(token) => Ok(Some(token)),
            Err(TokenError::SignIn(reason)) => Err(Attempt::Fatal(CoreError::Provider(reason))),
            Err(TokenError::Temporary(reason)) => Err(Attempt::Retryable(reason)),
        }
    }

    /// What to do about an error only a ChatGPT plan has.
    fn plan_trouble(&self, status: u16, body: &Value, emitted: bool) -> Option<Attempt> {
        let plan = self.plan.as_ref()?;
        match responses::trouble(status, body) {
            Trouble::Stop(reason) => Some(Attempt::Fatal(CoreError::Provider(reason))),
            Trouble::Later(reason) => Some(Attempt::stream(reason, emitted)),
            Trouble::Thoughts if plan.thoughts.swap(false, Ordering::Relaxed) => Some(
                Attempt::stream("it could not read its earlier thinking", emitted),
            ),
            Trouble::Thoughts | Trouble::Ordinary => None,
        }
    }

    async fn stream_once(
        &self,
        request: &ModelRequest,
        stream: &StreamTarget,
        cancel: &CancellationToken,
    ) -> Result<ModelReply, Attempt> {
        let sent = self.accepted(&request.sampling);
        let body = self.body(request);
        let mut refused = None;
        let (response, used) = loop {
            let bearer = tokio::select! {
                _ = cancel.cancelled() => return Err(Attempt::Fatal(CoreError::Cancelled)),
                bearer = self.bearer(refused.clone()) => bearer?,
            };
            let response = self.post(&body, bearer.as_deref(), cancel).await?;
            // A plan's token can be withdrawn before its time: renew it once.
            if self.plan.is_none() || response.status() != 401 || refused.is_some() {
                break (response, bearer);
            }
            refused = bearer;
        };

        let status = response.status();
        if !status.is_success() {
            let header_wait = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            let request_id = response
                .headers()
                .get("x-request-id")
                .and_then(|value| value.to_str().ok())
                .map(|id| format!(" (request {id})"))
                .unwrap_or_default();
            let body = response.text().await.unwrap_or_default();
            if self.plan.is_none()
                && let Some(key) = used
                && self.keys.failed(
                    &key,
                    status.as_u16(),
                    header_wait.or_else(|| retry_delay_in_body(&body)),
                )
            {
                return Err(Attempt::OtherKey(status.as_u16()));
            }
            let key = if status == reqwest::StatusCode::UNAUTHORIZED {
                "the provider did not accept the key: check it, or save a new one. "
            } else {
                ""
            };
            let message = format!(
                "{key}HTTP {}: {}{request_id}",
                status.as_u16(),
                truncate(&body)
            );
            let said = serde_json::from_str(&body).unwrap_or_default();
            if let Some(attempt) = self.plan_trouble(status.as_u16(), &said, false) {
                return Err(attempt);
            }
            if matches!(status.as_u16(), 400 | 422)
                && let Some(reason) = self.thinking_trouble(request, &body)
            {
                return Err(Attempt::Retryable(reason.to_string()));
            }
            return Err(Attempt::answered(
                status.as_u16(),
                message,
                &body,
                header_wait,
                &sent,
            ));
        }

        let (asked, heard) = (Instant::now(), Heard::now());
        let ear = heard.clone();
        let mut last = None;
        let mut events = (response.bytes_stream())
            .inspect(move |_| ear.mark())
            .eventsource();
        let mut acc = Accumulator::default();
        let mut reader = self
            .plan
            .as_ref()
            .map(|_| responses::Reader::new(&self.model));
        let mut whole = reader.is_none();
        let mut done = false;
        let mut patience = self.patience;
        if request
            .messages
            .iter()
            .any(|message| !message.images.is_empty())
        {
            patience.queued = patience.queued.min(PICTURE_QUEUE);
        }
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(Attempt::Fatal(CoreError::Cancelled)),
                next = next_part(&mut events, &heard, asked, last, patience) => next,
            };
            last = Some(Instant::now());
            let event = match next {
                Err(Silent) => {
                    return broken_off(acc, SILENT, sent);
                }
                Ok(None) => break,
                Ok(Some(Err(err))) => {
                    return broken_off(acc, format!("SSE stream error: {err}"), sent);
                }
                Ok(Some(Ok(event))) => event,
            };
            let data = event.data.trim();
            if data == "[DONE]" {
                done = true;
                break;
            }
            if data.is_empty() {
                continue;
            }
            let mut chunk: Value = match serde_json::from_str(data) {
                Ok(chunk) => chunk,
                Err(err) => {
                    let reason = format!("provider sent malformed JSON: {err}");
                    return broken_off(acc, reason, sent);
                }
            };
            if let Some(reader) = &mut reader {
                chunk = match reader.read(&chunk) {
                    Step::Chunk(chunk) => chunk,
                    Step::Last(chunk) => {
                        whole = true;
                        chunk
                    }
                    Step::Nothing => continue,
                    Step::Failed(error) => {
                        let attempt = self.plan_trouble(0, &error, acc.emitted);
                        return Err(attempt.unwrap_or_else(|| {
                            let reason =
                                format!("provider error: {}", truncate(&error.to_string()));
                            Attempt::Fatal(CoreError::Provider(reason))
                        }));
                    }
                };
            }
            if let Some(error) = chunk.get("error") {
                let body = error.to_string();
                let message = format!("provider error: {}", truncate(&body));
                // Some providers answer 200 and refuse inside the stream.
                let code = error["code"]
                    .as_u64()
                    .or_else(|| error["code"].as_str()?.parse().ok());
                return Err(match code.and_then(|code| u16::try_from(code).ok()) {
                    Some(code) if !acc.emitted => {
                        Attempt::answered(code, message, &body, None, &sent)
                    }
                    _ => Attempt::Fatal(CoreError::Provider(message)),
                });
            }
            let text = acc.apply(&chunk);
            if let Some(delta) = acc.take_reasoning(text.is_some() || !acc.calls.is_empty()) {
                send(
                    stream,
                    cancel,
                    TurnEvent::ReasoningDelta {
                        item_id: stream.item_id.clone(),
                        delta,
                    },
                )
                .await?;
            }
            if let Some((tool, target, bytes)) = acc.take_tool_progress() {
                send(
                    stream,
                    cancel,
                    TurnEvent::ToolInput {
                        item_id: stream.item_id.clone(),
                        tool,
                        target,
                        bytes,
                    },
                )
                .await?;
            }
            if let Some(text) = text {
                if !acc.emitted {
                    acc.emitted = true;
                    send(
                        stream,
                        cancel,
                        TurnEvent::ItemStarted {
                            item_id: stream.item_id.clone(),
                            item_type: "message".to_string(),
                        },
                    )
                    .await?;
                }
                send(
                    stream,
                    cancel,
                    TurnEvent::ItemDelta {
                        item_id: stream.item_id.clone(),
                        delta: text,
                    },
                )
                .await?;
            }
            // Dropping the stream closes the connection, which also stops
            // generation on servers that watch for it.
            if acc.stop_if_looping() {
                if !acc.text.is_empty() {
                    send(
                        stream,
                        cancel,
                        TurnEvent::ItemDelta {
                            item_id: stream.item_id.clone(),
                            delta: REPETITION_MARK.to_string(),
                        },
                    )
                    .await?;
                }
                whole = true;
                break;
            }
            if whole && reader.is_some() {
                break;
            }
        }
        // An answer comes with a finish reason, an end mark or its usage. A
        // connection that closed without any broke, whatever came before.
        let ended = done || acc.finish_reason.is_some() || acc.usage != TokenUsage::default();
        let silent = acc.finish_reason.is_none() && acc.text.is_empty() && acc.calls.is_empty();
        if !whole || !ended || silent {
            return broken_off(acc, "the answer ended early", sent);
        }
        if let Some(delta) = acc.take_reasoning(true) {
            send(
                stream,
                cancel,
                TurnEvent::ReasoningDelta {
                    item_id: stream.item_id.clone(),
                    delta,
                },
            )
            .await?;
        }
        let mut reply = acc.finish();
        reply.sampling = sent;
        Ok(reply)
    }

    async fn post(
        &self,
        body: &Value,
        bearer: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<reqwest::Response, Attempt> {
        let mut builder = self
            .client
            .post(self.endpoint())
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(body);
        if let Some(key) = bearer {
            builder = builder.bearer_auth(key);
        }
        // A ChatGPT plan's requests find the server that has read the start
        // of the conversation by this header, not by the body's key.
        if let Some(key) = body.get("prompt_cache_key").and_then(Value::as_str) {
            builder = builder.header("session-id", key);
        }
        tokio::select! {
            _ = cancel.cancelled() => return Err(Attempt::Fatal(CoreError::Cancelled)),
            response = tokio::time::timeout(self.patience.start, builder.send()) => match response {
                Ok(response) => response,
                // A queued request can hold the connection open without
                // answering; retry rather than wait for ever.
                Err(_) => {
                    return Err(Attempt::Retryable(format!(
                        "{} sent no response in {} s",
                        self.base_url,
                        self.patience.start.as_secs()
                    )));
                }
            },
        }
        .map_err(|err| {
            // `is_request`: a kept connection that the other side had closed.
            if err.is_connect() || err.is_timeout() || err.is_request() {
                Attempt::Retryable(format!("request to {} failed: {err}", self.base_url))
            } else {
                Attempt::Fatal(CoreError::Provider(format!("request failed: {err}")))
            }
        })
    }
}

impl ModelClient for OpenAiChatClient {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        let client = self.clone();
        Box::pin(async move {
            let mut attempt = 1;
            // Settings dropped to see whether the call then works.
            let mut dropped: Option<Sampling> = None;
            let asked = client.accepted(&request.sampling);
            let mut request = request;
            let mut blind = false;
            let blind_until = || {
                client
                    .blind_until
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            };
            if blind_until().is_some_and(|until| std::time::Instant::now() < until)
                && let Some(without) = without_pictures(&request)
            {
                request = without;
            }
            loop {
                match client.stream_once(&request, &stream, &cancel).await {
                    Ok(reply) => {
                        if blind {
                            *blind_until() = Some(std::time::Instant::now() + BLIND_FOR);
                        }
                        // The call works without them: this model refuses them.
                        if let Some(left) = dropped {
                            let gone = asked.without(left.names());
                            let mut refused = client.lock_refused();
                            refused.extend(gone.names().cloned());
                            let mut step = asked.clone();
                            while let Some(effort) = step.effort().map(str::to_string)
                                && left.effort().is_some_and(|now| now != effort)
                            {
                                refused.insert(format!("effort={effort}"));
                                step = step.lower_effort();
                            }
                        }
                        return Ok(reply);
                    }
                    Err(Attempt::Fatal(err)) => return Err(err),
                    Err(Attempt::Refused(reason, left)) => {
                        let gone = request.sampling.without(left.names());
                        let mut next: Vec<String> =
                            gone.names().map(|name| format!("without {name}")).collect();
                        if let Some(effort) = left.effort()
                            && request.sampling.effort() != Some(effort)
                        {
                            next.push(format!("with {effort} effort"));
                        }
                        ram_events::notice!(
                            "{}:{} refused the request; trying {}: {reason}",
                            client.name,
                            client.model,
                            next.join(" and ")
                        );
                        request.sampling = left.clone();
                        dropped = Some(left);
                    }
                    // Each key is tried once before any waiting.
                    Err(Attempt::OtherKey(status)) => {
                        ram_events::notice!(
                            "{}: {}; going on with another key",
                            client.name,
                            match status {
                                429 => "this key is at its limit",
                                _ => "a key was refused",
                            }
                        );
                    }
                    Err(Attempt::RateLimited(reason, wait))
                        if attempt < client.rate_limit_attempts =>
                    {
                        let delay = wait.unwrap_or_else(|| rate_limit_backoff(attempt));
                        let delay = match client.keys.rest() {
                            Some(rest) if client.keys.len() > 1 => delay.min(rest),
                            _ => delay,
                        };
                        attempt += 1;
                        ram_events::notice!(
                            "{} asks to wait (too many requests); trying again in {} s",
                            client.name,
                            delay.as_secs()
                        );
                        let retry = TurnEvent::ModelRetry {
                            limited: true,
                            wait_secs: delay.as_secs(),
                            attempt,
                            attempts: client.rate_limit_attempts,
                            reason,
                        };
                        tell(&stream, &cancel, retry).await?;
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                    Err(Attempt::RateLimited(reason, _)) => {
                        return Err(CoreError::Provider(format!(
                            "provider {:?} gave up after {attempt} attempts: {reason}",
                            client.name
                        )));
                    }
                    Err(Attempt::Retryable(reason)) if attempt < client.max_attempts => {
                        let delay = backoff(attempt);
                        attempt += 1;
                        // One failure can be the line; a second may be the pictures.
                        if (attempt > 2 || reason == SILENT)
                            && let Some(without) = without_pictures(&request)
                        {
                            request = without;
                            blind = true;
                            ram_events::notice!(
                                "{} does not answer a request with pictures; asking without them",
                                client.name
                            );
                        }
                        ram_events::notice!(
                            "{} did not answer ({reason}); trying again ({attempt} of {})",
                            client.name,
                            client.max_attempts
                        );
                        let retry = TurnEvent::ModelRetry {
                            limited: false,
                            wait_secs: delay.as_secs(),
                            attempt,
                            attempts: client.max_attempts,
                            reason,
                        };
                        tell(&stream, &cancel, retry).await?;
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                    Err(Attempt::Retryable(reason)) => {
                        return Err(CoreError::Provider(format!(
                            "provider {:?} gave up after {attempt} attempts: {reason}",
                            client.name
                        )));
                    }
                }
            }
        })
    }
}

/// Puts an ephemeral `cache_control` on a message's last text part, turning
/// string content into one text part. Assistant tool calls are left alone.
fn mark_cache_breakpoint(message: &mut Value) {
    let marker = json!({ "type": "ephemeral" });
    match message.get_mut("content") {
        Some(Value::String(text)) if !text.is_empty() => {
            let text = std::mem::take(text);
            message["content"] = json!([{ "type": "text", "text": text, "cache_control": marker }]);
        }
        Some(Value::Array(parts)) => {
            if let Some(part) = parts
                .iter_mut()
                .rev()
                .find(|part| part.get("type").and_then(Value::as_str) == Some("text"))
            {
                part["cache_control"] = marker;
            }
        }
        _ => {}
    }
}

/// In a client's `refused` once a provider does not take thinking back.
const THOUGHTS: &str = "thoughts";

/// Marks a model that refuses a conversation in which a reply has lost its
/// thinking. An empty field does where the thinking is gone.
const THOUGHTS_WANTED: &str = "thoughts wanted";

fn message_json(message: &ChatMessage) -> Value {
    match message.role {
        ChatRole::Assistant if !message.tool_calls.is_empty() => {
            let calls: Vec<Value> = message
                .tool_calls
                .iter()
                .map(|call| {
                    // Servers whose template reads the arguments refuse the
                    // whole conversation over one broken call in it. The
                    // call's result says what was wrong.
                    let whole = serde_json::from_str::<serde::de::IgnoredAny>(&call.arguments);
                    let arguments = whole.map_or("{}", |_| call.arguments.as_str());
                    let mut wire = json!({
                        "id": call.id,
                        "type": "function",
                        "function": { "name": call.name, "arguments": arguments },
                    });
                    if let Some(extra) = call.extra.as_ref().filter(|e| !responses::is_ours(e)) {
                        wire["extra_content"] = extra.clone();
                    }
                    wire
                })
                .collect();
            let content = if message.content.is_empty() {
                Value::Null
            } else {
                json!(message.content)
            };
            json!({ "role": "assistant", "content": content, "tool_calls": calls })
        }
        ChatRole::Tool => json!({
            "role": "tool",
            "tool_call_id": message.tool_call_id.clone().unwrap_or_default(),
            "content": message.content,
        }),
        ChatRole::User if !message.images.is_empty() => {
            let mut parts = vec![json!({ "type": "text", "text": message.content })];
            parts.extend(
                message
                    .images
                    .iter()
                    .map(|url| json!({ "type": "image_url", "image_url": { "url": url } })),
            );
            json!({ "role": "user", "content": parts })
        }
        role => json!({ "role": role.as_str(), "content": message.content }),
    }
}

/// Accumulates streamed chunks into one reply.
#[derive(Debug, Default)]
pub struct Accumulator {
    text: String,
    reasoning: String,
    reasoning_field: Option<&'static str>,
    calls: BTreeMap<u64, ModelToolCall>,
    /// Wire index -> key in `calls`; differs once a slot is reused.
    slots: BTreeMap<u64, u64>,
    usage: TokenUsage,
    cached: u64,
    finish_reason: Option<String>,
    /// Visible text was already streamed, so a retry would duplicate it.
    pub emitted: bool,
    /// Text plus reasoning length at the last loop check.
    checked: usize,
    /// Bytes of `reasoning` already streamed.
    reasoning_sent: usize,
    /// The call last reported by `take_tool_progress`, whether its target
    /// was known, and its size then.
    reported: Option<(u64, bool, usize)>,
}

/// Reasoning is streamed in pieces of at least this many bytes, so a long
/// thought does not write one log record per token.
const REASONING_PIECE: usize = 120;

/// A long tool call is reported again each time it grows by this much.
const TOOL_INPUT_PIECE: usize = 2048;

/// The file or command a tool call names, read from arguments that are still
/// arriving. `None` until the whole value is there.
fn early_target(arguments: &str) -> Option<String> {
    // These come first in practice; looking further would find the same words
    // inside a file's contents.
    let head: String = arguments.chars().take(400).collect();
    ["path", "file_path", "command"].iter().find_map(|key| {
        let (_, rest) = head.split_once(&format!("\"{key}\""))?;
        let value = rest.trim_start().strip_prefix(':')?.trim_start();
        serde_json::Deserializer::from_str(value)
            .into_iter::<String>()
            .next()?
            .ok()
    })
}

impl Accumulator {
    /// Reasoning not streamed yet, once there is enough of it or `all`.
    fn take_reasoning(&mut self, all: bool) -> Option<String> {
        let waiting = self.reasoning.get(self.reasoning_sent..)?;
        if waiting.is_empty() || (!all && waiting.len() < REASONING_PIECE) {
            return None;
        }
        let piece = waiting.to_string();
        self.reasoning_sent = self.reasoning.len();
        Some(piece)
    }

    /// The tool call being written, when there is something new to say: it
    /// started, its target became known, or it grew by another piece.
    fn take_tool_progress(&mut self) -> Option<(String, Option<String>, u64)> {
        let (&index, call) = self.calls.last_key_value()?;
        if call.name.is_empty() {
            return None;
        }
        let bytes = call.arguments.len();
        let known = match self.reported {
            Some((at, known, last)) if at == index => {
                let due = bytes >= last + TOOL_INPUT_PIECE;
                if !due && (known || bytes > 600) {
                    return None;
                }
                if !due && early_target(&call.arguments).is_none() {
                    return None;
                }
                known
            }
            _ => false,
        };
        let target = early_target(&call.arguments);
        self.reported = Some((index, known || target.is_some(), bytes));
        Some((call.name.clone(), target, bytes as u64))
    }

    /// Applies one chunk; returns visible text to stream, if any.
    pub fn apply(&mut self, chunk: &Value) -> Option<String> {
        if let Some(usage) = chunk.get("usage").filter(|usage| !usage.is_null()) {
            self.usage = TokenUsage {
                input_tokens: usage
                    .get("prompt_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                output_tokens: usage
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            };
            if let Some(cached) = usage
                .pointer("/prompt_tokens_details/cached_tokens")
                .and_then(Value::as_u64)
            {
                self.cached = self.cached.max(cached);
            }
            if let Some(cached) = usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64) {
                self.cached = self.cached.max(cached);
            }
        }
        if let Some(cached) = chunk.pointer("/timings/cache_n").and_then(Value::as_u64) {
            self.cached = self.cached.max(cached);
        }
        let choice = chunk.get("choices").and_then(|choices| choices.get(0))?;
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(reason.to_string());
        }
        let delta = choice.get("delta").or_else(|| choice.get("message"))?;
        for key in ["reasoning_content", "reasoning"] {
            // Some servers send the same words in both.
            if let Some(text) = delta.get(key).and_then(Value::as_str)
                && !text.is_empty()
            {
                self.reasoning.push_str(text);
                self.reasoning_field = Some(key);
                break;
            }
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (position, call) in calls.iter().enumerate() {
                let wire = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(position as u64);
                let mut index = *self.slots.get(&wire).unwrap_or(&wire);
                let id = call.get("id").and_then(Value::as_str).unwrap_or_default();
                if !id.is_empty()
                    && self
                        .calls
                        .get(&index)
                        .is_some_and(|existing| !existing.id.is_empty() && existing.id != id)
                {
                    index = self.calls.keys().next_back().map_or(0, |last| last + 1);
                    self.slots.insert(wire, index);
                }
                let entry = self.calls.entry(index).or_insert_with(|| ModelToolCall {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                    extra: None,
                });
                if let Some(extra) = call.get("extra_content")
                    && !extra.is_null()
                {
                    entry.extra = Some(extra.clone());
                }
                if let Some(id) = call.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    entry.id = id.to_string();
                }
                if let Some(function) = call.get("function") {
                    if let Some(name) = function.get("name").and_then(Value::as_str) {
                        entry.name.push_str(name);
                    }
                    match function.get("arguments") {
                        Some(Value::String(fragment)) => entry.arguments.push_str(fragment),
                        // Some servers send parsed objects instead of text.
                        Some(object @ Value::Object(_)) => entry.arguments = object.to_string(),
                        _ => {}
                    }
                }
            }
        }
        let text = delta.get("content").and_then(Value::as_str)?;
        if text.is_empty() {
            return None;
        }
        self.text.push_str(text);
        Some(text.to_string())
    }

    /// Checks every 256 streamed bytes whether the reply (or its reasoning)
    /// has become a loop. If so, cuts it after the first period, appends
    /// [`REPETITION_MARK`] to the text if there is any, sets the finish reason
    /// to `repetition` and returns true: the caller stops reading.
    pub fn stop_if_looping(&mut self) -> bool {
        let seen = self.text.len() + self.reasoning.len();
        if seen < self.checked + 256 {
            return false;
        }
        // The whole thought is read again for this one: less often.
        let mut looping =
            self.text.is_empty() && self.checked / 4096 != seen / 4096 && restates(&self.reasoning);
        self.checked = seen;
        if let Some(cut) = repetition_start(&self.reasoning) {
            self.reasoning.truncate(cut);
            looping = true;
        }
        if let Some(cut) = repetition_start(&self.text) {
            self.text.truncate(cut);
            looping = true;
        }
        if looping {
            if !self.text.is_empty() {
                self.text.push_str(REPETITION_MARK);
            }
            self.finish_reason = Some("repetition".to_string());
        }
        looping
    }

    pub fn finish(self) -> ModelReply {
        let tool_calls = self
            .calls
            .into_iter()
            .filter(|(_, call)| !call.name.is_empty())
            .enumerate()
            .map(|(position, (_, mut call))| {
                if call.id.is_empty() {
                    call.id = format!("call_{position}");
                }
                if call.arguments.trim().is_empty() {
                    call.arguments = "{}".to_string();
                }
                call
            })
            .collect();
        ModelReply {
            text: self.text,
            reasoning: self.reasoning,
            reasoning_field: self.reasoning_field,
            tool_calls,
            usage: self.usage,
            cached_input_tokens: self.cached,
            finish_reason: self.finish_reason,
            model: None,
            sampling: Sampling::default(),
        }
    }
}

/// The finish reason of an answer whose connection broke part way.
pub const BROKEN_OFF: &str = "broken_off";

/// What to do with a stream that broke: ask again when nothing was shown yet,
/// else hand over the text there is, for the loop to have it continued. A
/// tool call that was not finished is dropped.
fn broken_off(
    mut acc: Accumulator,
    reason: impl std::fmt::Display,
    sent: Sampling,
) -> Result<ModelReply, Attempt> {
    if acc.finish_reason.is_none() {
        if !acc.emitted {
            return Err(Attempt::Retryable(reason.to_string()));
        }
        ram_events::notice!("the connection broke within an answer ({reason})");
        acc.calls.clear();
        acc.finish_reason = Some(BROKEN_OFF.to_string());
    }
    let mut reply = acc.finish();
    reply.sampling = sent;
    Ok(reply)
}

enum Attempt {
    /// HTTP 400 to a request with settings: the error, and what is left of
    /// them for another try.
    Refused(String, Sampling),
    Retryable(String),
    /// The key is at its limit or refused, and another one is ready.
    OtherKey(u16),
    /// HTTP 429, with the wait the provider asked for when it said.
    RateLimited(String, Option<Duration>),
    Fatal(CoreError),
}

/// Attempts allowed for rate limits, which free tiers hit often.
const RATE_LIMIT_ATTEMPTS: u32 = 6;

/// A longer requested wait means a quota, not a burst limit.
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(120);

/// 1, 2, 4, 8, 16, then 30 seconds.
fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.saturating_sub(1).min(5)).min(30))
}

/// A 429 without a wait hint: 4, 8, 16, then 30 s. Five waits add up to
/// 88 s, longer than the per-minute window most providers count in (NVIDIA
/// NIM sends no `Retry-After`; 1+2+4+8+16 s gave up inside the window).
fn rate_limit_backoff(attempt: u32) -> Duration {
    backoff(attempt + 2)
}

/// The wait a provider puts in the body: Gemini's `"retryDelay": "17s"`,
/// or OpenRouter's `X-RateLimit-Reset` (epoch milliseconds) in metadata.
fn retry_delay_in_body(body: &str) -> Option<Duration> {
    if let Some(at) = body.find("\"retryDelay\"") {
        let rest = &body[at + "\"retryDelay\"".len()..];
        let digits: String = rest
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(seconds) = digits.parse::<u64>() {
            return Some(Duration::from_secs(seconds.max(1)));
        }
    }
    let at = body.find("\"X-RateLimit-Reset\"")?;
    let rest = &body[at + "\"X-RateLimit-Reset\"".len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    let reset_ms = digits.parse::<u64>().ok()?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some(Duration::from_millis(reset_ms.saturating_sub(now_ms)))
}

impl Attempt {
    /// What to do about an error with HTTP status `code`.
    fn answered(
        code: u16,
        message: String,
        body: &str,
        header_wait: Option<Duration>,
        sent: &Sampling,
    ) -> Self {
        match code {
            429 => {
                let wait = header_wait.or_else(|| retry_delay_in_body(body));
                if wait.is_some_and(|wait| wait > MAX_RATE_LIMIT_WAIT) {
                    // A daily quota, not a per-minute limit: waiting will not help.
                    Self::Fatal(CoreError::Provider(format!(
                        "{message} (the provider asks to wait more than {} s; not retrying)",
                        MAX_RATE_LIMIT_WAIT.as_secs()
                    )))
                } else {
                    Self::RateLimited(message, wait)
                }
            }
            408 | 409 | 500..=599 => Self::Retryable(message),
            400 | 422 if !sent.is_default() => Self::Refused(message, sent.without_refused(body)),
            _ => Self::Fatal(CoreError::Provider(message)),
        }
    }

    fn stream(reason: impl std::fmt::Display, emitted: bool) -> Self {
        if emitted {
            Self::Fatal(CoreError::Provider(format!(
                "{reason} after partial output; not retrying"
            )))
        } else {
            Self::Retryable(reason.to_string())
        }
    }
}

/// [`send`], between two attempts.
async fn tell(
    stream: &StreamTarget,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), CoreError> {
    match send(stream, cancel, event).await {
        Err(Attempt::Fatal(err)) => Err(err),
        _ => Ok(()),
    }
}

async fn send(
    stream: &StreamTarget,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), Attempt> {
    tokio::select! {
        _ = cancel.cancelled() => Err(Attempt::Fatal(CoreError::Cancelled)),
        sent = stream.events.send(event) => sent.map_err(|_| {
            Attempt::Fatal(CoreError::Provider("turn event channel closed".to_string()))
        }),
    }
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

/// Replies whose thinking goes back whole.
const WHOLE_THOUGHTS: usize = 3;

/// Where the newest [`WHOLE_THOUGHTS`] replies start in the request.
fn recent_replies(request: &ModelRequest) -> usize {
    let replies = request.messages.iter().enumerate().rev();
    replies
        .filter(|(_, message)| message.role == ChatRole::Assistant)
        .nth(WHOLE_THOUGHTS - 1)
        .map_or(0, |(index, _)| index)
}

/// The end of a long thought, where it says what it came to. Old thoughts
/// were a quarter of all input in 38 coding tasks (2026-12-25). Short ones
/// stay whole: each change makes the provider's cache read on from there.
fn conclusion(thought: &str) -> &str {
    const LONG: usize = 4800;
    const KEPT: usize = 1600;
    if thought.len() <= LONG {
        return thought;
    }
    let end = &thought[thought.ceil_char_boundary(thought.len() - KEPT)..];
    // From the start of a line or a sentence, when one is near.
    let near = &end[..end.floor_char_boundary(KEPT / 2)];
    let start = near
        .find('\n')
        .or_else(|| near.find(". "))
        .map_or(0, |at| at + 1);
    end[start..].trim_start()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn deepseek_cache_hits_are_read() {
        let mut acc = Accumulator::default();
        acc.apply(&json!({"choices":[],"usage":{"prompt_tokens":900,"completion_tokens":5,"prompt_cache_hit_tokens":768,"prompt_cache_miss_tokens":132}}));
        assert_eq!(acc.finish().cached_input_tokens, 768);
    }

    #[test]
    fn openrouter_claude_and_gemini_get_cache_breakpoints() {
        assert!(needs_cache_breakpoints(
            "openrouter",
            "anthropic/claude-sonnet-5.5"
        ));
        assert!(needs_cache_breakpoints(
            "openrouter",
            "google/gemini-3.5-flash"
        ));
        assert!(!needs_cache_breakpoints("openrouter", "z-ai/glm-5.3:free"));
        assert!(!needs_cache_breakpoints("gemini", "gemini-3.5-flash-lite"));
        let request = ModelRequest {
            sampling: Default::default(),
            messages: vec![
                ChatMessage::system("SYS"),
                ChatMessage::user("do it"),
                ChatMessage::assistant(
                    "",
                    vec![ModelToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        arguments: "{}".into(),
                        extra: None,
                    }],
                ),
                ChatMessage::tool("c1", "file text"),
            ],
            tools: Vec::new(),
        };
        let marked = OpenAiChatClient::new(
            "openrouter",
            "http://x",
            "anthropic/claude-sonnet-5.5",
            None,
        )
        .body(&request);
        let messages = marked["messages"].as_array().expect("messages");
        assert_eq!(messages[0]["content"][0]["text"], "SYS");
        assert_eq!(
            messages[0]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        assert_eq!(messages[1]["content"], "do it");
        assert_eq!(messages[3]["content"][0]["text"], "file text");
        assert_eq!(
            messages[3]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        assert_eq!(messages[3]["tool_call_id"], "c1");
        // Other routes keep plain string content.
        let plain = OpenAiChatClient::new("openrouter", "http://x", "z-ai/glm-5.3:free", None)
            .body(&request);
        assert_eq!(plain["messages"][0]["content"], "SYS");
        assert_eq!(plain["messages"][3]["content"], "file text");
    }

    #[test]
    fn whole_calls_without_an_index_stay_separate() {
        // Gemini's stream: one whole call per chunk, no `index`, own ids.
        let mut acc = Accumulator::default();
        for (id, path) in [("g1", "a.rs"), ("g2", "b.rs"), ("g3", "c.rs")] {
            acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"id":id,"type":"function","function":{"name":"read","arguments":format!("{{\"path\":\"{path}\"}}")}}]}}]}));
        }
        acc.apply(&json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}));
        let reply = acc.finish();
        let calls: Vec<(&str, &str, &str)> = reply
            .tool_calls
            .iter()
            .map(|call| {
                (
                    call.id.as_str(),
                    call.name.as_str(),
                    call.arguments.as_str(),
                )
            })
            .collect();
        assert_eq!(
            calls,
            [
                ("g1", "read", "{\"path\":\"a.rs\"}"),
                ("g2", "read", "{\"path\":\"b.rs\"}"),
                ("g3", "read", "{\"path\":\"c.rs\"}"),
            ]
        );
    }

    #[test]
    fn fragmented_tool_calls_are_joined_by_index() {
        let mut acc = Accumulator::default();
        acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"re","arguments":"{\"pa"}}]}}]}));
        acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"ad","arguments":"th\":\"a\"}"}}]}}]}));
        acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"index":1,"id":"c2","function":{"name":"glob","arguments":"{}"}}]}}]}));
        acc.apply(&json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}));
        let reply = acc.finish();
        assert_eq!(reply.tool_calls.len(), 2);
        assert_eq!(reply.tool_calls[0].name, "read");
        assert_eq!(reply.tool_calls[0].arguments, "{\"path\":\"a\"}");
        assert_eq!(reply.tool_calls[1].id, "c2");
        assert_eq!(reply.finish_reason.as_deref(), Some("tool_calls"));
    }

    #[test]
    fn a_whole_call_in_one_chunk_works_like_raminfer_sends_it() {
        let mut acc = Accumulator::default();
        acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"bash","arguments":"{\"command\":\"ls\"}"}}]}}]}));
        let reply = acc.finish();
        assert_eq!(reply.tool_calls[0].arguments, "{\"command\":\"ls\"}");
    }

    #[test]
    fn cache_hits_are_read_from_usage_or_timings() {
        let mut openai = Accumulator::default();
        openai.apply(&json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":64}}}));
        assert_eq!(openai.finish().cached_input_tokens, 64);

        let mut raminfer = Accumulator::default();
        raminfer.apply(&json!({"choices":[{"delta":{},"finish_reason":"stop"}],"timings":{"cache_n":283,"prompt_n":7}}));
        let reply = raminfer.finish();
        assert_eq!(reply.cached_input_tokens, 283);
    }

    #[test]
    fn a_looping_reply_is_cut_and_marked() {
        let mut acc = Accumulator::default();
        let mut stopped = false;
        for _ in 0..200 {
            acc.apply(
                &json!({"choices":[{"delta":{"content":"filler line for context pressure "}}]}),
            );
            if acc.stop_if_looping() {
                stopped = true;
                break;
            }
        }
        assert!(stopped, "the loop was not caught");
        let reply = acc.finish();
        assert_eq!(reply.finish_reason.as_deref(), Some("repetition"));
        assert!(
            reply
                .text
                .starts_with("filler line for context pressure \n[ramharness stopped")
        );
    }

    #[test]
    fn a_looping_thought_leaves_an_empty_reply() {
        let mut acc = Accumulator::default();
        let stopped = (0..2_000).any(|n| {
            let line = format!(
                "Sentence number {} of this long thought.\n",
                (n * n + n / 5) % 7
            );
            acc.apply(&json!({"choices":[{"delta":{"reasoning_content": line}}]}));
            acc.stop_if_looping()
        });
        assert!(stopped, "the loop was not caught");
        let reply = acc.finish();
        assert_eq!(reply.finish_reason.as_deref(), Some("repetition"));
        assert_eq!(reply.text, "");
    }

    #[test]
    fn a_thought_signature_goes_only_to_the_provider_that_wrote_it() {
        let request = ModelRequest {
            messages: vec![ChatMessage::assistant(
                "",
                vec![ModelToolCall {
                    id: "g1".to_string(),
                    name: "glob".to_string(),
                    arguments: "{}".to_string(),
                    extra: Some(json!({"google": {"thought_signature": "SIG"}})),
                }],
            )],
            tools: Vec::new(),
            sampling: Sampling::default(),
        };
        let sent = |name: &str| {
            let client = OpenAiChatClient::new(name, "http://x", "m", None);
            client.body(&request)["messages"][0]["tool_calls"][0]
                .get("extra_content")
                .is_some()
        };
        assert!(sent("gemini"));
        assert!(!sent("nim"));
    }

    #[test]
    fn an_old_long_thought_goes_back_as_its_conclusion() {
        let client = OpenAiChatClient::new("nim", "http://x", "m", None);
        let model = crate::route::label(&client);
        let long = format!(
            "{}\nSo the fault is in b.py. I change that.",
            "Let me see é. ".repeat(600)
        );
        let reply = |text: &str| ChatMessage {
            thought: Some(ram_core::Thought {
                text: text.to_string(),
                field: "reasoning_content",
                model: model.clone(),
            }),
            ..ChatMessage::assistant("done", Vec::new())
        };
        let mut messages = vec![ChatMessage::user("go"), reply(&long), reply("short")];
        messages.extend([reply(&long), reply(&long), reply(&long)]);
        let request = ModelRequest {
            messages,
            tools: Vec::new(),
            sampling: Default::default(),
        };
        let body = client.body(&request);
        let sent = |index: usize| {
            body["messages"][index]["reasoning_content"]
                .as_str()
                .expect("thought")
        };
        assert!(sent(1).len() <= 1600);
        assert!(sent(1).starts_with("Let me see") && long.ends_with(sent(1)));
        assert_eq!(sent(2), "short");
        assert_eq!([sent(3), sent(4), sent(5)], [&long, &long, &long]);
    }

    #[test]
    fn a_gemini_thought_signature_is_kept_and_sent_back() {
        let mut acc = Accumulator::default();
        acc.apply(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"g1","type":"function","extra_content":{"google":{"thought_signature":"SIG"}},"function":{"name":"glob","arguments":"{}"}}]}}]}));
        let reply = acc.finish();
        let extra = reply.tool_calls[0].extra.clone().expect("kept");
        assert_eq!(extra["google"]["thought_signature"], "SIG");
        let wire = message_json(&ChatMessage::assistant("", reply.tool_calls));
        assert_eq!(
            wire["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
            "SIG"
        );
        // Calls without it stay in the plain OpenAI shape.
        let plain = message_json(&ChatMessage::assistant(
            "",
            vec![ModelToolCall {
                id: "c".into(),
                name: "glob".into(),
                arguments: "{}".into(),
                extra: None,
            }],
        ));
        assert!(plain["tool_calls"][0].get("extra_content").is_none());
    }

    #[test]
    fn rate_limit_waits_are_read_from_gemini_and_openrouter_bodies() {
        let gemini = r#"{"error":{"code":429,"details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"17s"}]}}"#;
        assert_eq!(retry_delay_in_body(gemini), Some(Duration::from_secs(17)));
        // A reset a day away is a quota: far more than the two-minute cap.
        let tomorrow = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|now| now.as_millis() as u64 + 86_400_000)
            .unwrap_or_default();
        let openrouter =
            format!(r#"{{"metadata":{{"headers":{{"X-RateLimit-Reset":"{tomorrow}"}}}}}}"#);
        assert!(retry_delay_in_body(&openrouter).is_some_and(|wait| wait > MAX_RATE_LIMIT_WAIT));
        assert_eq!(retry_delay_in_body("{}"), None);
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(3), Duration::from_secs(4));
        assert_eq!(backoff(9), Duration::from_secs(30));
        let waits: u64 = (1..RATE_LIMIT_ATTEMPTS)
            .map(|attempt| rate_limit_backoff(attempt).as_secs())
            .sum();
        assert_eq!(rate_limit_backoff(1), Duration::from_secs(4));
        assert!(
            waits > 60,
            "rate-limit waits must outlast a one-minute window"
        );
    }

    #[test]
    fn a_long_tool_call_reports_its_target_and_size_as_it_is_written() {
        let mut acc = Accumulator::default();
        let mut say = |name: &str, arguments: &str| {
            acc.apply(&json!({"choices":[{"delta":{"tool_calls":[
                {"index":0,"id":"c1","function":{"name":name,"arguments":arguments}}]}}]}));
            acc.take_tool_progress()
        };
        assert_eq!(say("write", ""), Some(("write".to_string(), None, 0)));
        assert_eq!(say("", "{\"path\": \"a b"), None);
        let named = say("", ".html\", \"content\": \"");
        assert_eq!(
            named.map(|(_, target, _)| target),
            Some(Some("a b.html".to_string()))
        );
        assert_eq!(say("", "short"), None);
        let grown = say("", &"x".repeat(TOOL_INPUT_PIECE));
        assert_eq!(
            grown.map(|(_, target, _)| target),
            Some(Some("a b.html".to_string()))
        );
    }

    #[test]
    fn text_and_reasoning_are_kept_apart() {
        let mut acc = Accumulator::default();
        assert_eq!(
            acc.apply(&json!({"choices":[{"delta":{"reasoning_content":"think"}}]})),
            None
        );
        assert_eq!(
            acc.apply(&json!({"choices":[{"delta":{"content":"hi"}}]})),
            Some("hi".to_string())
        );
        let reply = acc.finish();
        assert_eq!(reply.text, "hi");
        assert_eq!(reply.reasoning, "think");
    }

    #[test]
    fn a_user_message_with_images_is_sent_as_content_parts() {
        let client = OpenAiChatClient::new("raminfer", "http://127.0.0.1:8080/v1/", "m", None);
        let body = client.body(&ModelRequest {
            sampling: Default::default(),
            messages: vec![ChatMessage {
                images: vec!["data:image/png;base64,AAAA".to_string()],
                ..ChatMessage::user("[view_image] a.png")
            }],
            tools: Vec::new(),
        });
        assert_eq!(
            body["messages"][0],
            json!({"role": "user", "content": [
                {"type": "text", "text": "[view_image] a.png"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
            ]})
        );
    }

    #[test]
    fn assistant_tool_calls_and_tool_results_use_the_wire_shape() {
        let client = OpenAiChatClient::new("raminfer", "http://127.0.0.1:8080/v1/", "m", None);
        let body = client.body(&ModelRequest {
            sampling: Default::default(),
            messages: vec![
                ChatMessage::user("go"),
                ChatMessage::assistant(
                    "",
                    vec![ModelToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        arguments: "{}".into(),
                        extra: None,
                    }],
                ),
                ChatMessage::tool("c1", "out"),
            ],
            tools: Vec::new(),
        });
        assert_eq!(body["messages"][1]["content"], Value::Null);
        assert_eq!(
            body["messages"][1]["tool_calls"][0]["function"]["name"],
            "read"
        );
        assert_eq!(
            body["messages"][2],
            json!({"role":"tool","tool_call_id":"c1","content":"out"})
        );
        assert!(body.get("tools").is_none());
        assert_eq!(
            client.endpoint(),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
    }
}
