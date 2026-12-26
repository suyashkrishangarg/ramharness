//! The ramharness agent loop.
//!
//! The loop is a provider behind [`ram_core::TurnProvider`], so the session
//! actor keeps owning the log, budgets and cancellation while the loop owns
//! the model conversation inside one turn:
//!
//! ```text
//! model call -> text and tool calls -> prepare (policy) -> tool.started (fsync)
//!            -> scheduler (parallel, conflict-aware) -> tool results -> model call ...
//! ```
//!
//! Three seams meet here: a [`model::ModelClient`] (any wire protocol), a
//! [`profile::Profile`] (prompt, tools, step budget, meter) and the
//! [`ram_tools::ToolDispatcher`] (policy and sandbox).

pub mod added_dirs;
pub mod agent_loop;
pub mod agents;
pub mod approval;
pub mod ask;
pub mod automemory;
mod awake;
mod claims;
pub mod commands;
pub mod compact;
pub mod computer;
pub mod deferred;
pub mod elicit;
pub mod external;
mod figures;
pub mod goal;
pub mod guard;
pub mod hooks;
pub mod image;
pub mod jobs;
pub mod keys;
pub mod lost;
pub mod lsp;
mod made;
pub mod mention;
pub mod mode;
pub mod model;
pub mod model_switch;
pub mod monitors;
mod nested;
pub mod openai;
pub mod output_style;
pub mod page;
pub mod patience;
pub mod permission_updates;
pub mod plan_exit;
pub mod plugins;
pub mod profile;
pub mod program;
mod project_tests;
pub mod prompt_shell;
mod repair;
pub mod responses;
pub mod route;
pub mod sampling;
pub mod schedule;
pub mod sight;
pub mod skills;
pub mod snapshot;
pub mod steer;
pub mod team;
pub mod todo;
pub mod turn_end;
pub mod variant;
pub mod watch;
mod written;

pub use agent_loop::AgentLoop;
pub use approval::Approver;
pub use model::ChatMessage;
pub use model::ChatRole;
pub use model::ModelClient;
pub use model::ModelReply;
pub use model::ModelRequest;
pub use model::ModelToolCall;
pub use model::ToolSchema;
pub use openai::OpenAiChatClient;
pub use profile::Profile;
pub use profile::ProfileKind;
pub use ram_tools::reduce::cap_bytes;
