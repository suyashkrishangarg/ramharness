//! Tools served outside the dispatcher, such as MCP servers.
//!
//! The loop treats them like its own tools: policy (class `Mcp`), the
//! checkpoint before the first change, a durable `tool.started` before the
//! call, and a logged result. Implementations decide how to reach the tool.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub use ram_tools::ToolClass;

use serde_json::Value;

use crate::model::ToolSchema;

pub type ExternalSchemasFuture<'a> = Pin<Box<dyn Future<Output = Vec<ToolSchema>> + Send + 'a>>;
pub type ExternalCallFuture = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

/// What a call that may show pictures returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    /// Pictures, as `data:` URLs.
    pub images: Vec<String>,
}

pub type ExternalAnswerFuture = Pin<Box<dyn Future<Output = Result<Answer, String>> + Send>>;

/// A set of tools reached outside the dispatcher.
pub trait ExternalTools: Send + Sync {
    /// The tools on offer. Called at the start of each turn, so a source can
    /// connect lazily and report tools that appear later.
    fn schemas(&self) -> ExternalSchemasFuture<'_>;

    /// Whether `name` is one of these tools.
    fn handles(&self, name: &str) -> bool;

    /// Runs one call; `Err` is a failed call whose text the model reads.
    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture;

    /// [`Self::call`] with the pictures it returned.
    fn call_with_images(&self, name: &str, arguments: Value) -> ExternalAnswerFuture {
        let call = self.call(name, arguments);
        Box::pin(async move {
            let text = call.await?;
            Ok(Answer {
                text,
                images: Vec::new(),
            })
        })
    }

    /// What the system prompt says about these tools, once
    /// [`Self::schemas`] has answered.
    fn guidance(&self) -> Option<String> {
        None
    }

    /// The policy class of a call; `None` skips the policy and the
    /// checkpoint, for tools whose own calls are checked (subagents).
    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        Some(ToolClass::Mcp)
    }

    /// Whether nobody needs to be asked about this call: it changes nothing
    /// and reads only what is public. Rules and a managed policy still count.
    fn is_free(&self, _name: &str, _arguments: &Value) -> bool {
        false
    }

    /// The user said yes to this call, with the arguments they saw.
    fn approved(&self, _name: &str, _arguments: &Value) {}

    /// The arguments the policy, its rules and the user see: with what the
    /// call is about when the model's own do not say.
    fn seen_by_policy(&self, _name: &str, arguments: &Value) -> Value {
        arguments.clone()
    }

    /// How long one call may run.
    fn timeout(&self, _name: &str) -> Duration {
        Duration::from_secs(120)
    }

    /// Whether a call to `name` ends the turn after its step (it moves the
    /// session). Such a call runs alone: the step's other calls do not run.
    fn ends_turn(&self, _name: &str) -> bool {
        false
    }

    /// Expands a `/name arguments` prompt this source owns (an MCP prompt);
    /// `None` when `name` is not one of its own.
    fn expand_prompt(&self, _name: &str, _arguments: &str) -> Option<ExternalCallFuture> {
        None
    }
}
