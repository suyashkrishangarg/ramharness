//! Wire translation for the Harness Lab gateway.
//!
//! Two inbound protocols are accepted and both are translated to NVIDIA NIM's
//! Chat Completions API:
//!
//! - OpenAI Responses (`/v1/responses`) for the Codex harness.
//! - Anthropic Messages (`/v1/messages`) for the Claude Code harness.
//!
//! Translation is deliberately narrow. Anything the gateway cannot represent
//! fails with a precise message instead of being silently dropped.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};

/// Token counts reported by the upstream.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub reasoning_tokens: u64,
}

/// A Chat Completions request built from either inbound protocol.
#[derive(Debug, Clone, Serialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    pub stream: bool,
    pub stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamOptions {
    pub include_usage: bool,
}

/// What the gateway changed, recorded once per request.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationSummary {
    pub messages: usize,
    pub system_chars: usize,
    pub tools: Vec<String>,
    pub custom_tools: Vec<String>,
    pub ignored: Vec<String>,
    pub warnings: Vec<String>,
}

/// One translated request plus its translation record.
#[derive(Debug, Clone)]
pub struct Translation {
    pub request: ChatRequest,
    pub summary: TranslationSummary,
}

/// Translate an OpenAI Responses request into Chat Completions.
pub fn responses_to_chat(body: &Value) -> Result<Translation, String> {
    let model = required_str(body, "model")?.to_string();
    let mut summary = TranslationSummary::default();
    let mut messages = Vec::new();
    let mut custom_tools = HashSet::new();

    match body.get("input") {
        Some(Value::String(text)) => messages.push(json!({"role": "user", "content": text})),
        Some(Value::Array(items)) => {
            for item in items {
                translate_responses_item(item, &mut messages, &mut custom_tools, &mut summary)?;
            }
        }
        Some(Value::Null) | None => {
            return Err("responses request has no `input`".to_string());
        }
        Some(other) => {
            return Err(format!(
                "responses request `input` must be a string or array, got {}",
                kind_of(other)
            ));
        }
    }

    let tools = translate_responses_tools(body.get("tools"), &mut custom_tools, &mut summary)?;
    let tool_choice = translate_tool_choice(body.get("tool_choice"));
    let max_tokens = body.get("max_output_tokens").and_then(Value::as_u64);
    summary.messages = messages.len();
    summary.system_chars = messages
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
        .map(|message| text_of(message.get("content")).len())
        .sum();
    summary.custom_tools = custom_tools.into_iter().collect();
    summary.custom_tools.sort();

    Ok(Translation {
        request: ChatRequest {
            model,
            messages,
            tools,
            tool_choice,
            parallel_tool_calls: body.get("parallel_tool_calls").and_then(Value::as_bool),
            stream: true,
            stream_options: StreamOptions {
                include_usage: true,
            },
            max_tokens,
            temperature: None,
            top_p: None,
        },
        summary,
    })
}

fn translate_responses_item(
    item: &Value,
    messages: &mut Vec<Value>,
    custom_tools: &mut HashSet<String>,
    summary: &mut TranslationSummary,
) -> Result<(), String> {
    if let Value::String(text) = item {
        messages.push(json!({"role": "user", "content": text}));
        return Ok(());
    }

    let kind = item.get("type").and_then(Value::as_str).ok_or_else(|| {
        format!(
            "responses input item has no type: {}",
            truncate(&item.to_string())
        )
    })?;

    match kind {
        "message" => {
            let role = item.get("role").and_then(Value::as_str).unwrap_or("user");
            let role = if role == "developer" { "system" } else { role };
            let content = responses_content(item.get("content"));
            messages.push(json!({"role": role, "content": content}));
        }
        "function_call" => {
            let call_id = required_str(item, "call_id")?;
            let name = required_str(item, "name")?;
            let arguments = item
                .get("arguments")
                .map(|value| text_of(Some(value)))
                .unwrap_or_else(|| "{}".to_string());
            push_assistant_tool_call(messages, call_id, name, &arguments);
        }
        "custom_tool_call" => {
            let call_id = required_str(item, "call_id")?;
            let name = required_str(item, "name")?;
            custom_tools.insert(name.to_string());
            let input = item
                .get("input")
                .map(|value| text_of(Some(value)))
                .unwrap_or_default();
            let arguments = json!({"input": input}).to_string();
            push_assistant_tool_call(messages, call_id, name, &arguments);
        }
        "function_call_output" | "custom_tool_call_output" => {
            let call_id = required_str(item, "call_id")?;
            let output = item
                .get("output")
                .map(|value| text_of(Some(value)))
                .unwrap_or_default();
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": output,
            }));
        }
        "reasoning" => summary.ignored.push("reasoning".to_string()),
        "item_reference" => summary.ignored.push("item_reference".to_string()),
        other => {
            return Err(format!(
                "unsupported responses input item type {other:?}; refusing to drop it"
            ));
        }
    }
    Ok(())
}

