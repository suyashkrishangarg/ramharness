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
//!   ProcessContainer, Linux Bubblewrap or macOS Seatbelt) or `local`
//!   (unconfined, opt-in only).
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

#[cfg(windows)]
pub mod appcontainer;
pub mod backend;
pub mod cancel;
pub mod command;
pub mod denial;
pub mod door;
pub mod egress;
pub mod local;
pub mod mxc;
pub mod policy;
pub mod pool;
pub mod process;

#[cfg(windows)]
pub use appcontainer::AppContainerAcl;
#[cfg(windows)]
pub use appcontainer::AppContainerBackend;
#[cfg(windows)]
pub use appcontainer::AppContainerLimits;
#[cfg(windows)]
pub use appcontainer::AppContainerProfile;
#[cfg(windows)]
pub use appcontainer::JobObject;
pub use backend::Prestarted;
pub use backend::SandboxBackend;
pub use backend::SandboxError;
pub use cancel::CancelToken;
pub use command::CommandOutcome;
pub use command::CommandSpec;
pub use command::Denial;
pub use command::ExitOutcome;
pub use command::SandboxViolation;
pub use command::posix_command_line;
pub use command::windows_command_line;
pub use denial::DenialExplanation;
pub use denial::explain_denial;
pub use egress::EgressDiagnostics;
pub use egress::EgressError;
pub use egress::EgressPolicy;
pub use egress::EgressProxy;
pub use egress::HostPort;
pub use egress::Resolver;
pub use egress::SystemResolver;
pub use egress::is_private_ip;
pub use egress::parse_authority;
pub use local::LocalBackend;
pub use mxc::MxcBackend;
pub use mxc::MxcContainment;
pub use mxc::MxcProbe;
pub use mxc::MxcRun;
pub use mxc::null_device_open_to_sandbox;
pub use policy::NetworkMode;
pub use policy::SandboxPolicy;
pub use policy::SandboxPolicyError;
#[cfg(windows)]
pub use policy::host_system_root;
pub use policy::required_windows_environment;
pub use pool::BlockingPool;
pub use pool::PoolError;
pub use process::ProcessGuard;
pub use process::ProcessIdentity;
pub use process::ReapOutcome;
pub use process::process_alive;
pub use process::reap;
