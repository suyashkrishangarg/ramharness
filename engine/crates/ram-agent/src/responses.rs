//! OpenAI's Responses API, for requests a ChatGPT plan pays for (ADR 0062).
//!
//! The chat client keeps its retries, loop guard and progress events; this
//! module writes the request body and turns each streamed event into the
//! Chat Completions chunk that says the same.
//!
//! What this route takes differs from the public API
//! (<https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations>):
//! `store` is false and `stream` true, function tools sit in a namespace, and
//! `temperature`, `max_output_tokens` and most other settings are refused.

use std::collections::BTreeMap;
use std::future::Future;
use std::hash::Hash;
use std::hash::Hasher;
use std::pin::Pin;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ModelRequest;
use crate::sampling::Sampling;

/// The namespace our tools are sent in.
const NAMESPACE: &str = "ramharness";
/// Where a call's `extra` keeps the thinking that led to it. The provider
/// stores nothing, so it goes back with the call.
const THOUGHTS: &str = "openai_reasoning";
/// Where a person sees and changes what a plan may be used for.
pub const MANAGE_USAGE: &str = "https://chatgpt.com/settings/usage";
const LIMIT: &str = "subscription_sharing_usage_limit_exceeded";

/// Why there is no token to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// Someone has to sign in.
    SignIn(String),
    /// It may work in a moment.
    Temporary(String),
}

pub type TokenFuture = Pin<Box<dyn Future<Output = Result<String, TokenError>> + Send>>;

/// Gives the access token of a signed-in account, renewed when it runs out.
pub trait TokenSource: Send + Sync {
    /// `refused` is a token the provider has just refused, if any.
    fn token(&self, refused: Option<String>) -> TokenFuture;
}

/// The request body. `thoughts` is false after the provider could not read
/// the thinking sent back to it (another account's, say).
pub(crate) fn body(
    model: &str,
    request: &ModelRequest,
    sampling: &Sampling,
    thoughts: bool,
) -> Value {
    let mut body = Map::new();
    let mut messages = request.messages.as_slice();
    if let [first, rest @ ..] = messages
        && first.role == ChatRole::System
    {
        body.insert("instructions".to_string(), json!(first.content));
        messages = rest;
    }
    let mut input = Vec::new();
    for message in messages {
        add_message(&mut input, model, message, thoughts);
    }
    body.insert(
        "prompt_cache_key".to_string(),
        json!(cache_key(&request.messages)),
    );
    body.insert("model".to_string(), json!(model));
    body.insert("input".to_string(), Value::Array(input));
    body.insert("store".to_string(), json!(false));
    body.insert("stream".to_string(), json!(true));
    body.insert(
        "include".to_string(),
        json!(["reasoning.encrypted_content"]),
    );
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                    // The API's own default would reject optional arguments.
                    "strict": false,
                })
            })
            .collect();
        body.insert(
            "tools".to_string(),
            json!([{
                "type": "namespace",
                "name": NAMESPACE,
                "description": "Work in the user's project.",
                "tools": tools,
            }]),
        );
    }
    let mut reasoning = json!({ "summary": "auto" });
    for (name, value) in sampling.json() {
        match name.as_str() {
            "effort" => {
                let word = value.as_str().unwrap_or_default();
                reasoning["effort"] = json!(if word == "off" { "none" } else { word });
            }
            "verbosity" => {
                body.insert("text".to_string(), json!({ "verbosity": value }));
            }
            "parallel_tool_calls" => {
                body.insert(name, value);
            }
            // The route refuses the others.
            _ => {}
        }
    }
    body.insert("reasoning".to_string(), reasoning);
    Value::Object(body)
}

/// The same for every request of a conversation: it brings them to the server
/// that has read the start already, which counts for less of the plan.
fn cache_key(messages: &[ChatMessage]) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    for message in messages.iter().take(2) {
        message.content.hash(&mut hash);
    }
    format!("ramharness-{:016x}", hash.finish())
}

fn add_message(input: &mut Vec<Value>, model: &str, message: &ChatMessage, thoughts: bool) {
    match message.role {
        ChatRole::System => {
            input.push(json!({ "role": "developer", "content": message.content }));
        }
        ChatRole::User => {
            let mut parts = vec![json!({ "type": "input_text", "text": message.content })];
            parts.extend(
                message
                    .images
                    .iter()
                    .map(|url| json!({ "type": "input_image", "image_url": url })),
            );
            input.push(json!({ "role": "user", "content": parts }));
        }
        ChatRole::Assistant => {
            if !message.content.is_empty() {
                input.push(json!({
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": message.content }],
                }));
            }
            for call in &message.tool_calls {
                let kept = call.extra.as_ref().and_then(|extra| extra.get(THOUGHTS));
                if let Some(kept) = kept
                    && thoughts
                    && kept["model"] == model
                    && let Some(items) = kept["items"].as_array()
                {
                    input.extend(items.iter().cloned());
                }
                input.push(json!({
                    "type": "function_call",
                    "call_id": call.id,
                    "namespace": NAMESPACE,
                    "name": call.name,
                    "arguments": call.arguments,
                }));
            }
        }
        ChatRole::Tool => input.push(json!({
            "type": "function_call_output",
            "call_id": message.tool_call_id.clone().unwrap_or_default(),
            "output": message.content,
        })),
    }
}

