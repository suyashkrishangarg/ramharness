//! Context v1: a cache-stable layout, a token ledger and safe compaction.
//!
//! The layout has seven segments in a fixed order. Segments 1–5 form the
//! **static prefix**, which must be byte-identical within a turn so a provider's
//! prompt cache keeps hitting:
//!
//! | # | Segment | Changes |
//! | --- | --- | --- |
//! | 1 | base system prompt and provider profile overlay | at a profile change |
//! | 2 | built-in tool specs, sorted by name | at a tool-set change |
//! | 3 | project memory and `AGENTS.md` chain | at a memory change |
//! | 4 | skills index, sorted | at a skills change |
//! | 5 | deferred tool index, sorted | at a deferral change |
//! | 6 | conversation history, append-only | every turn |
//! | 7 | volatile tail: date, cwd, plan, notices | every turn |
//!
//! Volatile data lives only in segment 7. A new tool never edits segment 2; it
//! is deferred to segment 5 until the next turn boundary.
//!
//! # The verbatim guarantee
//!
//! Raw conversation text is kept in a sliding buffer capped at **15% of the
//! usable context**. User messages and explicit constraints are not kept only
//! there: they are copied into the [`ConstraintLedger`], which indexes,
//! deduplicates and priority-orders them. Compaction may evict raw text, but it
//! never drops a user or critical constraint, even when the retained set is
//! larger than the budget.
//!
//! # Compaction ladder
//!
//! - **T0** is mechanical: evict thinking, deduplicate tool output, drop stale
//!   tool output.
//! - **T1** adds a [`SummaryV0`] of older history.
//! - **T2** is a hand-off: the summary, the user messages and the constraints.
//!
//! Every reduction produces one [`ContextReducedEvent`] naming the retained and
//! dropped constraint ids. [`ContextReducedEvent::record`] writes it durably to
//! the session log, so replay can reconstruct why the visible history is
//! shorter than the transcript.
//!
//! ```text
//! layout(1..5) -- sha256 --> prefix hash (stable within a turn)
//! history(6) + volatile(7) -- estimate --> token ledger
//! compact(T0..T2) -- one event per reduction --> context.reduced
//! ```

mod compact;
mod constraint;
mod error;
mod memory;
mod prompt;
mod segment;
mod summary;
mod token;

pub use compact::CompactionOutcome;
pub use compact::CompactionRequest;
pub use compact::ContextReducedEvent;
pub use compact::Reduction;
pub use compact::ReductionKind;
pub use compact::Tier;
pub use compact::compact;
pub use constraint::Constraint;
pub use constraint::ConstraintId;
pub use constraint::ConstraintLedger;
pub use constraint::ConstraintPriority;
pub use constraint::ConstraintSource;
pub use constraint::RawDrop;
pub use constraint::Retention;
pub use error::ContextError;
pub use memory::AGENTS_FILE;
pub use memory::MAX_MEMORY_BYTES;
pub use memory::MEMORY_FILE;
pub use memory::MemoryChain;
pub use memory::MemoryFile;
pub use memory::MemorySource;
pub use memory::MemoryStore;
pub use prompt::BASE_SYSTEM_PROMPT;
pub use prompt::ComposedPrompt;
pub use prompt::NIM_OVERLAY;
pub use prompt::PromptComposer;
pub use prompt::nim_overlay;
pub use segment::ContextLayout;
pub use segment::HistoryItem;
pub use segment::LayoutParts;
pub use segment::Role;
pub use segment::Segment;
pub use segment::SegmentId;
pub use segment::ToolSpec;
pub use summary::SUMMARY_SCHEMA;
pub use summary::SummaryV0;
pub use token::LedgerReport;
pub use token::TokenLedger;
pub use token::TokenUsage;
pub use token::VERBATIM_PERCENT;
pub use token::estimate_tokens;