fn push_assistant_tool_call(messages: &mut Vec<Value>, call_id: &str, name: &str, arguments: &str) {
    let call = json!({
        "id": call_id,
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    });
    let reuse = messages
        .last_mut()
        .is_some_and(|message| message.get("role").and_then(Value::as_str) == Some("assistant"));
    if let Some(last) = messages.last_mut().filter(|_| reuse) {
        if last.get("tool_calls").is_none() {
            last["tool_calls"] = json!([]);
        }
        last["tool_calls"]
            .as_array_mut()
            .expect("tool_calls array")
            .push(call);
        if last.get("content").is_none() {
            last["content"] = Value::Null;
        }
    } else {
        messages.push(json!({
            "role": "assistant",
            "content": Value::Null,
            "tool_calls": [call],
        }));
    }
}

fn translate_responses_tools(
    tools: Option<&Value>,
    custom_tools: &mut HashSet<String>,
    summary: &mut TranslationSummary,
) -> Result<Option<Vec<Value>>, String> {
    let Some(tools) = tools else {
        return Ok(None);
    };
    let list = match tools {
        Value::Array(list) => list,
        Value::Object(map) => match map.get("tools") {
            Some(Value::Array(list)) => list,
            _ => return Err("responses `tools` object has no tools array".to_string()),
        },
        Value::Null => return Ok(None),
        other => {
            return Err(format!(
                "responses `tools` must be an array, got {}",
                kind_of(other)
            ));
        }
    };

    let mut translated = Vec::new();
    for tool in list {
        let kind = match tool.get("type").and_then(Value::as_str) {
            Some(kind) => kind,
            None => {
                return Err(format!(
                    "tool entry has no type: {}",
                    truncate(&tool.to_string())
                ));
            }
        };
        if kind != "function" && kind != "custom" {
            let label = tool.get("name").and_then(Value::as_str).unwrap_or(kind);
            summary.warnings.push(format!(
                "hosted tool {label} ({kind}) was not advertised to the model"
            ));
            continue;
        }
        let name = tool.get("name").and_then(Value::as_str).ok_or_else(|| {
            format!(
                "tool entry has no string `name`: {}",
                truncate(&tool.to_string())
            )
        })?;
        summary.tools.push(name.to_string());
        match kind {
            "function" => {
                let description = tool.get("description").and_then(Value::as_str);
                let parameters = tool
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                translated.push(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": description,
                        "parameters": parameters,
                    },
                }));
            }
            "custom" => {
                custom_tools.insert(name.to_string());
                let description = tool.get("description").and_then(Value::as_str);
                translated.push(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": description,
                        "parameters": {
                            "type": "object",
                            "properties": {
                                "input": {
                                    "type": "string",
                                    "description": "Raw freeform tool input.",
                                },
                            },
                            "required": ["input"],
                        },
                    },
                }));
            }
            other => summary
                .warnings
                .push(format!("tool {name} of type {other} was not advertised")),
        }
    }
    Ok(Some(translated))
}