/// Whether `extra` is ours: other providers would refuse it.
pub(crate) fn is_ours(extra: &Value) -> bool {
    extra.get(THOUGHTS).is_some()
}

/// What one streamed event means.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    /// The same as a Chat Completions chunk.
    Chunk(Value),
    /// The last chunk: the answer is whole.
    Last(Value),
    /// The provider gave up; its `error` object.
    Failed(Value),
    Nothing,
}

/// Reads one answer's events.
#[derive(Debug)]
pub(crate) struct Reader {
    model: String,
    /// Bytes of arguments seen for each call.
    arguments: BTreeMap<u64, usize>,
    /// Thinking since the last call.
    thoughts: Vec<Value>,
}

impl Reader {
    pub(crate) fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            arguments: BTreeMap::new(),
            thoughts: Vec::new(),
        }
    }

    pub(crate) fn read(&mut self, event: &Value) -> Step {
        let index = event["output_index"].as_u64().unwrap_or(0);
        let delta = event["delta"].as_str().unwrap_or_default();
        match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" | "response.refusal.delta" => {
                chunk(json!({ "content": delta }))
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                chunk(json!({ "reasoning_content": delta }))
            }
            "response.reasoning_summary_part.added" if event["summary_index"] != 0 => {
                chunk(json!({ "reasoning_content": "\n\n" }))
            }
            "response.output_item.added" if event["item"]["type"] == "function_call" => {
                let item = &event["item"];
                self.arguments.insert(index, 0);
                call(
                    index,
                    json!({ "id": item["call_id"], "function": { "name": item["name"] } }),
                )
            }
            "response.function_call_arguments.delta" => {
                *self.arguments.entry(index).or_default() += delta.len();
                call(index, json!({ "function": { "arguments": delta } }))
            }
            "response.output_item.done" => self.item(index, &event["item"]),
            "response.completed" | "response.incomplete" => {
                Step::Last(self.end(&event["response"]))
            }
            "response.failed" => Step::Failed(event["response"]["error"].clone()),
            "error" => Step::Failed(match event.get("error") {
                Some(error) if error.is_object() => error.clone(),
                _ => event.clone(),
            }),
            _ => Step::Nothing,
        }
    }

    fn item(&mut self, index: u64, item: &Value) -> Step {
        match item["type"].as_str().unwrap_or_default() {
            // Its id means nothing to a provider that stores nothing.
            "reasoning" if item["encrypted_content"].is_string() => {
                self.thoughts.push(json!({
                    "type": "reasoning",
                    "summary": item["summary"],
                    "encrypted_content": item["encrypted_content"],
                }));
                Step::Nothing
            }
            "function_call" => {
                let mut said = Map::new();
                match self.arguments.get(&index) {
                    // It came without a start or without its arguments.
                    None => {
                        said.insert("id".to_string(), item["call_id"].clone());
                        said.insert(
                            "function".to_string(),
                            json!({ "name": item["name"], "arguments": item["arguments"] }),
                        );
                    }
                    Some(0) => {
                        said.insert(
                            "function".to_string(),
                            json!({ "arguments": item["arguments"] }),
                        );
                    }
                    Some(_) => {}
                }
                self.arguments.insert(index, 1);
                if !self.thoughts.is_empty() {
                    let items = std::mem::take(&mut self.thoughts);
                    said.insert(
                        "extra_content".to_string(),
                        json!({ THOUGHTS: { "model": self.model, "items": items } }),
                    );
                }
                if said.is_empty() {
                    return Step::Nothing;
                }
                call(index, Value::Object(said))
            }
            _ => Step::Nothing,
        }
    }

    fn end(&self, response: &Value) -> Value {
        let reason = match response["incomplete_details"]["reason"].as_str() {
            Some("max_output_tokens") => "length",
            Some(other) => other,
            None if self.arguments.is_empty() => "stop",
            None => "tool_calls",
        };
        let usage = &response["usage"];
        json!({
            "choices": [{ "delta": {}, "finish_reason": reason }],
            "usage": {
                "prompt_tokens": usage["input_tokens"],
                "completion_tokens": usage["output_tokens"],
                "prompt_tokens_details": {
                    "cached_tokens": usage["input_tokens_details"]["cached_tokens"],
                },
            },
        })
    }
}

