//! The provider seam a turn runs against.
//!
//! A provider owns the model call. The actor owns the log, the budgets and the
//! cancellation tree, and passes a [`CancellationToken`] the provider must
//! observe. Streaming output arrives as [`TurnEvent`]s on a bounded channel so
//! the actor can interleave log writes with model output.

use crate::error::CoreError;
use std::future::Future;
use std::pin::Pin;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Boxed provider future, so [`TurnProvider`] stays object-safe without an
/// `async-trait` dependency.
pub type ProviderFuture =
    Pin<Box<dyn Future<Output = Result<TurnOutcome, CoreError>> + Send + 'static>>;

/// Bounded channel the provider uses to stream turn events to the actor.
pub type TurnEventSender = mpsc::Sender<TurnEvent>;

/// One prompt submitted to a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRequest {
    pub turn_id: String,
    pub prompt: String,
    /// Conversation so far, oldest first, excluding the current prompt.
    ///
    /// A provider that keeps no state of its own (every provider, so far) uses
    /// this to answer a follow-up or a resumed session with the earlier turns
    /// in view. The actor owns it: it seeds the vector from
    /// [`crate::SessionConfig::history`] and appends each prompt and completed
    /// reply, so a resumed session sees exactly what the log recorded.
    pub history: Vec<TurnMessage>,
    /// Images sent with the prompt, as `data:` URLs (a picture pasted in
    /// chat). The provider logs them before the model sees them.
    pub images: Vec<String>,
}

/// Who produced one message in the conversation history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRole {
    System,
    User,
    Assistant,
    /// The result of one tool call, answering `tool_call_id`.
    Tool,
}

impl TurnRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

/// A tool call an assistant message made, as the model wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnToolCall {
    pub id: String,
    pub name: String,
    /// Raw JSON text of the arguments.
    pub arguments: String,
    /// Provider data to send back unchanged with this call, such as the
    /// `extra_content` Gemini uses for thought signatures. Gemini rejects a
    /// follow-up request that drops it (HTTP 400, 2026-12-16).
    pub extra: Option<serde_json::Value>,
}

/// A model's thinking, for the model itself to read in its next steps. A 120B
/// model that did not get it back worked the same problem out five times, in
/// 14,000 to 18,000 tokens each (2026-12-23). It stays for later turns too:
/// some providers refuse a conversation that lost it, and the start of the
/// next request stays the one their cache has (ADR 0068).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thought {
    pub text: String,
    /// The field the provider sent it in, which it is sent back in.
    pub field: &'static str,
    /// `provider:model`; no other model gets it.
    pub model: String,
}

/// One prior message a provider needs to answer the current prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnMessage {
    pub role: TurnRole,
    pub text: String,
    /// Calls made by an assistant message.
    pub tool_calls: Vec<TurnToolCall>,
    /// The call a tool message answers.
    pub tool_call_id: Option<String>,
    /// Images a user message carries, as `data:` URLs.
    pub images: Vec<String>,
    /// A user message the harness added (`context.note`), not a prompt.
    pub note: bool,
    /// What the model thought before this message.
    pub thought: Option<Thought>,
}

impl TurnMessage {
    fn plain(role: TurnRole, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            note: false,
            thought: None,
        }
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self::plain(TurnRole::System, text)
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::plain(TurnRole::User, text)
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self::plain(TurnRole::Assistant, text)
    }

    /// An assistant step that made tool calls.
    pub fn assistant_with_tools(text: impl Into<String>, tool_calls: Vec<TurnToolCall>) -> Self {
        Self {
            tool_calls,
            ..Self::plain(TurnRole::Assistant, text)
        }
    }

    /// The result of one tool call.
    pub fn tool(call_id: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            tool_call_id: Some(call_id.into()),
            ..Self::plain(TurnRole::Tool, output)
        }
    }
}