/// Translate an Anthropic Messages request into Chat Completions.
pub fn anthropic_to_chat(body: &Value) -> Result<Translation, String> {
    let model = required_str(body, "model")?.to_string();
    let mut summary = TranslationSummary::default();
    let mut messages = Vec::new();

    if let Some(system) = body.get("system") {
        let system = text_of(Some(system));
        if !system.is_empty() {
            summary.system_chars = system.len();
            messages.push(json!({"role": "system", "content": system}));
        }
    }

    let Some(Value::Array(turns)) = body.get("messages") else {
        return Err("anthropic request has no `messages` array".to_string());
    };
    for turn in turns {
        translate_anthropic_turn(turn, &mut messages, &mut summary)?;
    }

    let tools = translate_anthropic_tools(body.get("tools"), &mut summary);
    let tool_choice = translate_tool_choice(body.get("tool_choice"));
    let max_tokens = body.get("max_tokens").and_then(Value::as_u64);
    summary.messages = messages.len();

    Ok(Translation {
        request: ChatRequest {
            model,
            messages,
            tools,
            tool_choice,
            parallel_tool_calls: None,
            stream: true,
            stream_options: StreamOptions {
                include_usage: true,
            },
            max_tokens,
            temperature: body.get("temperature").and_then(Value::as_f64),
            top_p: body.get("top_p").and_then(Value::as_f64),
        },
        summary,
    })
}

fn translate_anthropic_turn(
    turn: &Value,
    messages: &mut Vec<Value>,
    summary: &mut TranslationSummary,
) -> Result<(), String> {
    let role = required_str(turn, "role")?;
    match turn.get("content") {
        Some(Value::String(text)) => {
            messages.push(json!({"role": role, "content": text}));
            Ok(())
        }
        Some(Value::Array(blocks)) => {
            let mut text = String::new();
            let mut tool_calls = Vec::new();
            let mut tool_results = Vec::new();

            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        text.push_str(block.get("text").and_then(Value::as_str).unwrap_or(""))
                    }
                    Some("tool_use") => {
                        let id = required_str(block, "id")?;
                        let name = required_str(block, "name")?;
                        let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                        tool_calls.push(json!({
                            "id": id,
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": input.to_string(),
                            },
                        }));
                    }
                    Some("tool_result") => {
                        let id = required_str(block, "tool_use_id")?;
                        let content = block
                            .get("content")
                            .map(|value| text_of(Some(value)))
                            .unwrap_or_default();
                        tool_results.push(json!({
                            "role": "tool",
                            "tool_call_id": id,
                            "content": content,
                        }));
                    }
                    Some("thinking") | Some("redacted_thinking") => {
                        summary.ignored.push("thinking".to_string());
                    }
                    Some("image") => {
                        return Err(
                            "image content is not supported by the C0.6 gateway".to_string()
                        );
                    }
                    Some(other) => {
                        return Err(format!(
                            "unsupported anthropic content block {other:?}; refusing to drop it"
                        ));
                    }
                    None => {
                        return Err("anthropic content block has no type".to_string());
                    }
                }
            }

            if role == "assistant" {
                if !tool_calls.is_empty() {
                    messages.push(json!({
                        "role": "assistant",
                        "content": if text.is_empty() { Value::Null } else { Value::String(text) },
                        "tool_calls": tool_calls,
                    }));
                } else if !text.is_empty() {
                    messages.push(json!({"role": "assistant", "content": text}));
                }
            } else {
                for result in tool_results {
                    messages.push(result);
                }
                if !text.is_empty() {
                    messages.push(json!({"role": "user", "content": text}));
                }
            }
            Ok(())
        }
        _ => Err("anthropic message has no string or array `content`".to_string()),
    }
}

fn translate_anthropic_tools(
    tools: Option<&Value>,
    summary: &mut TranslationSummary,
) -> Option<Vec<Value>> {
    let list = tools?.as_array()?;
    let mut translated = Vec::new();
    for tool in list {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        summary.tools.push(name.to_string());
        translated.push(json!({
            "type": "function",
            "function": {
                "name": name,
                "description": tool.get("description").and_then(Value::as_str),
                "parameters": tool
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            },
        }));
    }
    Some(translated)
}

fn translate_tool_choice(choice: Option<&Value>) -> Option<Value> {
    match choice {
        Some(Value::String(value)) => Some(Value::String(value.clone())),
        Some(Value::Object(map)) => {
            let kind = map.get("type").and_then(Value::as_str)?;
            let mapped = match kind {
                "auto" => json!("auto"),
                "any" | "required" => json!("required"),
                "none" => json!("none"),
                "function" => map.get("function").cloned()?,
                "tool" => json!({
                    "type": "function",
                    "function": {"name": map.get("name").and_then(Value::as_str)?},
                }),
                _ => return None,
            };
            Some(mapped)
        }
        _ => None,
    }
}