fn chunk(delta: Value) -> Step {
    Step::Chunk(json!({ "choices": [{ "delta": delta }] }))
}

fn call(index: u64, mut said: Value) -> Step {
    said["index"] = json!(index);
    chunk(json!({ "tool_calls": [said] }))
}

/// What to do about an error of this route.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It will not get better by asking again.
    Stop(String),
    /// Ask again in a moment.
    Later(String),
    /// Ask again without the thinking we sent back.
    Thoughts,
    /// Nothing special about this route.
    Ordinary,
}

/// Reads an error answer (`body` as JSON, with HTTP `status`) or the error of
/// a stream that failed (`status` 0).
pub(crate) fn trouble(status: u16, body: &Value) -> Trouble {
    let error = body.get("error").filter(|e| e.is_object()).unwrap_or(body);
    let code = error["code"].as_str().unwrap_or_default();
    let said = ["message", "detail"]
        .iter()
        .find_map(|key| error[*key].as_str())
        .unwrap_or_default();
    match (code, status) {
        (LIMIT, _) => Trouble::Stop(format!(
            "Usage limit reached. Your ChatGPT plan, or the share of it this app may use, has \
             nothing left for now.\nRemedy: see and change it at {MANAGE_USAGE}, or choose \
             another model. ({code})"
        )),
        ("subscription_sharing_user_not_eligible", _) => Trouble::Stop(format!(
            "This ChatGPT account or workspace may not use its plan in other apps.\nRemedy: use \
             another account, or a provider with an API key. ({code})"
        )),
        ("subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable", _) => {
            Trouble::Later(format!("ChatGPT could not check the plan ({code})"))
        }
        (code, _) if code.contains("encrypted_content") => Trouble::Thoughts,
        ("invalid_request_error", 400) | ("", 400) if said.contains("encrypted") => {
            Trouble::Thoughts
        }
        (_, 401) => Trouble::Stop(format!(
            "ChatGPT did not accept the sign-in.\nRemedy: sign in again, in Settings or with \
             `ramharness chatgpt login`. {said}"
        )),
        ("rate_limit_exceeded" | "server_error" | "server_is_overloaded" | "slow_down", 0) => {
            Trouble::Later(format!("{code}: {said}"))
        }
        (_, 0) => Trouble::Stop(format!("the model stopped: {code} {said}")),
        _ => Trouble::Ordinary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelToolCall;
    use crate::model::ToolSchema;
    use pretty_assertions::assert_eq;

    fn request() -> ModelRequest {
        let call = ModelToolCall {
            id: "call_1".to_string(),
            name: "read_file".to_string(),
            arguments: "{}".to_string(),
            extra: Some(json!({ THOUGHTS: { "model": "gpt", "items": [
                { "type": "reasoning", "summary": [], "encrypted_content": "e" }
            ]}})),
        };
        let mut look = ChatMessage::user("look");
        look.images.push("data:image/png;base64,AA".to_string());
        ModelRequest {
            messages: vec![
                ChatMessage::system("be kind"),
                look,
                ChatMessage::assistant("reading", vec![call]),
                ChatMessage::tool("call_1", "text"),
            ],
            tools: vec![ToolSchema {
                name: "read_file".to_string(),
                description: "Reads".to_string(),
                parameters: json!({ "type": "object" }),
            }],
            sampling: Sampling::default(),
        }
    }

    #[test]
    fn the_body_is_what_the_route_takes() {
        let settings = json!({
            "effort": "off", "temperature": 0.5, "max_tokens": 9, "verbosity": "low", "seed": 1,
        });
        let sampling = Sampling::parse(settings.as_object().expect("object")).expect("settings");
        let mut said = body("gpt", &request(), &sampling, true);
        // A conversation keeps its key as it grows.
        let mut longer = request();
        longer.messages.push(longer.messages[1].clone());
        let later = body("gpt", &longer, &sampling, true);
        let key = said
            .as_object_mut()
            .expect("object")
            .remove("prompt_cache_key");
        assert!(key.is_some());
        assert_eq!(key.as_ref(), later.get("prompt_cache_key"));
        assert_eq!(
            said,
            json!({
                "model": "gpt",
                "instructions": "be kind",
                "store": false,
                "stream": true,
                "include": ["reasoning.encrypted_content"],
                "reasoning": { "summary": "auto", "effort": "none" },
                "text": { "verbosity": "low" },
                "input": [
                    { "role": "user", "content": [
                        { "type": "input_text", "text": "look" },
                        { "type": "input_image", "image_url": "data:image/png;base64,AA" },
                    ]},
                    { "role": "assistant", "content": [
                        { "type": "output_text", "text": "reading" },
                    ]},
                    { "type": "reasoning", "summary": [], "encrypted_content": "e" },
                    { "type": "function_call", "call_id": "call_1", "namespace": "ramharness",
                      "name": "read_file", "arguments": "{}" },
                    { "type": "function_call_output", "call_id": "call_1", "output": "text" },
                ],
                "tools": [{
                    "type": "namespace",
                    "name": "ramharness",
                    "description": "Work in the user's project.",
                    "tools": [{ "type": "function", "name": "read_file", "description": "Reads",
                                "parameters": { "type": "object" }, "strict": false }],
                }],
            })
        );
    }

    #[test]
    fn thinking_goes_back_only_to_the_model_that_thought_it() {
        let has = |model: &str, thoughts: bool| {
            body(model, &request(), &Sampling::default(), thoughts)["input"]
                .as_array()
                .expect("input")
                .iter()
                .any(|item| item["type"] == "reasoning")
        };
        assert!(has("gpt", true));
        assert!(!has("gpt", false));
        assert!(!has("other", true));
    }

    #[test]
    fn events_become_chunks() {
        let mut reader = Reader::new("gpt");
        let mut acc = crate::openai::Accumulator::default();
        let events = [
            json!({ "type": "response.created" }),
            json!({ "type": "response.reasoning_summary_text.delta", "delta": "hm" }),
            json!({ "type": "response.output_item.done", "output_index": 0, "item":
                { "type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "e" } }),
            json!({ "type": "response.output_text.delta", "output_index": 1, "delta": "Hello" }),
            json!({ "type": "response.output_item.added", "output_index": 2, "item":
                { "type": "function_call", "call_id": "call_a", "name": "grep", "arguments": "" } }),
            json!({ "type": "response.function_call_arguments.delta", "output_index": 2, "delta": "{\"a\"" }),
            json!({ "type": "response.function_call_arguments.delta", "output_index": 2, "delta": ":1}" }),
            json!({ "type": "response.output_item.done", "output_index": 2, "item":
                { "type": "function_call", "call_id": "call_a", "name": "grep", "arguments": "{\"a\":1}" } }),
            // One that only comes whole.
            json!({ "type": "response.output_item.done", "output_index": 3, "item":
                { "type": "function_call", "call_id": "call_b", "name": "glob", "arguments": "{}" } }),
        ];
        for event in &events {
            match reader.read(event) {
                Step::Chunk(chunk) => {
                    acc.apply(&chunk);
                }
                Step::Nothing => {}
                other => panic!("{other:?}"),
            }
        }
        let Step::Last(last) = reader.read(&json!({ "type": "response.completed", "response": {
            "usage": { "input_tokens": 9, "output_tokens": 4,
                       "input_tokens_details": { "cached_tokens": 5 } },
        }})) else {
            panic!("not the last");
        };
        acc.apply(&last);
        let reply = acc.finish();
        assert_eq!(reply.text, "Hello");
        assert_eq!(reply.reasoning, "hm");
        assert_eq!(
            (reply.usage.input_tokens, reply.usage.output_tokens),
            (9, 4)
        );
        assert_eq!(reply.cached_input_tokens, 5);
        assert_eq!(reply.finish_reason.as_deref(), Some("tool_calls"));
        let calls: Vec<_> = reply
            .tool_calls
            .iter()
            .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
            .collect();
        assert_eq!(
            calls,
            [("call_a", "grep", "{\"a\":1}"), ("call_b", "glob", "{}")]
        );
        let kept = reply.tool_calls[0].extra.as_ref().expect("thinking kept");
        assert_eq!(kept[THOUGHTS]["items"][0]["encrypted_content"], "e");
        assert!(reply.tool_calls[1].extra.is_none());
    }

    #[test]
    fn errors_say_what_to_do() {
        let limit = json!({ "error": { "code": LIMIT, "message": "no" } });
        assert!(matches!(trouble(429, &limit), Trouble::Stop(text) if text.contains(MANAGE_USAGE)));
        // The same, after the stream began.
        assert!(
            matches!(trouble(0, &limit["error"]), Trouble::Stop(text) if text.contains(MANAGE_USAGE))
        );
        let away = json!({ "error": { "code": "subscription_sharing_usage_unavailable" } });
        assert!(matches!(trouble(503, &away), Trouble::Later(_)));
        assert!(
            matches!(trouble(401, &json!({ "detail": "no" })), Trouble::Stop(text) if text.contains("sign in again"))
        );
        assert_eq!(
            trouble(
                400,
                &json!({ "error": { "code": "invalid_encrypted_content" } })
            ),
            Trouble::Thoughts
        );
        assert_eq!(
            trouble(403, &json!({ "detail": "region" })),
            Trouble::Ordinary
        );
    }
}
