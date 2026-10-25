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
pub mod dispatch;
pub mod error;
pub mod glob;
pub mod grep;
pub mod list_dir;
pub mod path;
pub mod policy;
pub mod read;
pub mod reduce;
pub mod shell;
pub mod spec;

pub use dispatch::ToolCall;
pub use dispatch::ToolDispatcher;
pub use dispatch::ToolPlan;
pub use error::ToolErrorCode;
pub use error::ToolFailure;
pub use error::ToolMetadata;
pub use error::ToolResult;
pub use spec::ToolClass;
pub use spec::ToolSpec;
pub use spec::catalog;
