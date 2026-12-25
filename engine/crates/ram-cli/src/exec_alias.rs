//! `ramharness exec`: one non-interactive turn, an alias of `run` with the
//! flag names Codex's `exec` used.
//!
//! Architecture.md requires one execution engine. `exec` runs its turn
//! through `ram-core`, like `run`. The fork's own exec loop (`--legacy`) was
//! kept for comparison until ADR 0051 took it out of the binary: it pulled in
//! the whole Codex engine and app server, about 600 of the CLI's 970 crates.
//! Its flags now say what to use instead, so a script that used them fails
//! with a clear message, never silently differently.

use super::RunArgs;
use super::run_turn;
use super::turn_outcome;
use clap::Args;
use clap::ValueEnum;
use std::io::IsTerminal;
use std::io::Read;
use std::path::PathBuf;

/// `--sandbox` values, the same names as the permission modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// The arguments of `ramharness exec`.
#[derive(Debug, Args)]
#[command(override_usage = "ramharness exec [OPTIONS] [PROMPT]")]
pub(crate) struct ExecCli {
    /// Initial instructions for the agent. If not provided as an argument (or
    /// if `-` is used), instructions are read from stdin. If stdin is piped and
    /// a prompt is also provided, stdin is appended as a `<stdin>` block.
    #[arg(value_name = "PROMPT", value_hint = clap::ValueHint::Other)]
    pub prompt: Option<String>,

    /// Print events to stdout as JSONL.
    #[arg(long = "json", alias = "experimental-json")]
    pub json: bool,

    /// Write the agent's last message to this file.
    #[arg(long = "output-last-message", short = 'o', value_name = "FILE")]
    pub last_message_file: Option<PathBuf>,

    /// Model to use.
    #[arg(long, short = 'm')]
    pub model: Option<String>,

    /// Use the local engine (raminfer).
    #[arg(long = "oss")]
    pub oss: bool,

    /// Local provider to use, such as raminfer or ollama.
    #[arg(long = "local-provider")]
    pub oss_provider: Option<String>,

    /// Permission mode for the turn.
    #[arg(long = "sandbox", short = 's', value_enum)]
    pub sandbox_mode: Option<SandboxMode>,

    /// Full access: no approvals, no sandbox boundary on the policy.
    #[arg(long = "dangerously-bypass-approvals-and-sandbox", alias = "yolo")]
    pub dangerously_bypass_approvals_and_sandbox: bool,

    /// Work in this folder.
    #[arg(long = "cd", short = 'C', value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Run in a new git worktree.
    #[arg(long = "worktree")]
    pub worktree: bool,

    /// Also let the agent read and write this folder. Repeatable.
    #[arg(long = "add-dir", value_name = "DIR", value_hint = clap::ValueHint::DirPath)]
    pub add_dir: Vec<PathBuf>,

    /// Keep no session: the log is written to a temporary folder and removed.
    #[arg(long = "ephemeral")]
    pub ephemeral: bool,

    /// Accepted for compatibility; ramharness runs outside git repositories too.
    #[arg(long = "skip-git-repo-check", hide = true)]
    pub skip_git_repo_check: bool,

    /// Provider for the turn (raminfer, nim, gemini, openrouter, ...).
    #[arg(long = "provider", value_name = "NAME")]
    pub provider: Option<String>,

    /// Agent profile.
    #[arg(long = "agent-profile", value_name = "PROFILE")]
    pub agent_profile: Option<String>,

    /// Context window in tokens.
    #[arg(long = "context-window", value_name = "TOKENS")]
    pub context_window: Option<u64>,

    /// Fallback route. Repeatable.
    #[arg(long = "fallback", value_name = "ROUTE")]
    pub fallback: Vec<String>,

    /// Route for summaries.
    #[arg(long = "summarizer", value_name = "ROUTE")]
    pub summarizer: Option<String>,

    /// Route to escalate to.
    #[arg(long = "escalate-to", value_name = "ROUTE")]
    pub escalate_to: Option<String>,

    /// Variant file.
    #[arg(long = "variant", value_name = "FILE")]
    pub variant: Option<PathBuf>,

    /// Routing file.
    #[arg(long = "routing", value_name = "FILE")]
    pub routing: Option<PathBuf>,

    /// Let sandboxed commands and web tools use the network.
    #[arg(long = "allow-network")]
    pub allow_network: bool,

    /// Removed: the fork's exec loop (ADR 0051).
    #[arg(long = "legacy", hide = true)]
    pub legacy: bool,

    /// Removed with the fork's exec loop (ADR 0051).
    #[arg(long = "image", short = 'i', hide = true, num_args = 1.., value_delimiter = ',')]
    pub images: Vec<PathBuf>,

    /// Removed with the fork's exec loop (ADR 0051).
    #[arg(long = "output-schema", hide = true)]
    pub output_schema: Option<PathBuf>,

    /// Removed with the fork's exec loop (ADR 0051).
    #[arg(long = "profile", short = 'p', hide = true)]
    pub config_profile: Option<String>,
}