/// Streaming output of one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    /// A model-visible item started. Durable before any tool process spawns.
    ItemStarted { item_id: String, item_type: String },
    /// A chunk of item output. Rides the group-commit buffer.
    ItemDelta { item_id: String, delta: String },
    /// A chunk of the model's reasoning, shown while it thinks. It is not
    /// part of the conversation the model reads back.
    ReasoningDelta { item_id: String, delta: String },
    /// The model is writing a tool call: which tool, the file or command it
    /// names once that is known, and how much of it has arrived. For people to
    /// watch; the call itself comes later as `ToolStarted`.
    ToolInput {
        item_id: String,
        tool: String,
        target: Option<String>,
        bytes: u64,
    },
    /// The provider did not take the call, and it is tried again after a
    /// wait. `limited`: it asks to wait (too many requests); else it did not
    /// answer. For people to watch.
    ModelRetry {
        limited: bool,
        wait_secs: u64,
        attempt: u32,
        attempts: u32,
        reason: String,
    },
    /// The item finished with its final text.
    ItemCompleted { item_id: String, text: String },
    /// A tool call is about to run. The actor records `tool.started` with an
    /// fsync and only then fires `durable`; a provider must wait for it before
    /// it executes the call, so no side effect precedes its log record.
    ToolStarted {
        call_id: String,
        tool: String,
        arguments: serde_json::Value,
        durable: DurableAck,
    },
    /// A tool call finished, failed or was refused by policy.
    ToolFinished {
        call_id: String,
        tool: String,
        status: ToolStatus,
        output: String,
    },
    /// The loop reduced the context the model sees.
    ContextReduced(ContextChange),
    /// One model call inside a turn finished. A turn with tools makes several.
    /// The text and calls are logged so the conversation, tool steps included,
    /// can be rebuilt from the log alone.
    ModelCall {
        step: u32,
        /// `provider:model` that served the call, when routing chose it.
        model: Option<String>,
        usage: TokenUsage,
        cached_input_tokens: u64,
        text: String,
        tool_calls: Vec<TurnToolCall>,
        /// The thinking to send back with this step, if it is worth it.
        thought: Option<Thought>,
        /// Why the model stopped: `stop`, `tool_calls`, `length` (the output
        /// limit cut it short), `repetition` (a loop was stopped), or the
        /// provider's own word. `None` when the provider did not say.
        finish_reason: Option<String>,
        /// The reasoning effort and temperature asked for: those the provider
        /// took, and in `ignored` those it refused.
        settings: Option<serde_json::Value>,
    },
    /// The workspace was snapshotted before the turn's first change, so it
    /// can be rewound to this point.
    CheckpointCreated {
        checkpoint_id: u64,
        commit: String,
        files: usize,
        bytes: u64,
    },
    /// The permission policy decided a tool call: `allow`, `deny`,
    /// `approved` or `denied` (the last two after asking).
    PolicyDecided {
        call_id: String,
        tool: String,
        decision: String,
        reason: String,
    },
    /// The harness added text the model will read next, as a user message.
    /// `source` names what added it: a hook event, `jobs` or `view_image`.
    /// `images` are `data:` URLs sent with the text; the log keeps them (as
    /// blobs when large) so replay sends the same pictures.
    Note {
        source: String,
        message: String,
        images: Vec<String>,
    },
}

/// Why the loop changed what the model will see. Logged as
/// `context.reduced` so replay rebuilds the same conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextChange {
    /// Older tool outputs were replaced with a short stub.
    ToolOutputsCleared {
        call_ids: Vec<String>,
        /// Input tokens of the call that triggered the change.
        input_tokens: u64,
        window_tokens: u64,
    },
    /// Everything before the current prompt, and the current turn's steps
    /// before `keep_from_call`, became one summary. The prompt and the steps
    /// from the one holding `keep_from_call` on stay verbatim.
    Summarized {
        summary: String,
        /// The first tool call id of the first kept step; `None` keeps no
        /// steps.
        keep_from_call: Option<String>,
        /// Why: `threshold` or `overflow` (the provider rejected the call).
        trigger: String,
        input_tokens: u64,
        window_tokens: u64,
        /// Tokens the summarizing call used.
        usage: TokenUsage,
    },
}

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Completed,
    Failed,
    Denied,
}

/// One-shot signal the actor fires once an event is durable.
///
/// Equality ignores the channel: two acks are equal, so [`TurnEvent`] keeps
/// value semantics in tests.
#[derive(Clone, Default)]
pub struct DurableAck(std::sync::Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>);

impl DurableAck {
    /// A new ack and the receiver that resolves when the actor fires it.
    pub fn new() -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        (
            Self(std::sync::Arc::new(std::sync::Mutex::new(Some(sender)))),
            receiver,
        )
    }

    /// Fires the ack. Later calls do nothing.
    pub fn fire(&self) {
        let sender = match self.0.lock() {
            Ok(mut slot) => slot.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(sender) = sender {
            let _ = sender.send(());
        }
    }
}

impl std::fmt::Debug for DurableAck {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DurableAck")
    }
}

impl PartialEq for DurableAck {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for DurableAck {}

/// Tokens reported by one turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl TokenUsage {
    pub fn total(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub fn add(&mut self, other: Self) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
    }
}

/// Successful completion of one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcome {
    /// Final assistant message.
    pub message: String,
    /// Usage the provider reports for the turn.
    pub usage: TokenUsage,
}

/// One model provider bound to the turn loop.
///
/// The returned future must resolve when the turn finishes, and must observe
/// `cancel`: on cancellation it drops every task and process it started and
/// resolves with [`CoreError::Cancelled`] (or any error; the actor records the
/// turn as cancelled because the cancellation was requested).
pub trait TurnProvider: Send + Sync {
    /// Stable provider name, recorded in `session.started`.
    fn name(&self) -> &str;

    /// Runs one turn, streaming events and observing cancellation.
    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture;

    /// Runs once when the session ends (`SessionEnd` hooks), before
    /// `session.ended` is recorded. `reason` is `prompt_input_exit` for a
    /// clean close and `other` otherwise.
    fn session_ended(
        &self,
        _reason: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}
