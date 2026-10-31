//! Exact argv, outcomes and Windows command-line rendering.

use std::path::PathBuf;
use std::time::Duration;

/// One process to run inside a sandbox.
///
/// The argv is exact: element 0 is the program, the rest are arguments. The
/// sandbox never re-parses a shell string to build argv, and the caller never
/// passes a single string that the sandbox would have to split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    argv: Vec<String>,
    cwd: PathBuf,
    timeout: Duration,
}

impl CommandSpec {
    /// Builds a command. `argv` must be non-empty.
    pub fn new(
        argv: impl IntoIterator<Item = String>,
        cwd: impl Into<PathBuf>,
        timeout: Duration,
    ) -> Result<Self, CommandSpecError> {
        let argv: Vec<String> = argv.into_iter().collect();
        if argv.is_empty() {
            return Err(CommandSpecError::EmptyArgv);
        }
        if argv[0].trim().is_empty() {
            return Err(CommandSpecError::EmptyProgram);
        }
        if argv.iter().any(|arg| arg.contains('\0')) {
            return Err(CommandSpecError::NulByte);
        }
        if timeout.is_zero() {
            return Err(CommandSpecError::ZeroTimeout);
        }
        Ok(Self {
            argv,
            cwd: cwd.into(),
            timeout,
        })
    }

    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn program(&self) -> &str {
        self.argv.first().map_or("", std::string::String::as_str)
    }

    pub fn args(&self) -> &[String] {
        self.argv.get(1..).unwrap_or_default()
    }

    pub fn cwd(&self) -> &std::path::Path {
        &self.cwd
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Why a [`CommandSpec`] could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CommandSpecError {
    #[error("a command needs at least a program")]
    EmptyArgv,
    #[error("the program name is empty")]
    EmptyProgram,
    #[error("an argument contains a NUL byte, which no operating system can pass to a process")]
    NulByte,
    #[error("a command needs a non-zero timeout")]
    ZeroTimeout,
}

/// How a sandboxed process finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitOutcome {
    /// The process exited on its own with this code.
    Exited(i32),
    /// The sandbox killed the process because its timeout elapsed.
    TimedOut,
    /// The sandbox killed the process for another reason, such as cancellation.
    Killed,
}

impl ExitOutcome {
    pub fn code(self) -> Option<i32> {
        match self {
            Self::Exited(code) => Some(code),
            Self::TimedOut | Self::Killed => None,
        }
    }

    pub fn is_success(self) -> bool {
        matches!(self, Self::Exited(0))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exited(_) => "exited",
            Self::TimedOut => "timed_out",
            Self::Killed => "killed",
        }
    }
}

/// One access the sandbox refused, in the shape clients receive.
///
/// Every violation names the refused `operation` and, when the backend could
/// attribute it, the `path`. Network denials have no path: the operation is
/// `network` and the reason names the destination.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SandboxViolation {
    /// `read`, `write`, `execute`, `enumerate`, `delete`, `network` or `other`.
    pub operation: String,
    /// Canonical path the process tried to touch, when one was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Human-readable reason from the sandbox.
    pub reason: String,
}

/// One access the sandbox refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denial {
    /// Canonical path the process tried to touch, when the sandbox reports one.
    pub path: Option<String>,
    /// `read`, `write`, `execute`, `enumerate`, `delete` or `other`.
    pub access: String,
    /// Human-readable reason from the sandbox.
    pub reason: String,
}

impl Denial {
    pub fn new(path: Option<String>, access: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path,
            access: access.into(),
            reason: reason.into(),
        }
    }

    /// The wire-facing form of this denial.
    ///
    /// `Denial` is the backend's record; `SandboxViolation` is what tools and
    /// clients see. Keeping the two names apart matters: a violation always
    /// carries the refused operation, and it is the shape the protocol
    /// promises, while a denial may be synthesized from a shell's stderr and
    /// lack a path.
    pub fn violation(&self) -> SandboxViolation {
        SandboxViolation {
            operation: self.access.clone(),
            path: self.path.clone(),
            reason: self.reason.clone(),
        }
    }
}

/// Everything one sandboxed run produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutcome {
    pub outcome: ExitOutcome,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub duration: Duration,
    /// Structured denials, when the backend was asked to record them.
    pub denials: Vec<Denial>,
    /// Non-fatal diagnostics from the backend, such as a cleanup warning.
    pub warnings: Vec<String>,
    /// Name of the backend that ran the command.
    pub backend: String,
}

impl CommandOutcome {
    /// The outcome of a call that was cancelled before it launched.
    pub fn cancelled(backend: impl Into<String>) -> Self {
        Self {
            outcome: ExitOutcome::Killed,
            stdout: Vec::new(),
            stderr: b"cancelled before launch".to_vec(),
            duration: Duration::ZERO,
            denials: Vec::new(),
            warnings: Vec::new(),
            backend: backend.into(),
        }
    }

    pub fn success(&self) -> bool {
        self.outcome.is_success()
    }

    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    /// The denials in the wire-facing shape.
    pub fn violations(&self) -> Vec<SandboxViolation> {
        self.denials.iter().map(Denial::violation).collect()
    }
}

/// Renders argv as a Windows command line that `CommandLineToArgvW` parses back
/// into the same argv.
///
/// This is the only place the engine turns argv into a string for Windows.
/// MXC's ProcessContainer backend hands the string to `CreateProcess`, so the
/// quoting rules have to be exact; a naive `join(" ")` loses arguments that
/// contain spaces, and a naive `quote` corrupts arguments that end in
/// backslashes.
pub fn windows_command_line(argv: &[String]) -> String {
    let mut line = String::new();
    for (index, arg) in argv.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        line.push_str(&quote_windows_arg(arg));
    }
    line
}

