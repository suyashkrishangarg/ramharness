//! Errors surfaced by the session actor and its handle.

/// Failure of a session command, a turn or the event fan-out.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("event log error: {0}")]
    EventLog(#[from] ram_events::EventLogError),
    #[error("session {0:?} is already open in this process")]
    SessionAlreadyOpen(String),
    #[error("session {0:?} is closed")]
    SessionClosed(String),
    #[error("a turn is already running; wait for it to finish or cancel it")]
    TurnBusy,
    #[error("the session command queue is full")]
    QueueFull,
    #[error("session budget exhausted: {0}")]
    BudgetExhausted(&'static str),
    #[error("session history before seq {0} is no longer in memory; replay the session log")]
    HistoryUnavailable(u64),
    #[error("the session actor stopped unexpectedly")]
    ActorStopped,
    #[error("turn was cancelled")]
    Cancelled,
    #[error("provider error: {0}")]
    Provider(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}
