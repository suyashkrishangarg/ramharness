//! Mapping from Codex's wire-agnostic prompt to the Chat Completions dialect.
//!
//! The Responses API accepts Codex's internal [`ResponseItem`] list almost
//! verbatim. Chat Completions does not: it has a flat `messages` array where
//! assistant text and tool calls share one message, tool results are separate
//! `role: "tool"` entries, and the system prompt is hoisted out of the input.
//!
//! This module owns that translation so the rest of the turn loop stays
//! wire-agnostic and sees the same [`crate::ResponseEvent`] stream either way.

use crate::client_common::Prompt;
use codex_api::ChatCompletionsRequest;
use codex_api::ChatContent;
use codex_api::ChatContentPart;
use codex_api::ChatFunctionDefinition;
use codex_api::ChatImageUrl;
use codex_api::ChatMessage;
use codex_api::ChatStreamOptions;
use codex_api::ChatTool;
use codex_api::ChatToolCall;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ImageReference;
use codex_protocol::models::ResponseItem;
use codex_tools::ToolSpec;
use serde_json::json;
use std::collections::HashSet;
use tracing::debug;
use tracing::warn;

/// A Chat Completions request plus the local metadata needed to read it back.
pub(crate) struct ChatRequest {
    pub request: ChatCompletionsRequest,
    /// Tools advertised as single-`input` functions; their calls become
    /// [`ResponseItem::CustomToolCall`] on the way back.
    pub freeform_tools: HashSet<String>,
}

/// Builds a Chat Completions request for one model turn.
pub(crate) fn build_chat_completions_request(prompt: &Prompt, model_slug: &str) -> ChatRequest {
    let (tools, freeform_tools) = convert_tools(&prompt.tools);
    let has_tools = tools.is_some();

    ChatRequest {
        request: ChatCompletionsRequest {
            model: model_slug.to_string(),
            messages: convert_messages(prompt),
            stream: true,
            stream_options: Some(ChatStreamOptions {
                include_usage: true,
            }),
            tools,
            tool_choice: has_tools.then(|| "auto".to_string()),
            parallel_tool_calls: has_tools.then_some(prompt.parallel_tool_calls),
            response_format: None,
        },
        freeform_tools,
    }
}

/// Converts prompt items into Chat Completions messages.
pub(crate) fn convert_messages(prompt: &Prompt) -> Vec<ChatMessage> {
    let mut messages = Vec::new();
    if !prompt.base_instructions.text.is_empty() {
        messages.push(ChatMessage::system(prompt.base_instructions.text.clone()));
    }

    // Chat requires tool calls to be attached to the assistant message that
    // introduced them, so assistant text and calls are buffered together and
    // flushed when the next non-assistant item appears.
    let mut assistant: Option<ChatMessage> = None;

    for item in &prompt.input {
        match item {
            ResponseItem::Message { role, content, .. } => match role.as_str() {
                "assistant" => {
                    let text = content_text(content);
                    if text.is_empty() {
                        continue;
                    }
                    let message = assistant.get_or_insert_with(empty_assistant_message);
                    append_assistant_text(message, &text);
                }
                "system" | "developer" => {
                    flush_assistant(&mut messages, &mut assistant);
                    let text = content_text(content);
                    if !text.is_empty() {
                        messages.push(ChatMessage::system(text));
                    }
                }
                "user" => {
                    flush_assistant(&mut messages, &mut assistant);
                    push_user_message(&mut messages, content);
                }
                other => {
                    debug!(role = other, "skipping unsupported chat message role");
                }
            },
            ResponseItem::FunctionCall {
                name,
                namespace,
                arguments,
                call_id,
                ..
            } => {
                if namespace.is_some() {
                    debug!(
                        namespace = namespace.as_deref(),
                        "chat completions does not carry tool namespaces"
                    );
                }
                let message = assistant.get_or_insert_with(empty_assistant_message);
                message
                    .tool_calls
                    .get_or_insert_with(Vec::new)
                    .push(ChatToolCall::function(call_id, name, arguments));
            }
            ResponseItem::CustomToolCall {
                call_id,
                name,
                input,
                ..
            } => {
                // Freeform tools are advertised with a single `input` string.
                let arguments = json!({ "input": input }).to_string();
                let message = assistant.get_or_insert_with(empty_assistant_message);
                message
                    .tool_calls
                    .get_or_insert_with(Vec::new)
                    .push(ChatToolCall::function(call_id, name, arguments));
            }
            ResponseItem::FunctionCallOutput {
                call_id, output, ..
            } => {
                let Some(call_id) = call_id.clone() else {
                    debug!("skipping function call output without a call id");
                    continue;
                };
                flush_assistant(&mut messages, &mut assistant);
                let content = output.body.to_text().unwrap_or_default();
                messages.push(ChatMessage::tool_result(call_id, content));
            }
            ResponseItem::CustomToolCallOutput {
                call_id, output, ..
            } => {
                flush_assistant(&mut messages, &mut assistant);
                let content = output.body.to_text().unwrap_or_default();
                messages.push(ChatMessage::tool_result(call_id.clone(), content));
            }
            ResponseItem::Reasoning { .. }
            | ResponseItem::LocalShellCall { .. }
            | ResponseItem::ToolSearchCall { .. }
            | ResponseItem::WebSearchCall { .. }
            | ResponseItem::ImageGenerationCall { .. }
            | ResponseItem::Compaction { .. }
            | ResponseItem::ContextCompaction { .. }
            | ResponseItem::CompactionTrigger {}
            | ResponseItem::ConfigurationUpdate { .. }
            | ResponseItem::AdditionalTools { .. }
            | ResponseItem::ToolSearchOutput { .. }
            | ResponseItem::AgentMessage { .. }
            | ResponseItem::Other => {
                debug!("skipping response item that chat completions cannot express");
            }
        }
    }

    flush_assistant(&mut messages, &mut assistant);
    messages
}

