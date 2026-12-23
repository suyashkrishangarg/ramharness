//! The model seam: one call to a model with messages and tools.

use std::future::Future;
use std::pin::Pin;

use ram_core::CoreError;
use ram_core::TokenUsage;
use ram_core::TurnEventSender;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

impl ChatRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

/// A tool call the model asked for. `arguments` is the raw JSON text the
/// model produced; the loop parses it so a malformed call can be reported
/// back to the model instead of failing the turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    /// Provider data to send back unchanged with this call, such as the
    /// `extra_content` Gemini uses for thought signatures. Gemini rejects a
    /// follow-up request that drops it (HTTP 400, 2026-12-16).
    pub extra: Option<serde_json::Value>,
}

/// One message in the conversation the loop sends to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
    /// Calls an assistant message made.
    pub tool_calls: Vec<ModelToolCall>,
    /// The call a tool message answers.
    pub tool_call_id: Option<String>,
    /// Images sent with a user message, as `data:` URLs.
    pub images: Vec<String>,
    /// A user message the harness added (a logged note), not a prompt.
    /// Compaction keeps the prompt, so it must tell them apart.
    pub note: bool,
    /// What the model thought before this message.
    pub thought: Option<Thought>,
}

/// A model's thinking, for the model itself to read in its next steps. A 120B
/// model that did not get it back worked the same problem out five times, in
/// 14,000 to 18,000 tokens each (2026-12-23). It stays in the turn: chat
/// templates leave out what came before the newest message anyway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thought {
    pub text: String,
    /// The field the provider sent it in, which it is sent back in.
    pub field: &'static str,
    /// `provider:model`; no other model gets it.
    pub model: String,
}

impl ChatMessage {
    fn plain(role: ChatRole, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            note: false,
            thought: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self::plain(ChatRole::System, content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::plain(ChatRole::User, content)
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ModelToolCall>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            images: Vec::new(),
            note: false,
            thought: None,
        }
    }

    pub fn tool(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.into()),
            images: Vec::new(),
            note: false,
            thought: None,
        }
    }
}

/// A tool the model may call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// One model call.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSchema>,
    /// Reasoning effort and temperature; unset sends neither.
    pub sampling: crate::sampling::Sampling,
}

/// What one model call produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelReply {
    pub text: String,
    /// Reasoning the provider streamed separately, when it does.
    pub reasoning: String,
    /// The field it came in; `None` when it cannot be sent back.
    pub reasoning_field: Option<&'static str>,
    pub tool_calls: Vec<ModelToolCall>,
    pub usage: TokenUsage,
    /// Input tokens served from the provider's prompt cache.
    pub cached_input_tokens: u64,
    pub finish_reason: Option<String>,
    /// `provider:model` that served the call, set by routing.
    pub model: Option<String>,
    /// The request's settings the provider accepted (ADR 0056).
    pub sampling: crate::sampling::Sampling,
}

/// Where a client streams visible text while a call runs.
#[derive(Debug, Clone)]
pub struct StreamTarget {
    pub events: TurnEventSender,
    /// Item id for the assistant text of this call.
    pub item_id: String,
}

pub type ModelFuture = Pin<Box<dyn Future<Output = Result<ModelReply, CoreError>> + Send>>;

/// One model endpoint.
///
/// A client streams `item.started` and `item.delta` for visible text to the
/// target and returns the whole reply. It must observe `cancel`.
pub trait ModelClient: Send + Sync {
    /// Stable provider name, recorded in the session log.
    fn name(&self) -> &str;

    /// Model id, when the client has one.
    fn model(&self) -> &str;

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture;
}