/// Renders argv as a POSIX shell command line for MXC's Bubblewrap and Seatbelt
/// backends.
///
/// Those backends run `sh -c <command>`, so each argv element must survive one
/// round of shell parsing as exactly itself. Single-quoting every element is
/// the only form with no metacharacter exceptions: spaces, `$`, backticks,
/// quotes, globs and newlines are all literal inside single quotes, and an
/// embedded single quote is written as `'\''`.
pub fn posix_command_line(argv: &[String]) -> String {
    let mut line = String::new();
    for (index, arg) in argv.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        line.push_str(&quote_posix_arg(arg));
    }
    line
}

fn quote_posix_arg(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('\'');
    for character in arg.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"', '\n', '\u{b}']) {
        return arg.to_string();
    }

    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for character in arg.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, then the quote is
                // escaped.
                for _ in 0..backslashes.saturating_mul(2).saturating_add(1) {
                    quoted.push('\\');
                }
                quoted.push('"');
                backslashes = 0;
            }
            other => {
                for _ in 0..backslashes {
                    quoted.push('\\');
                }
                quoted.push(other);
                backslashes = 0;
            }
        }
    }
    // Trailing backslashes are doubled so they do not escape the closing quote.
    for _ in 0..backslashes.saturating_mul(2) {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn plain_arguments_are_not_quoted() {
        assert_eq!(
            windows_command_line(&argv(&["cmd.exe", "/d", "/c", "echo"])),
            "cmd.exe /d /c echo"
        );
    }

    #[test]
    fn arguments_with_spaces_are_quoted() {
        assert_eq!(
            windows_command_line(&argv(&[
                "C:\\Program Files\\Git\\bin\\bash.exe",
                "-c",
                "echo a"
            ])),
            "\"C:\\Program Files\\Git\\bin\\bash.exe\" -c \"echo a\""
        );
    }

    #[test]
    fn embedded_quotes_are_escaped() {
        assert_eq!(
            windows_command_line(&argv(&["bash", "-c", "echo \"hi\""])),
            "bash -c \"echo \\\"hi\\\"\""
        );
    }

    #[test]
    fn trailing_backslashes_are_doubled_before_the_closing_quote() {
        assert_eq!(
            windows_command_line(&argv(&["x", "a b\\"])),
            "x \"a b\\\\\""
        );
    }

    #[test]
    fn empty_arguments_survive_round_tripping() {
        assert_eq!(windows_command_line(&argv(&["x", ""])), "x \"\"");
    }

    #[test]
    fn posix_arguments_are_single_quoted_and_literal() {
        assert_eq!(
            posix_command_line(&argv(&["/bin/sh", "-c", "echo $HOME `id` *"])),
            "'/bin/sh' '-c' 'echo $HOME `id` *'"
        );
        assert_eq!(posix_command_line(&argv(&["x", ""])), "'x' ''");
    }

    #[test]
    fn posix_embedded_single_quotes_are_escaped() {
        assert_eq!(
            posix_command_line(&argv(&["/bin/echo", "it's", "a'b"])),
            "'/bin/echo' 'it'\\''s' 'a'\\''b'"
        );
    }

    #[test]
    fn posix_newlines_stay_inside_one_argument() {
        assert_eq!(
            posix_command_line(&argv(&["/bin/echo", "a\nb"])),
            "'/bin/echo' 'a\nb'"
        );
    }

    #[test]
    fn nul_bytes_are_refused_before_any_backend_sees_them() {
        let nul = vec!["x".to_string(), "a\0b".to_string()];
        assert_eq!(
            CommandSpec::new(nul, std::env::temp_dir(), Duration::from_secs(1))
                .expect_err("nul byte"),
            CommandSpecError::NulByte
        );
    }

    #[test]
    fn command_spec_rejects_degenerate_input() {
        let cwd = std::env::temp_dir();
        assert_eq!(
            CommandSpec::new(Vec::new(), cwd.clone(), Duration::from_secs(1)).expect_err("empty"),
            CommandSpecError::EmptyArgv
        );
        assert_eq!(
            CommandSpec::new(argv(&["  "]), cwd.clone(), Duration::from_secs(1))
                .expect_err("blank program"),
            CommandSpecError::EmptyProgram
        );
        assert_eq!(
            CommandSpec::new(argv(&["x"]), cwd, Duration::ZERO).expect_err("zero timeout"),
            CommandSpecError::ZeroTimeout
        );
    }

    #[test]
    fn command_spec_splits_program_from_args() {
        let spec = CommandSpec::new(
            argv(&["cmd.exe", "/d", "/c", "echo hi"]),
            std::env::temp_dir(),
            Duration::from_secs(5),
        )
        .expect("spec");
        assert_eq!(spec.program(), "cmd.exe");
        assert_eq!(spec.args(), argv(&["/d", "/c", "echo hi"]).as_slice());
    }

    #[test]
    fn exit_outcomes_describe_themselves() {
        assert_eq!(ExitOutcome::Exited(0).as_str(), "exited");
        assert_eq!(ExitOutcome::Exited(0).code(), Some(0));
        assert!(ExitOutcome::Exited(0).is_success());
        assert!(!ExitOutcome::Exited(1).is_success());
        assert_eq!(ExitOutcome::TimedOut.code(), None);
        assert_eq!(ExitOutcome::Killed.as_str(), "killed");
    }
}
