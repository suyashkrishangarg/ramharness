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

    /// Starts `spec` now with stdin left open for [`Prestarted::send`].
    /// `spec`'s timeout bounds how long the process may wait plus run.
    /// `None`: this backend cannot, and callers use [`Self::execute`].
    fn prestart(
        &self,
        _spec: &CommandSpec,
        _policy: &SandboxPolicy,
    ) -> Option<Result<Box<dyn Prestarted>, SandboxError>> {
        None
    }
}

/// A process started before its input is known: it waits on stdin.
///
/// Starting a shell can cost more than the command it runs (Windows
/// PowerShell takes about 570 ms inside MXC). A caller that knows the next
/// command will need the same shell can start it ahead and hand it the script
/// when the call comes. The process sees no difference: it reads its input
/// from stdin either way.
pub trait Prestarted: Send {
    /// Writes `input` to stdin and closes it. An error means the process
    /// received no complete input, so a caller can safely start another.
    fn send(&mut self, input: &[u8]) -> std::io::Result<()>;

    /// Takes stdin, to be written to while the process runs. Use this or
    /// [`Self::send`], not both.
    fn take_input(&mut self) -> Option<Box<dyn std::io::Write + Send>>;

    /// Waits for exit like [`SandboxBackend::execute_cancellable`]. `timeout`
    /// counts from this call, not from the start; the reported duration too.
    fn wait(
        self: Box<Self>,
        timeout: std::time::Duration,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError>;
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
