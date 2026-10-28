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
}

/// Who produced one message in the conversation history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRole {
    System,
    User,
    Assistant,
}

impl TurnRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// One prior message a provider needs to answer the current prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnMessage {
    pub role: TurnRole,
    pub text: String,
}

impl TurnMessage {
    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: TurnRole::System,
            text: text.into(),
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: TurnRole::User,
            text: text.into(),
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: TurnRole::Assistant,
            text: text.into(),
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
    /// The item finished with its final text.
    ItemCompleted { item_id: String, text: String },
}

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
}
