//! The backend seam every process launch goes through.

use crate::cancel::CancelToken;
use crate::command::CommandOutcome;
use crate::command::CommandSpec;
use crate::policy::SandboxPolicy;
use crate::policy::SandboxPolicyError;

/// One way to run a [`CommandSpec`] under a [`SandboxPolicy`].
///
/// Implementations must not widen the policy: they translate it to their own
/// dialect and refuse to run if they cannot enforce it.
pub trait SandboxBackend: Send + Sync + std::fmt::Debug {
    /// Stable backend name, recorded with every tool result.
    fn name(&self) -> &str;

    /// Whether this backend can run on the current host right now.
    fn available(&self) -> bool;

    /// Runs the command to completion and captures its output.
    fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError>;

    /// Runs the command, stopping it when `cancel` is set.
    ///
    /// The default cannot interrupt a backend that blocks inside a platform
    /// call; it refuses a call that has not started and otherwise runs
    /// normally. Backends that can wait on the child override this. The
    /// scheduler checks the token before every launch either way, so a
    /// cancelled batch never starts a new call.
    fn execute_cancellable(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        if cancel.is_cancelled() {
            return Ok(CommandOutcome::cancelled(self.name()));
        }
        self.execute(spec, policy)
    }
}

/// Why a backend could not run a command.
#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("sandbox policy is invalid: {0}")]
    Policy(#[from] SandboxPolicyError),
    #[error("sandbox backend `{backend}` is not available: {reason}")]
    Unavailable {
        backend: &'static str,
        reason: String,
    },
    #[error("sandbox backend `{backend}` refuses to run unconfined")]
    UnconfinedDisabled { backend: &'static str },
    #[error("sandbox backend `{backend}` failed: {message}")]
    Backend {
        backend: &'static str,
        message: String,
    },
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}
