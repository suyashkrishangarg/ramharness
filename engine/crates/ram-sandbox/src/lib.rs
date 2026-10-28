//! Sandbox policy, backends and command execution.
//!
//! This crate is the only way the engine starts an operating-system process.
//! It separates three things that are easy to conflate:
//!
//! - [`policy::SandboxPolicy`] — *what* a process may touch: writable roots,
//!   read-only roots, denied paths, network and a verbatim environment.
//! - [`command::CommandSpec`] — *what* to run: exact argv, working directory and
//!   timeout. No shell string is ever assembled here.
//! - [`backend::SandboxBackend`] — *how* it runs: `mxc` (Windows
//!   ProcessContainer) or `local` (unconfined, opt-in only).
//!
//! The separation is deliberate. A tool cannot ask for a shell string and hope
//! the backend quotes it; it builds argv, and [`command::windows_command_line`]
//! renders it with `CommandLineToArgvW` rules. A backend cannot invent its own
//! policy; it receives a validated [`policy::SandboxPolicy`].
//!
//! ```text
//! SandboxPolicy::validate
//!          |
//!          v
//! CommandSpec ---------------------> SandboxBackend::execute
//!                                          |
//!                                          v
//!                                   CommandOutcome { exit, stdout, stderr, denials }
//! ```
//!
//! Denials are first-class. MXC can record the exact access checks a process
//! was refused; [`denial::Denial`] carries them, and
//! [`denial::explain_denial`] turns one into a model-visible message with a
//! concrete remedy.

pub mod backend;
pub mod cancel;
pub mod command;
pub mod denial;
pub mod local;
#[cfg(windows)]
pub mod mxc;
pub mod policy;
pub mod process;

pub use backend::SandboxBackend;
pub use backend::SandboxError;
pub use cancel::CancelToken;
pub use command::CommandOutcome;
pub use command::CommandSpec;
pub use command::Denial;
pub use command::ExitOutcome;
pub use command::windows_command_line;
pub use denial::DenialExplanation;
pub use denial::explain_denial;
pub use local::LocalBackend;
#[cfg(windows)]
pub use mxc::MxcBackend;
pub use policy::NetworkMode;
pub use policy::SandboxPolicy;
pub use policy::SandboxPolicyError;
#[cfg(windows)]
pub use policy::host_system_root;
pub use policy::required_windows_environment;
pub use process::ProcessGuard;
pub use process::ProcessIdentity;
pub use process::ReapOutcome;
pub use process::process_alive;
pub use process::reap;