fn empty_assistant_message() -> ChatMessage {
    ChatMessage {
        role: "assistant".to_string(),
        content: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
    }
}

fn append_assistant_text(message: &mut ChatMessage, text: &str) {
    match message.content.as_mut() {
        Some(ChatContent::Text(existing)) => {
            if !existing.is_empty() {
                existing.push('\n');
            }
            existing.push_str(text);
        }
        Some(ChatContent::Parts(parts)) => parts.push(ChatContentPart::Text {
            text: text.to_string(),
        }),
        None => {
            message.content = Some(ChatContent::Text(text.to_string()));
        }
    }
}

fn flush_assistant(messages: &mut Vec<ChatMessage>, assistant: &mut Option<ChatMessage>) {
    let Some(message) = assistant.take() else {
        return;
    };
    // An assistant message with neither text nor calls carries no information.
    if message.content.is_none() && message.tool_calls.is_none() {
        return;
    }
    messages.push(message);
}

fn push_user_message(messages: &mut Vec<ChatMessage>, content: &[ContentItem]) {
    let mut parts = Vec::new();
    let mut has_image = false;
    let mut skipped_image = false;

    for item in content {
        match item {
            ContentItem::InputText { text } | ContentItem::OutputText { text, .. } => {
                parts.push(ChatContentPart::Text { text: text.clone() });
            }
            ContentItem::InputImage { image, .. } => match image {
                ImageReference::Inline { image_url } => {
                    has_image = true;
                    parts.push(ChatContentPart::ImageUrl {
                        image_url: ChatImageUrl {
                            url: image_url.clone(),
                        },
                    });
                }
                ImageReference::File { .. } => {
                    // `file_id` references are a Responses-only file store.
                    skipped_image = true;
                }
            },
            ContentItem::InputAudio { .. } => {
                debug!("skipping audio attachment on chat completions wire");
            }
        }
    }

    if skipped_image {
        warn!(
            "chat completions wire cannot reference uploaded image files; dropping them from this request"
        );
    }

    if !has_image {
        let text = parts
            .iter()
            .filter_map(|part| match part {
                ChatContentPart::Text { text } => Some(text.as_str()),
                ChatContentPart::ImageUrl { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            messages.push(ChatMessage::user(text));
        }
        return;
    }

    if !parts.is_empty() {
        messages.push(ChatMessage::with_parts("user", parts));
    }
}

fn content_text(content: &[ContentItem]) -> String {
    content
        .iter()
        .filter_map(|item| match item {
            ContentItem::InputText { text } | ContentItem::OutputText { text, .. } => {
                Some(text.as_str())
            }
            ContentItem::InputImage { .. } | ContentItem::InputAudio { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Converts Codex tool specs into Chat function tools.
///
/// Chat Completions has no equivalent for Codex namespaces, tool search or
/// hosted web search; those specs are skipped for this wire.
pub(crate) fn convert_tools(tools: &[ToolSpec]) -> (Option<Vec<ChatTool>>, HashSet<String>) {
    let mut converted = Vec::new();
    let mut freeform_tools = HashSet::new();

    for tool in tools {
        match tool {
            ToolSpec::Function(function) => {
                let parameters = serde_json::to_value(&function.parameters)
                    .unwrap_or_else(|_| json!({"type": "object", "properties": {}}));
                converted.push(ChatTool::function(ChatFunctionDefinition {
                    name: function.name.clone(),
                    description: function.description.clone(),
                    parameters,
                    strict: Some(function.strict),
                }));
            }
            ToolSpec::Freeform(function) => {
                freeform_tools.insert(function.name.clone());
                converted.push(ChatTool::function(ChatFunctionDefinition {
                    name: function.name.clone(),
                    description: format!(
                        "{}\n\nPass the raw tool input in the `input` field.",
                        function.description
                    ),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "input": {
                                "type": "string",
                                "description": "Raw tool input, passed through unchanged.",
                            }
                        },
                        "required": ["input"],
                        "additionalProperties": false,
                    }),
                    strict: Some(false),
                }));
            }
            ToolSpec::Namespace(_) | ToolSpec::ToolSearch { .. } | ToolSpec::WebSearch { .. } => {
                warn!(
                    tool = tool.name(),
                    "chat completions wire cannot express this tool; skipping it"
                );
            }
        }
    }

    let tools = if converted.is_empty() {
        None
    } else {
        Some(converted)
    };
    (tools, freeform_tools)
}

#[cfg(test)]
#[path = "chat_completions_tests.rs"]
mod tests;
