//! The unconfined backend.
//!
//! `local` exists for hosts where no sandbox backend is available and for
//! tests that must observe the process directly. It is never a silent
//! fallback: [`crate::SandboxPolicy::allow_unconfined`] must be set, and the
//! policy is still validated, so a caller cannot reach this path by forgetting
//! to configure MXC.

use std::io::Read;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use crate::backend::SandboxBackend;
use crate::backend::SandboxError;
use crate::cancel::CancelToken;
use crate::command::CommandOutcome;
use crate::command::CommandSpec;
use crate::command::ExitOutcome;
use crate::policy::SandboxPolicy;
use crate::process::ProcessGuard;

/// Runs commands with no operating-system isolation.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalBackend;

impl LocalBackend {
    pub fn new() -> Self {
        Self
    }
}

impl SandboxBackend for LocalBackend {
    fn name(&self) -> &str {
        "local"
    }

    fn available(&self) -> bool {
        true
    }

    fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError> {
        Self::run(spec, policy, None)
    }

    fn execute_cancellable(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        Self::run(spec, policy, Some(cancel))
    }
}

impl LocalBackend {
    fn run(
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<CommandOutcome, SandboxError> {
        policy.validate()?;
        if !policy.allow_unconfined {
            return Err(SandboxError::UnconfinedDisabled { backend: "local" });
        }
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Ok(CommandOutcome::cancelled("local"));
        }

        let started = Instant::now();
        let mut guard = ProcessGuard::new()?;
        let mut command = Command::new(spec.program());
        command
            .args(spec.args())
            .current_dir(spec.cwd())
            .env_clear()
            .envs(&policy.environment)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: a headless engine must not flash a console for
            // every command it runs.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        guard.configure(&mut command);
        let mut child = command.spawn()?;
        let _identity = match guard.attach(&child) {
            Ok(identity) => identity,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err.into());
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let tap = cancel.filter(|token| token.has_tap()).cloned();
        let stdout_reader = stdout.map(|stream| spawn_reader(stream, tap.clone()));
        let stderr_reader = stderr.map(|stream| spawn_reader(stream, tap.clone()));

        let deadline = started + spec.timeout();
        let status = loop {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                guard.kill();
                let _ = child.wait();
                break WaitEnd::Cancelled;
            }
            match child.try_wait()? {
                Some(status) => break WaitEnd::Exited(status),
                None if Instant::now() >= deadline => {
                    guard.kill();
                    let _ = child.wait();
                    break WaitEnd::TimedOut;
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };

        // The direct child is done. Kill the rest of its tree before joining
        // the readers: a grandchild that inherited stdout/stderr would
        // otherwise keep the pipes open and stall this function forever.
        guard.kill();

        let outcome = match status {
            WaitEnd::Exited(status) => ExitOutcome::Exited(status.code().unwrap_or(-1)),
            WaitEnd::TimedOut => ExitOutcome::TimedOut,
            WaitEnd::Cancelled => ExitOutcome::Killed,
        };

        let stdout = join_reader(stdout_reader)?;
        let stderr = join_reader(stderr_reader)?;
        Ok(CommandOutcome {
            outcome,
            stdout,
            stderr,
            duration: started.elapsed(),
            denials: Vec::new(),
            warnings: Vec::new(),
            backend: "local".to_string(),
        })
    }
}

enum WaitEnd {
    Exited(std::process::ExitStatus),
    TimedOut,
    Cancelled,
}

/// Reads a stream to its end; with a tap, each chunk is also copied there as
/// it arrives, so a background job's output can be read while it runs.
fn spawn_reader(
    mut stream: impl Read + Send + 'static,
    tap: Option<CancelToken>,
) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let Some(tap) = tap else {
            stream.read_to_end(&mut buffer)?;
            return Ok(buffer);
        };
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(buffer),
                Ok(read) => {
                    buffer.extend_from_slice(&chunk[..read]);
                    tap.tap(&chunk[..read]);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    })
}

