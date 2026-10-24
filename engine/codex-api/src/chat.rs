//! Wire types for the OpenAI-compatible Chat Completions API.
//!
//! Codex's primary wire protocol is the Responses API. Providers such as NIM
//! speak Chat Completions instead, so the fork keeps a parallel wire path that
//! produces the same [`crate::ResponseEvent`] stream. Keeping the wire types
//! here means the engine never needs a translating gateway in its request path.

use codex_protocol::protocol::TokenUsage;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// Request body for `POST /chat/completions` with `stream: true`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatCompletionsRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<ChatStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ChatTool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<Value>,
}

impl ChatCompletionsRequest {
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            stream: true,
            stream_options: Some(ChatStreamOptions {
                include_usage: true,
            }),
            tools: None,
            tool_choice: None,
            parallel_tool_calls: None,
            response_format: None,
        }
    }
}

/// Ask the server to finish the stream with a usage-only chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ChatStreamOptions {
    pub include_usage: bool,
}

/// One entry in the `messages` array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<ChatContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ChatToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self::text("system", content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::text("user", content)
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::text("assistant", content)
    }

    /// `role: "tool"` result for a previous `tool_calls` entry.
    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(ChatContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: Some(call_id.into()),
            name: None,
        }
    }

    pub fn with_parts(role: impl Into<String>, parts: Vec<ChatContentPart>) -> Self {
        Self {
            role: role.into(),
            content: Some(ChatContent::Parts(parts)),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(ChatContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }
}

/// Chat content is either a plain string or a list of typed parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChatContent {
    Text(String),
    Parts(Vec<ChatContentPart>),
}

impl ChatContent {
    pub fn into_text(self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text),
            Self::Parts(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ChatContentPart {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image_url")]
    ImageUrl { image_url: ChatImageUrl },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatImageUrl {
    pub url: String,
}

/// A function exposed to a Chat Completions model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatTool {
    #[serde(rename = "type")]
    pub r#type: String,
    pub function: ChatFunctionDefinition,
}

impl ChatTool {
    pub fn function(definition: ChatFunctionDefinition) -> Self {
        Self {
            r#type: "function".to_string(),
            function: definition,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatFunctionDefinition {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments object.
    pub parameters: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

/// An assistant tool call echoed back in history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub function: ChatFunctionCall,
}

impl ChatToolCall {
    pub fn function(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            r#type: "function".to_string(),
            function: ChatFunctionCall {
                name: name.into(),
                arguments: arguments.into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatFunctionCall {
    pub name: String,
    /// JSON encoded arguments, exactly as the model produced them.
    pub arguments: String,
}

/// Usage reported by the final Chat Completions chunk.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
pub struct ChatUsage {
    #[serde(default)]
    pub prompt_tokens: i64,
    #[serde(default)]
    pub completion_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub prompt_tokens_details: Option<ChatPromptTokensDetails>,
    #[serde(default)]
    pub completion_tokens_details: Option<ChatCompletionTokensDetails>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
pub struct ChatPromptTokensDetails {
    #[serde(default)]
    pub cached_tokens: i64,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
pub struct ChatCompletionTokensDetails {
    #[serde(default)]
    pub reasoning_tokens: i64,
}

impl From<ChatUsage> for TokenUsage {
    fn from(usage: ChatUsage) -> Self {
        // Some OpenAI-compatible servers omit `total_tokens`; report the sum
        // rather than a misleading zero.
        let total_tokens = if usage.total_tokens > 0 {
            usage.total_tokens
        } else {
            usage.prompt_tokens + usage.completion_tokens
        };
        Self {
            input_tokens: usage.prompt_tokens,
            cached_input_tokens: usage
                .prompt_tokens_details
                .map(|details| details.cached_tokens)
                .unwrap_or(0),
            cache_write_input_tokens: 0,
            output_tokens: usage.completion_tokens,
            reasoning_output_tokens: usage
                .completion_tokens_details
                .map(|details| details.reasoning_tokens)
                .unwrap_or(0),
            total_tokens,
            codex_rollout_budget_units: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn text_messages_serialize_content_as_a_string() {
        let message = ChatMessage::user("hello");
        let value = serde_json::to_value(message).expect("serialize message");

        assert_eq!(value, json!({"role": "user", "content": "hello"}));
    }

    #[test]
    fn tool_results_serialize_with_call_id_and_no_tool_calls() {
        let message = ChatMessage::tool_result("call_1", "42");
        let value = serde_json::to_value(message).expect("serialize message");

        assert_eq!(
            value,
            json!({"role": "tool", "content": "42", "tool_call_id": "call_1"})
        );
    }

    #[test]
    fn image_parts_serialize_as_content_arrays() {
        let message = ChatMessage::with_parts(
            "user",
            vec![
                ChatContentPart::Text {
                    text: "describe".to_string(),
                },
                ChatContentPart::ImageUrl {
                    image_url: ChatImageUrl {
                        url: "data:image/png;base64,AAA".to_string(),
                    },
                },
            ],
        );
        let value = serde_json::to_value(message).expect("serialize message");

        assert_eq!(
            value,
            json!({
                "role": "user",
                "content": [
                    {"type": "text", "text": "describe"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAA"}},
                ],
            })
        );
    }

    #[test]
    fn chat_usage_maps_to_token_usage() {
        let usage = ChatUsage {
            prompt_tokens: 12,
            completion_tokens: 7,
            total_tokens: 19,
            prompt_tokens_details: Some(ChatPromptTokensDetails { cached_tokens: 4 }),
            completion_tokens_details: Some(ChatCompletionTokensDetails {
                reasoning_tokens: 3,
            }),
        };

        assert_eq!(
            TokenUsage::from(usage),
            TokenUsage {
                input_tokens: 12,
                cached_input_tokens: 4,
                cache_write_input_tokens: 0,
                output_tokens: 7,
                reasoning_output_tokens: 3,
                total_tokens: 19,
                codex_rollout_budget_units: None,
            }
        );
    }

    #[test]
    fn chat_usage_derives_total_when_the_server_omits_it() {
        let usage = ChatUsage {
            prompt_tokens: 5,
            completion_tokens: 6,
            total_tokens: 0,
            prompt_tokens_details: None,
            completion_tokens_details: None,
        };

        assert_eq!(TokenUsage::from(usage).total_tokens, 11);
    }

    #[test]
    fn request_omits_empty_optional_fields() {
        let request = ChatCompletionsRequest::new("nim", vec![ChatMessage::user("hi")]);
        let value = serde_json::to_value(&request).expect("serialize request");

        assert_eq!(
            value,
            json!({
                "model": "nim",
                "messages": [{"role": "user", "content": "hi"}],
                "stream": true,
                "stream_options": {"include_usage": true},
            })
        );
    }
}
