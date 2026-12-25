//! The unconfined backend.
//!
//! `local` exists for hosts where no sandbox backend is available and for
//! tests that must observe the process directly. It is never a silent
//! fallback: [`crate::SandboxPolicy::allow_unconfined`] must be set, and the
//! policy is still validated, so a caller cannot reach this path by forgetting
//! to configure MXC.

use std::io::Read;
use std::io::Write;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use crate::backend::Prestarted;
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

    fn prestart(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Option<Result<Box<dyn Prestarted>, SandboxError>> {
        Some(
            Self::spawn(spec, policy, Stdio::piped()).map(|(mut child, guard)| {
                let stdin = child.stdin.take();
                Box::new(LocalPrestarted {
                    child: Some((child, guard)),
                    stdin,
                    started: Instant::now(),
                }) as Box<dyn Prestarted>
            }),
        )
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
        let (child, guard) = Self::spawn(spec, policy, Stdio::null())?;
        supervise(child, guard, started, started + spec.timeout(), cancel)
    }

    /// Validates the policy and starts the process inside a kill-on-close
    /// job, with stdout and stderr piped.
    fn spawn(
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        stdin: Stdio,
    ) -> Result<(Child, ProcessGuard), SandboxError> {
        policy.validate()?;
        if !policy.allow_unconfined {
            return Err(SandboxError::UnconfinedDisabled { backend: "local" });
        }
        let mut guard = ProcessGuard::new()?;
        let mut command = Command::new(spec.program());
        command
            .args(spec.args())
            .current_dir(spec.cwd())
            .env_clear()
            .envs(&policy.environment)
            .stdin(stdin)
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
        if let Err(err) = guard.attach(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err.into());
        }
        Ok((child, guard))
    }
}

/// Reads the child's output and waits for it, stopping its process tree at
/// `deadline` or on cancellation.
fn supervise(
    mut child: Child,
    guard: ProcessGuard,
    started: Instant,
    deadline: Instant,
    cancel: Option<&CancelToken>,
) -> Result<CommandOutcome, SandboxError> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let tap = cancel.filter(|token| token.has_tap()).cloned();
    #[cfg(unix)]
    let pipes = {
        use std::os::fd::AsFd as _;
        [
            stdout
                .as_ref()
                .map(|pipe| pipe.as_fd().try_clone_to_owned()),
            stderr
                .as_ref()
                .map(|pipe| pipe.as_fd().try_clone_to_owned()),
        ]
    };
    let stdout_reader = stdout.map(|stream| spawn_reader(stream, tap.clone()));
    let stderr_reader = stderr.map(|stream| spawn_reader(stream, tap.clone()));

    let status = loop {
        if cancel.is_some_and(CancelToken::is_left) {
            // A server that prints would end at its next line once nobody reads it.
            #[cfg(unix)]
            for pipe in pipes.into_iter().flatten().flatten() {
                let _ = std::os::unix::process::CommandExt::process_group(
                    Command::new("cat").stdin(pipe).stdout(Stdio::null()),
                    0,
                )
                .stderr(Stdio::null())
                .spawn();
            }
            guard.leave();
            return Ok(CommandOutcome {
                outcome: ExitOutcome::Killed,
                stdout: Vec::new(),
                stderr: Vec::new(),
                duration: started.elapsed(),
                denials: Vec::new(),
                warnings: Vec::new(),
                backend: "local".to_string(),
            });
        }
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
        WaitEnd::Exited(status) => ExitOutcome::Exited(exit_code(status)),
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

/// The exit code; a process ended by a signal gets 128 and its number, as in
/// a shell.
fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(-1)
}

/// An unconfined process waiting for its input on stdin.
struct LocalPrestarted {
    child: Option<(Child, ProcessGuard)>,
    stdin: Option<ChildStdin>,
    started: Instant,
}

impl Prestarted for LocalPrestarted {
    fn send(&mut self, input: &[u8]) -> std::io::Result<()> {
        let mut stdin = self
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("input was already sent"))?;
        self.started = Instant::now();
        stdin.write_all(input)?;
        stdin.flush()
    }

    fn take_input(&mut self) -> Option<Box<dyn Write + Send>> {
        self.stdin
            .take()
            .map(|stdin| Box::new(stdin) as Box<dyn Write + Send>)
    }

    fn wait(
        mut self: Box<Self>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        let (child, guard) = self.child.take().ok_or(SandboxError::Backend {
            backend: "local",
            message: "the process was already waited for".to_string(),
        })?;
        supervise(
            child,
            guard,
            self.started,
            self.started + timeout,
            Some(cancel),
        )
    }
}

impl Drop for LocalPrestarted {
    fn drop(&mut self) {
        if let Some((mut child, guard)) = self.child.take() {
            guard.kill();
            let _ = child.wait();
        }
    }
}

enum WaitEnd {
    Exited(std::process::ExitStatus),
    TimedOut,
    Cancelled,
}

fn spawn_reader(
    stream: impl Read + Send + 'static,
    tap: Option<CancelToken>,
) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
    std::thread::spawn(move || crate::cancel::read_to_end(stream, tap))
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
                std::env::vars().filter(|(key, _)| !key.starts_with('=')),
            );
        policy.allow_unconfined = true;
        policy
    }

    /// Echoes stdin to stdout.
    fn cat_spec(timeout: Duration) -> CommandSpec {
        if cfg!(windows) {
            spec("findstr.exe", &["^"], timeout)
        } else {
            spec("cat", &[], timeout)
        }
    }

    #[test]
    fn a_prestarted_process_runs_the_input_it_is_sent_later() {
        let backend = LocalBackend::new();
        let mut process = backend
            .prestart(&cat_spec(Duration::from_secs(20)), &unconfined_policy())
            .expect("local can prestart")
            .expect("prestart");
        // Margins wide enough for a loaded machine: counted from the start,
        // the duration would be at least the 1.5 s spent before the send.
        std::thread::sleep(Duration::from_millis(1500));
        process.send(b"sent later\n").expect("send");
        let outcome = process
            .wait(Duration::from_secs(20), &CancelToken::new())
            .expect("wait");
        assert!(outcome.success(), "{outcome:?}");
        assert!(outcome.stdout_lossy().contains("sent later"), "{outcome:?}");
        assert!(
            outcome.duration < Duration::from_millis(1500),
            "the duration counts from the send: {:?}",
            outcome.duration
        );
    }

    #[test]
    fn a_prestarted_process_times_out_from_the_send_not_the_start() {
        let backend = LocalBackend::new();
        let mut process = backend
            .prestart(&cat_spec(Duration::from_secs(20)), &unconfined_policy())
            .expect("local can prestart")
            .expect("prestart");
        // A wait longer than the call's timeout must not count against it.
        std::thread::sleep(Duration::from_millis(1500));
        process.send(b"quick\n").expect("send");
        let outcome = process
            .wait(Duration::from_millis(1000), &CancelToken::new())
            .expect("wait");
        assert_eq!(outcome.outcome, ExitOutcome::Exited(0), "{outcome:?}");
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