fn join_reader(
    handle: Option<std::thread::JoinHandle<std::io::Result<Vec<u8>>>>,
) -> Result<Vec<u8>, SandboxError> {
    let Some(handle) = handle else {
        return Ok(Vec::new());
    };
    match handle.join() {
        Ok(result) => result.map_err(SandboxError::Io),
        Err(_) => Err(SandboxError::Backend {
            backend: "local",
            message: "output reader thread panicked".to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    fn workspace() -> PathBuf {
        std::path::absolute(std::env::temp_dir())
            .expect("absolute temp dir")
            .join("ramharness-local-backend-test")
    }

    fn spec(program: &str, args: &[&str], timeout: Duration) -> CommandSpec {
        let mut argv = vec![program.to_string()];
        argv.extend(args.iter().map(|arg| (*arg).to_string()));
        CommandSpec::new(argv, std::env::temp_dir(), timeout).expect("command spec")
    }

    #[cfg(windows)]
    fn echo_spec(script: &str) -> CommandSpec {
        spec("cmd.exe", &["/d", "/c", script], Duration::from_secs(20))
    }

    #[cfg(unix)]
    fn echo_spec(script: &str) -> CommandSpec {
        spec("sh", &["-c", script], Duration::from_secs(20))
    }

    fn unconfined_policy() -> SandboxPolicy {
        let mut policy =
            // cmd.exe passes hidden per-drive entries such as `=C:`; they are not
            // valid policy keys, so a test launched from cmd must skip them.
            SandboxPolicy::new(workspace()).with_environment(
                std::env::vars()
                    .filter(|(key, _)| !key.starts_with('='))
                    .collect::<Vec<_>>(),
            );
        policy.allow_unconfined = true;
        policy
    }

    #[test]
    fn refuses_to_run_without_the_unconfined_opt_in() {
        let backend = LocalBackend::new();
        let policy = SandboxPolicy::new(workspace());
        let error = backend
            .execute(&echo_spec("echo hi"), &policy)
            .expect_err("unconfined must be opt-in");
        assert!(matches!(
            error,
            SandboxError::UnconfinedDisabled { backend: "local" }
        ));
    }

    #[cfg(windows)]
    #[test]
    fn runs_a_command_and_captures_both_streams() {
        let backend = LocalBackend::new();
        let outcome = backend
            .execute(&echo_spec("echo out & echo err 1>&2"), &unconfined_policy())
            .expect("run");
        assert!(outcome.success(), "stderr: {}", outcome.stderr_lossy());
        assert_eq!(outcome.stdout_lossy().trim(), "out");
        assert_eq!(outcome.stderr_lossy().trim(), "err");
        assert_eq!(outcome.backend, "local");
    }

    #[cfg(windows)]
    #[test]
    fn reports_a_timeout_as_an_outcome_not_an_error() {
        let backend = LocalBackend::new();
        let outcome = backend
            .execute(
                &spec(
                    "cmd.exe",
                    &["/d", "/c", "ping -n 10 127.0.0.1 >nul"],
                    Duration::from_millis(300),
                ),
                &unconfined_policy(),
            )
            .expect("run");
        assert_eq!(outcome.outcome, ExitOutcome::TimedOut);
        assert!(!outcome.success());
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_kills_a_running_process() {
        let backend = LocalBackend::new();
        let token = CancelToken::new();
        let cancel = token.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let started = Instant::now();
        let outcome = backend
            .execute_cancellable(
                &spec(
                    "cmd.exe",
                    &["/d", "/c", "ping -n 10 127.0.0.1 >nul"],
                    Duration::from_secs(20),
                ),
                &unconfined_policy(),
                &token,
            )
            .expect("run");
        canceller.join().expect("canceller");
        assert_eq!(outcome.outcome, ExitOutcome::Killed);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancellation waited for the command timeout"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_pre_cancelled_call_never_launches() {
        let backend = LocalBackend::new();
        let token = CancelToken::new();
        token.cancel();
        let outcome = backend
            .execute_cancellable(&echo_spec("echo hi"), &unconfined_policy(), &token)
            .expect("run");
        assert_eq!(outcome.outcome, ExitOutcome::Killed);
        assert!(outcome.stdout.is_empty());
        assert!(outcome.stderr_lossy().contains("cancelled"));
    }

    #[cfg(windows)]
    #[test]
    fn a_nonzero_exit_is_reported_without_an_error() {
        let backend = LocalBackend::new();
        let outcome = backend
            .execute(&echo_spec("exit /b 3"), &unconfined_policy())
            .expect("run");
        assert_eq!(outcome.outcome, ExitOutcome::Exited(3));
    }
}
