//! Session actor and turn loop.
//!
//! C1.3 turns one prompt into a replayable, cancellable turn:
//!
//! - [`actor`]: one dedicated OS thread per session, a bounded command queue,
//!   exactly one writer to that session's [`ram_events::segment::SessionLog`],
//!   the turn state machine, a cancellation tree and budgets.
//! - [`bus`]: a broadcast fan-out with a bounded in-memory history, so a slow
//!   subscriber detects a lag and resyncs from the log-backed ring instead of
//!   silently losing events.
//! - [`provider`]: the provider seam (`TurnProvider`) the fake provider and the
//!   real NIM provider implement.
//! - [`turn_id`]: deterministic turn ids for golden sessions.
//!
//! The actor is deliberately not a global: a [`SessionHandle`] owns the only
//! channel to its session, and dropping it cancels the turn, drops provider
//! tasks and closes the log with an explicit `session.ended`.

pub mod actor;
pub mod bus;
pub mod error;
pub mod history;
pub mod provider;
pub mod turn_id;

pub use actor::Budget;
pub use actor::IdleWork;
pub use actor::SessionActor;
pub use actor::SessionConfig;
pub use actor::SessionHandle;
pub use actor::TurnHandle;
pub use actor::TurnStatus;
pub use actor::TurnSummary;
pub use bus::EventBus;
pub use bus::EventStream;
pub use error::CoreError;
pub use history::SHORT_OUTPUT;
pub use history::SessionHistory;
pub use history::TranscriptBuilder;
pub use history::apply_summary;
pub use history::cleared_stub;
pub use history::crash_notice;
pub use history::cut_input;
pub use history::history_from_log;
pub use history::is_cut_input;
pub use history::summary_notice;
pub use provider::ContextChange;
pub use provider::DurableAck;
pub use provider::ProviderFuture;
pub use provider::Thought;
pub use provider::TokenUsage;
pub use provider::ToolStatus;
pub use provider::TurnEvent;
pub use provider::TurnEventSender;
pub use provider::TurnMessage;
pub use provider::TurnOutcome;
pub use provider::TurnProvider;
pub use provider::TurnRequest;
pub use provider::TurnRole;
pub use provider::TurnToolCall;
pub use turn_id::SequentialTurnIds;
pub use turn_id::TurnIdSource;
pub use turn_id::UuidTurnIds;