/// One streamed tool-call fragment from Chat Completions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCallDelta {
    pub index: usize,
    pub id: Option<String>,
    pub name: Option<String>,
    pub arguments: String,
}

/// One parsed Chat Completions chunk.
#[derive(Debug, Clone, Default)]
pub struct ChatChunk {
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCallDelta>,
    pub finish_reason: Option<String>,
    pub usage: Option<TokenUsage>,
    pub error: Option<String>,
}

/// Parse one `data:` payload from a Chat Completions stream.
pub fn parse_chat_chunk(data: &str) -> Result<ChatChunk, String> {
    let value: Value = serde_json::from_str(data)
        .map_err(|error| format!("invalid chat SSE JSON: {error}; body: {}", truncate(data)))?;

    if let Some(error) = value.get("error") {
        return Ok(ChatChunk {
            error: Some(
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("upstream error")
                    .to_string(),
            ),
            ..ChatChunk::default()
        });
    }

    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first());

    let content = choice
        .and_then(|choice| choice.get("delta"))
        .and_then(|delta| delta.get("content"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let mut tool_calls = Vec::new();
    if let Some(calls) = choice
        .and_then(|choice| choice.get("delta"))
        .and_then(|delta| delta.get("tool_calls"))
        .and_then(Value::as_array)
    {
        for (position, call) in calls.iter().enumerate() {
            let index = call
                .get("index")
                .and_then(Value::as_u64)
                .map(|value| value as usize)
                .unwrap_or(position);
            tool_calls.push(ToolCallDelta {
                index,
                id: call.get("id").and_then(Value::as_str).map(str::to_owned),
                name: call
                    .get("function")
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                arguments: call
                    .get("function")
                    .and_then(|function| function.get("arguments"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }

    let usage = value.get("usage").and_then(parse_usage);
    Ok(ChatChunk {
        content,
        tool_calls,
        finish_reason: choice
            .and_then(|choice| choice.get("finish_reason"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        usage,
        error: None,
    })
}

fn parse_usage(usage: &Value) -> Option<TokenUsage> {
    if usage.is_null() {
        return None;
    }
    Some(TokenUsage {
        input_tokens: usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        total_tokens: usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        reasoning_tokens: usage
            .get("completion_tokens_details")
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

/// A complete tool call assembled from stream fragments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Accumulate streamed fragments by index.
pub fn collect_tool_calls(fragments: &BTreeMap<usize, ToolCallDelta>) -> Vec<CollectedToolCall> {
    fragments
        .values()
        .filter(|fragment| fragment.name.is_some())
        .enumerate()
        .map(|(position, fragment)| CollectedToolCall {
            id: fragment
                .id
                .clone()
                .unwrap_or_else(|| format!("call_lab_{position}")),
            name: fragment.name.clone().unwrap_or_default(),
            arguments: if fragment.arguments.trim().is_empty() {
                "{}".to_string()
            } else {
                fragment.arguments.clone()
            },
        })
        .collect()
}

/// Emits OpenAI Responses SSE events for the Codex harness.
#[derive(Debug)]
pub struct ResponsesEmitter {
    response_id: String,
    message_id: String,
    text: String,
    message_started: bool,
    next_output_index: usize,
    custom_tools: HashSet<String>,
}

impl ResponsesEmitter {
    pub fn new(response_id: impl Into<String>, custom_tools: HashSet<String>) -> Self {
        Self {
            response_id: response_id.into(),
            message_id: "msg_lab_1".to_string(),
            text: String::new(),
            message_started: false,
            next_output_index: 0,
            custom_tools,
        }
    }

    pub fn start(&self) -> String {
        sse(&json!({
            "type": "response.created",
            "response": {"id": self.response_id, "status": "in_progress"},
        }))
    }

    pub fn text(&mut self, delta: &str) -> String {
        let mut out = String::new();
        if !self.message_started {
            self.message_started = true;
            self.next_output_index = 0;
            out.push_str(&sse(&json!({
                "type": "response.output_item.added",
                "output_index": 0,
                "item": {
                    "type": "message",
                    "id": self.message_id,
                    "role": "assistant",
                    "content": [],
                },
            })));
        }
        self.text.push_str(delta);
        out.push_str(&sse(&json!({
            "type": "response.output_text.delta",
            "item_id": self.message_id,
            "output_index": 0,
            "content_index": 0,
            "delta": delta,
        })));
        out
    }

    pub fn finish(
        &mut self,
        calls: &[CollectedToolCall],
        finish_reason: Option<&str>,
        usage: Option<TokenUsage>,
    ) -> String {
        let mut out = String::new();
        let mut output_index = 0;

        if self.message_started {
            out.push_str(&sse(&json!({
                "type": "response.output_item.done",
                "output_index": output_index,
                "item": {
                    "type": "message",
                    "id": self.message_id,
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": self.text}],
                },
            })));
            output_index += 1;
        }
        self.next_output_index = output_index;

        for (position, call) in calls.iter().enumerate() {
            let item = if self.custom_tools.contains(&call.name) {
                json!({
                    "type": "custom_tool_call",
                    "id": format!("ctc_lab_{}", position + 1),
                    "call_id": call.id,
                    "name": call.name,
                    "input": custom_input(&call.arguments),
                    "status": "completed",
                })
            } else {
                json!({
                    "type": "function_call",
                    "id": format!("fc_lab_{}", position + 1),
                    "call_id": call.id,
                    "name": call.name,
                    "arguments": call.arguments,
                    "status": "completed",
                })
            };
            out.push_str(&sse(&json!({
                "type": "response.output_item.done",
                "output_index": self.next_output_index,
                "item": item,
            })));
            self.next_output_index += 1;
        }

        let usage = usage.unwrap_or_default();
        out.push_str(&sse(&json!({
            "type": "response.completed",
            "response": {
                "id": self.response_id,
                "status": "completed",
                "end_turn": calls.is_empty(),
                "usage": {
                    "input_tokens": usage.input_tokens,
                    "input_tokens_details": {"cached_tokens": 0},
                    "output_tokens": usage.output_tokens,
                    "output_tokens_details": {"reasoning_tokens": usage.reasoning_tokens},
                    "total_tokens": usage.total_tokens,
                },
            },
        })));
        let _ = finish_reason;
        out.push_str("data: [DONE]\n\n");
        out
    }
}

/// Emits Anthropic Messages SSE events for the Claude Code harness.
#[derive(Debug)]
pub struct AnthropicEmitter {
    message_id: String,
    model: String,
    text: String,
    text_started: bool,
    next_index: usize,
}

impl AnthropicEmitter {
    pub fn new(message_id: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            message_id: message_id.into(),
            model: model.into(),
            text: String::new(),
            text_started: false,
            next_index: 0,
        }
    }

    pub fn start(&self) -> String {
        sse_named(
            "message_start",
            &json!({
                "type": "message_start",
                "message": {
                    "id": self.message_id,
                    "type": "message",
                    "role": "assistant",
                    "model": self.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": {"input_tokens": 0, "output_tokens": 0},
                },
            }),
        )
    }

    pub fn text(&mut self, delta: &str) -> String {
        let mut out = String::new();
        if !self.text_started {
            self.text_started = true;
            self.next_index = 1;
            out.push_str(&sse_named(
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "text", "text": ""},
                }),
            ));
        }
        self.text.push_str(delta);
        out.push_str(&sse_named(
            "content_block_delta",
            &json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": {"type": "text_delta", "text": delta},
            }),
        ));
        out
    }

    pub fn finish(
        &mut self,
        calls: &[CollectedToolCall],
        finish_reason: Option<&str>,
        usage: Option<TokenUsage>,
    ) -> String {
        let mut out = String::new();
        if self.text_started {
            out.push_str(&sse_named(
                "content_block_stop",
                &json!({
                    "type": "content_block_stop",
                    "index": 0,
                }),
            ));
        }

        for call in calls {
            let index = self.next_index;
            self.next_index += 1;
            out.push_str(&sse_named(
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": index,
                    "content_block": {
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": {},
                    },
                }),
            ));
            out.push_str(&sse_named(
                "content_block_delta",
                &json!({
                    "type": "content_block_delta",
                    "index": index,
                    "delta": {"type": "input_json_delta", "partial_json": call.arguments},
                }),
            ));
            out.push_str(&sse_named(
                "content_block_stop",
                &json!({
                    "type": "content_block_stop",
                    "index": index,
                }),
            ));
        }

        let stop_reason = if !calls.is_empty() {
            "tool_use"
        } else {
            match finish_reason {
                Some("length") => "max_tokens",
                Some("content_filter") => "refusal",
                _ => "end_turn",
            }
        };
        let usage = usage.unwrap_or_default();
        out.push_str(&sse_named(
            "message_delta",
            &json!({
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                "usage": {
                    "input_tokens": usage.input_tokens,
                    "output_tokens": usage.output_tokens,
                },
            }),
        ));
        out.push_str(&sse_named("message_stop", &json!({"type": "message_stop"})));
        out
    }
}

fn custom_input(arguments: &str) -> String {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|value| {
            value
                .get("input")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| arguments.to_string())
}

fn sse(value: &Value) -> String {
    format!("data: {value}\n\n")
}

/// Anthropic's SSE framing requires the `event:` line as well as `data:`.
fn sse_named(kind: &str, value: &Value) -> String {
    format!("event: {kind}\ndata: {value}\n\n")
}

fn required_str<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field `{field}`"))
}

fn responses_content(content: Option<&Value>) -> String {
    text_of(content)
}

/// Flatten a protocol content value to text.
fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items.iter().map(piece_text).collect::<Vec<_>>().join("\n"),
        Some(Value::Object(map)) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                text.to_string()
            } else if let Some(content) = map.get("content") {
                text_of(Some(content))
            } else if let Some(output) = map.get("output") {
                text_of(Some(output))
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn piece_text(piece: &Value) -> String {
    match piece {
        Value::String(text) => text.clone(),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                text.to_string()
            } else if map.get("type").and_then(Value::as_str) == Some("image") {
                "[image]".to_string()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn truncate(text: &str) -> String {
    text.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responses_text_and_tool_call_become_chat() {
        let body = json!({
            "model": "nvidia/nemotron-3.5-lightning-30b-a3b",
            "input": [
                {"type": "message", "role": "system", "content": [{"type": "input_text", "text": "be brief"}]},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "create a file"}]},
                {"type": "function_call", "call_id": "call_1", "name": "exec_command", "arguments": "{\"cmd\":\"echo hi\"}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "hi"}
            ],
            "tools": [
                {"type": "function", "name": "exec_command", "description": "run", "parameters": {"type": "object"}},
                {"type": "custom", "name": "apply_patch", "description": "patch"}
            ],
            "tool_choice": "auto",
        });
        let translated = responses_to_chat(&body).expect("translation");
        assert_eq!(translated.request.messages.len(), 4);
        assert_eq!(
            translated.request.messages[0],
            json!({"role": "system", "content": "be brief"})
        );
        assert_eq!(
            translated.request.messages[2]["tool_calls"][0]["function"]["name"],
            "exec_command"
        );
        assert_eq!(
            translated.request.messages[3],
            json!({"role": "tool", "tool_call_id": "call_1", "content": "hi"})
        );
        assert_eq!(translated.summary.custom_tools, vec!["apply_patch"]);
        let tools = translated.request.tools.expect("tools");
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1]["function"]["parameters"]["required"][0], "input");
    }

    #[test]
    fn responses_custom_call_is_wrapped_and_kept_marked() {
        let body = json!({
            "model": "m",
            "input": [
                {"type": "custom_tool_call", "call_id": "c1", "name": "apply_patch", "input": "*** Begin Patch"},
                {"type": "custom_tool_call_output", "call_id": "c1", "output": "ok"}
            ],
        });
        let translated = responses_to_chat(&body).expect("translation");
        let arguments = translated.request.messages[0]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .expect("arguments");
        assert_eq!(arguments, "{\"input\":\"*** Begin Patch\"}");
        assert_eq!(translated.request.messages[1]["role"], "tool");
    }

    #[test]
    fn unknown_responses_item_fails_closed() {
        let body = json!({
            "model": "m",
            "input": [{"type": "computer_call_output", "call_id": "x"}],
        });
        let error = responses_to_chat(&body).expect_err("must fail");
        assert!(error.contains("refusing to drop"));
    }

    #[test]
    fn anthropic_tool_use_and_result_become_chat() {
        let body = json!({
            "model": "m",
            "system": [{"type": "text", "text": "be brief"}],
            "max_tokens": 256,
            "messages": [
                {"role": "user", "content": "create a file"},
                {"role": "assistant", "content": [
                    {"type": "text", "text": "running"},
                    {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "echo hi"}}
                ]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "toolu_1", "content": "hi"}
                ]}
            ],
            "tools": [{"name": "Bash", "description": "run", "input_schema": {"type": "object"}}],
            "tool_choice": {"type": "auto"},
        });
        let translated = anthropic_to_chat(&body).expect("translation");
        assert_eq!(translated.request.messages.len(), 4);
        assert_eq!(translated.request.messages[2]["role"], "assistant");
        assert_eq!(
            translated.request.messages[2]["tool_calls"][0]["function"]["arguments"],
            "{\"command\":\"echo hi\"}"
        );
        assert_eq!(
            translated.request.messages[3],
            json!({"role": "tool", "tool_call_id": "toolu_1", "content": "hi"})
        );
        assert_eq!(translated.request.max_tokens, Some(256));
        assert_eq!(translated.request.tool_choice, Some(json!("auto")));
    }

    #[test]
    fn anthropic_images_fail_closed() {
        let body = json!({
            "model": "m",
            "messages": [{"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "data": "x"}}
            ]}],
        });
        let error = anthropic_to_chat(&body).expect_err("must fail");
        assert!(error.contains("image content"));
    }

    #[test]
    fn chat_chunk_carries_text_tools_and_usage() {
        let chunk = parse_chat_chunk(
            r#"{"choices":[{"delta":{"content":"hi","tool_calls":[{"index":0,"id":"call_1","function":{"name":"Bash","arguments":"{\"cmd\""}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14,"completion_tokens_details":{"reasoning_tokens":2}}}"#,
        )
        .expect("chunk");
        assert_eq!(chunk.content.as_deref(), Some("hi"));
        assert_eq!(chunk.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(chunk.tool_calls[0].name.as_deref(), Some("Bash"));
        assert_eq!(
            chunk.usage,
            Some(TokenUsage {
                input_tokens: 10,
                output_tokens: 4,
                total_tokens: 14,
                reasoning_tokens: 2
            })
        );
    }

    #[test]
    fn responses_emitter_completes_with_tool_call_and_usage() {
        let mut emitter = ResponsesEmitter::new("resp_1", HashSet::new());
        let mut out = emitter.start();
        out.push_str(&emitter.text("working"));
        out.push_str(&emitter.finish(
            &[CollectedToolCall {
                id: "call_1".to_string(),
                name: "exec_command".to_string(),
                arguments: "{\"cmd\":\"echo hi\"}".to_string(),
            }],
            Some("tool_calls"),
            Some(TokenUsage {
                input_tokens: 10,
                output_tokens: 4,
                total_tokens: 14,
                reasoning_tokens: 0,
            }),
        ));
        assert!(out.contains("\"type\":\"response.output_text.delta\""));
        assert!(out.contains("\"type\":\"function_call\""));
        assert!(out.contains("\"type\":\"response.completed\""));
        assert!(out.contains("\"end_turn\":false"));
        assert!(out.contains("data: [DONE]"));
    }

    #[test]
    fn anthropic_emitter_uses_tool_use_stop_reason() {
        let mut emitter = AnthropicEmitter::new("msg_1", "model");
        let mut out = emitter.start();
        out.push_str(&emitter.text("working"));
        out.push_str(&emitter.finish(
            &[CollectedToolCall {
                id: "toolu_1".to_string(),
                name: "Bash".to_string(),
                arguments: "{\"command\":\"echo hi\"}".to_string(),
            }],
            None,
            None,
        ));
        assert!(out.contains("\"type\":\"message_start\""));
        assert!(out.contains("event: message_start"));
        assert!(out.contains("\"stop_reason\":\"tool_use\""));
        assert!(out.contains("\"type\":\"input_json_delta\""));
        assert!(out.contains("\"type\":\"message_stop\""));
    }
}
