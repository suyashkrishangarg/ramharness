//! ramharness headless control plane.
//!
//! The server owns sessions, providers and the JSON-RPC method table. It is
//! deliberately fork-free: it depends only on `ram-*` crates, so the engine's
//! control surface can move independently of the vendored Codex workspace.
//!
//! A client speaks line-delimited JSON-RPC 2.0 over stdio or a Unix domain
//! socket:
//!
//! ```text
//! {"jsonrpc":"2.0","id":1,"method":"initialize"}
//! {"jsonrpc":"2.0","id":2,"method":"session/start","params":{"session_id":"demo"}}
//! {"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"session_id":"demo","prompt":"hi"}}
//! ```
//!
//! `session/prompt` writes one `event` notification per durable event before it
//! returns the terminal summary, so a script can stream output and still get a
//! single result object for the turn.
//!
//! [`transport`] implements stdio and Unix domain sockets, [`server::Server`]
//! implements the methods, and [`provider`] holds the echo and Chat Completions
//! providers.

pub mod approver;
pub mod browser;
pub mod doctor;
pub mod error;
pub mod hub;
pub mod params;
pub mod provider;
pub mod registry;
pub mod rewind;
pub mod routing_config;
pub mod schedule;
pub mod seams;
pub mod server;
pub mod session_worktree;
pub mod subagent;
pub mod team;
mod title;
pub mod transport;
pub mod web;
pub mod web_search;
pub mod worktree;

pub use error::ProviderError;
pub use error::ServerError;
pub use hub::BroadcastHub;
pub use provider::AgentOptions;
pub use provider::EchoProvider;
pub use provider::OpenAiCompatibleProvider;
pub use provider::ProviderSpec;
pub use provider::Routing;
pub use provider::SubagentHome;
pub use registry::Registry;
pub use routing_config::RoutingConfig;
pub use server::Notifier;
pub use server::NotifyFuture;
pub use server::NullNotifier;
pub use server::Server;
pub use server::ServerConfig;