/// Refuses the options only the removed exec loop had, naming what to use.
pub(crate) fn check(cli: &ExecCli) -> anyhow::Result<()> {
    // These were subcommands of the removed loop; a one-word prompt that is
    // exactly one of them is that old command, not a task.
    if let Some(word @ ("resume" | "fork" | "review")) = cli.prompt.as_deref() {
        anyhow::bail!(removed(&format!("exec {word}")));
    }
    let used = [
        (cli.legacy, "--legacy"),
        (!cli.images.is_empty(), "--image"),
        (cli.output_schema.is_some(), "--output-schema"),
        (cli.config_profile.is_some(), "--profile"),
    ]
    .into_iter()
    .find_map(|(used, name)| used.then_some(name));
    match used {
        Some(name) => anyhow::bail!(removed(name)),
        None => Ok(()),
    }
}

fn removed(option: &str) -> String {
    let instead = match option {
        "exec resume" => "use `ramharness run --resume --session-id ID` or `run --continue`",
        "exec fork" => "use `ramharness run` with a new --session-id",
        "exec review" => "use `ramharness run \"/review\"`",
        "--image" => "use `chat` (paste an image) or `images` on session/prompt",
        "--profile" => "use --agent-profile, or a routing file",
        _ => "use `ramharness run`",
    };
    format!(
        "{option} belonged to the fork's exec loop, which is no longer in ramharness (ADR 0051); {instead}"
    )
}

/// Runs the invocation on the session actor.
pub(crate) async fn run(cli: ExecCli) -> anyhow::Result<()> {
    check(&cli)?;
    if cli.worktree && cli.ephemeral {
        anyhow::bail!("--worktree cannot be combined with --ephemeral");
    }
    let prompt = prompt(cli.prompt.as_deref())?;
    let ephemeral = cli.ephemeral.then(ephemeral_root).transpose()?;
    let args = RunArgs {
        prompt: Some(prompt),
        goal: super::GoalArgs::default(),
        json: cli.json,
        session_id: None,
        resume: false,
        continue_last: false,
        provider: provider(&cli),
        profile: cli
            .agent_profile
            .clone()
            .unwrap_or_else(|| "standard".to_string()),
        context_window: cli.context_window,
        permission_mode: permission_mode(&cli).map(str::to_string),
        no_checkpoints: cli.ephemeral,
        model: cli.model.clone(),
        routing: super::RoutingArgs {
            fallback: cli.fallback.clone(),
            summarizer: cli.summarizer.clone(),
            escalate_to: cli.escalate_to.clone(),
            file: cli.routing.clone(),
        },
        root: ephemeral.clone(),
        workspace: cli.cwd.clone(),
        worktree: cli.worktree.then(String::new),
        variant: cli.variant.clone(),
        allow_network: cli.allow_network,
        computer_use: false,
        add_dirs: cli.add_dir.clone(),
        init: false,
        init_only: false,
        maintenance: false,
        vision: false,
        plan: false,
        tools: super::ToolArgs::default(),
        default_provider: Some("raminfer"),
    };
    let result = run_turn(args).await;
    if let Some(root) = &ephemeral {
        let _ = std::fs::remove_dir_all(root);
    }
    let result = result?;
    if let Some(path) = &cli.last_message_file {
        let message = result["message"].as_str().unwrap_or_default();
        std::fs::write(path, message)
            .map_err(|err| anyhow::anyhow!("cannot write {}: {err}", path.display()))?;
    }
    turn_outcome(&result)
}

/// `--provider`, else `--local-provider`, else `--oss` (raminfer), else
/// RAMHARNESS_PROVIDER, else raminfer, the default local engine.
/// The provider flags and environment; `None` leaves the choice to the
/// routing file, then raminfer.
fn provider(cli: &ExecCli) -> Option<String> {
    cli.provider
        .clone()
        .or_else(|| cli.oss_provider.clone())
        .or_else(|| cli.oss.then(|| "raminfer".to_string()))
        .or_else(|| {
            std::env::var("RAMHARNESS_PROVIDER")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
}

/// The fork's `--sandbox` names match ram-policy's permission modes.
fn permission_mode(cli: &ExecCli) -> Option<&'static str> {
    if cli.dangerously_bypass_approvals_and_sandbox {
        return Some("danger-full-access");
    }
    cli.sandbox_mode.map(|mode| match mode {
        SandboxMode::ReadOnly => "read-only",
        SandboxMode::WorkspaceWrite => "workspace-write",
        SandboxMode::DangerFullAccess => "danger-full-access",
    })
}

/// Same contract as the fork: no prompt or `-` reads stdin; a prompt plus
/// piped stdin appends it as a `<stdin>` block.
pub(crate) fn prompt(argument: Option<&str>) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let piped = !stdin.is_terminal();
    match argument {
        None | Some("-") => {
            if !piped {
                anyhow::bail!(
                    "say what to do, in quotes: ramharness run \"what is in this folder?\". To talk with it, use `ramharness chat`"
                );
            }
            let mut text = String::new();
            stdin.lock().read_to_string(&mut text)?;
            let text = text.trim().to_string();
            if text.is_empty() {
                anyhow::bail!("there is nothing to do: what was piped in is empty");
            }
            Ok(text)
        }
        Some(prompt) if piped => {
            let Some(text) = piped_in(std::io::stdin(), PATIENCE) else {
                eprintln!(
                    "ramharness: nothing came through the pipe in {} seconds, so it goes on without",
                    PATIENCE.as_secs()
                );
                return Ok(prompt.to_string());
            };
            Ok(with_stdin(prompt, &text))
        }
        Some(prompt) => Ok(prompt.to_string()),
    }
}

