//! Built-in tools and the dispatch pipeline.
//!
//! Every tool call goes through the same path:
//!
//! ```text
//! parse -> validate -> normalize -> classify -> policy
//!       -> [caller logs tool.started durably]
//!       -> execute -> reduce -> ToolResult
//! ```
//!
//! [`ToolDispatcher::prepare`] performs the first five stages and returns a
//! [`ToolPlan`]. [`ToolDispatcher::execute`] accepts only a plan, so the
//! pre-spawn durable barrier is structural: a caller cannot run a process
//! without first having a plan it could log.
//!
//! File tools are checked against the same [`ram_sandbox::SandboxPolicy`] that
//! confines shell commands. A path that `read` refuses is the same path MXC
//! refuses to a sandboxed process.

pub mod args;
pub mod bashisms;
pub mod chain;
pub mod definition;
pub mod dispatch;
pub mod document;
mod docx_edit;
pub mod edit;
pub mod error;
pub mod glob;
pub mod grep;
pub mod kept;
pub mod list_dir;
pub mod notebook;
pub mod patch;
pub mod path;
pub mod policy;
pub mod read;
pub mod readonly;
pub mod reduce;
pub mod scheduler;
pub mod shell;
pub mod spec;
mod standby;
pub mod syntax;
pub mod text;
pub mod write;

pub use dispatch::Resource;
pub use dispatch::ResourceAccess;
pub use dispatch::ToolAction;
pub use dispatch::ToolCall;
pub use dispatch::ToolDispatcher;
pub use dispatch::ToolPlan;
pub use edit::EditOutcome;
pub use edit::EditRequest;
pub use edit::MatchKind;
pub use error::ToolErrorCode;
pub use error::ToolFailure;
pub use error::ToolMetadata;
pub use error::ToolResult;
pub use patch::PatchOutcome;
pub use patch::PatchPlan;
pub use scheduler::Conflict;
pub use scheduler::PlanExecutor;
pub use scheduler::ScheduleOptions;
pub use scheduler::ScheduleOutcome;
pub use spec::ToolClass;
pub use spec::ToolSpec;
pub use spec::catalog;