/// How long to wait for the first byte of a pipe. A script may start us with
/// a pipe that nobody writes to or closes.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// All that comes through `input`; `None` when nothing came, not even its
/// end, within `patience`.
fn piped_in(
    mut input: impl Read + Send + 'static,
    patience: std::time::Duration,
) -> Option<String> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut part = vec![0; 64 * 1024];
        // One that cannot be read has nothing to add.
        while let Ok(size @ 1..) = input.read(&mut part) {
            if send.send(part[..size].to_vec()).is_err() {
                return;
            }
        }
    });
    let mut all = match receive.recv_timeout(patience) {
        Ok(first) => first,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Some(String::new()),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return None,
    };
    all.extend(receive.into_iter().flatten());
    Some(String::from_utf8_lossy(&all).into_owned())
}

fn with_stdin(prompt: &str, stdin: &str) -> String {
    let stdin = stdin.trim_end();
    if stdin.trim().is_empty() {
        prompt.to_string()
    } else {
        format!("{prompt}\n\n<stdin>\n{stdin}\n</stdin>")
    }
}

/// A fresh session root that is removed after the turn.
fn ephemeral_root() -> anyhow::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "ramharness-ephemeral-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use clap::Parser;
    use pretty_assertions::assert_eq;

    #[derive(clap::Parser)]
    struct Wrapper {
        #[command(flatten)]
        exec: ExecCli,
    }

    fn parse(args: &[&str]) -> ExecCli {
        Wrapper::try_parse_from(std::iter::once("exec").chain(args.iter().copied()))
            .expect("exec arguments parse")
            .exec
    }

    #[test]
    fn a_plain_prompt_runs() {
        let cli = parse(&[
            "--json",
            "-m",
            "qwen",
            "-C",
            ".",
            "--add-dir",
            "../x",
            "fix it",
        ]);
        assert!(check(&cli).is_ok());
        assert_eq!(cli.add_dir, vec![PathBuf::from("../x")]);
        assert!(check(&parse(&["--skip-git-repo-check", "x"])).is_ok());
    }

    #[test]
    fn options_of_the_removed_loop_say_what_to_use() {
        for args in [
            &["--legacy", "x"][..],
            &["--output-schema", "s.json", "x"],
            &["-i", "a.png", "x"],
            &["-p", "work", "x"],
            &["resume"],
            &["review"],
        ] {
            let error = check(&parse(args)).expect_err("refused").to_string();
            assert!(error.contains("ADR 0051"), "{args:?}: {error}");
        }
        let error = check(&parse(&["resume"])).expect_err("refused").to_string();
        assert!(error.contains("--resume"), "{error}");
    }

    #[test]
    fn sandbox_names_map_to_permission_modes() {
        assert_eq!(
            permission_mode(&parse(&["-s", "read-only", "x"])),
            Some("read-only")
        );
        assert_eq!(
            permission_mode(&parse(&["--yolo", "x"])),
            Some("danger-full-access")
        );
        assert_eq!(permission_mode(&parse(&["x"])), None);
    }

    #[test]
    fn provider_flags_win_over_the_default() {
        assert_eq!(
            provider(&parse(&["--provider", "nim", "x"])).as_deref(),
            Some("nim")
        );
        assert_eq!(
            provider(&parse(&["--oss", "x"])).as_deref(),
            Some("raminfer")
        );
        assert_eq!(
            provider(&parse(&["--local-provider", "ollama", "x"])).as_deref(),
            Some("ollama")
        );
    }

    #[test]
    fn a_pipe_is_read_to_its_end_and_a_silent_one_is_left() {
        struct Silent;
        impl Read for Silent {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(std::time::Duration::from_secs(5));
                Ok(0)
            }
        }
        let short = std::time::Duration::from_millis(50);
        let long = "line\n".repeat(40_000);
        let read = piped_in(std::io::Cursor::new(long.clone()), PATIENCE);
        assert_eq!(read, Some(long));
        assert_eq!(piped_in(std::io::empty(), PATIENCE), Some(String::new()));
        assert_eq!(piped_in(Silent, short), None);
    }

    #[test]
    fn piped_stdin_is_appended_as_a_block() {
        assert_eq!(with_stdin("p", "  \n"), "p");
        assert_eq!(with_stdin("p", "data\n"), "p\n\n<stdin>\ndata\n</stdin>");
    }
}
