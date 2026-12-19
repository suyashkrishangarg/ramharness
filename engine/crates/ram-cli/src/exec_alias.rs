//! `ramharness exec` as an alias onto the session actor.
//!
//! Architecture.md requires one execution engine before Phase 4: `exec` now
//! runs its turn through `ram-core`, like `run`. The fork's exec loop stays
//! behind `--legacy` for historical comparison, and for the few options only
//! it implements (resume/fork/review subcommands, images, output schemas,
//! extra directories, config profiles); those print a note on
//! stderr naming the option, so the engine that ran is never hidden.

use super::RunArgs;
use super::run_turn;
use super::turn_outcome;
use codex_exec::Cli as ExecCli;
use codex_utils_cli::SandboxModeCliArg;
use std::io::IsTerminal;
use std::io::Read;
use std::path::PathBuf;

/// The engine an `exec` invocation runs on.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Actor,
    Legacy,
}

/// Picks the engine. Only `--legacy` or an option the actor path does not
/// implement selects the fork loop.
pub(crate) fn plan(cli: &ExecCli) -> anyhow::Result<Route> {
    if cli.legacy {
        return Ok(Route::Legacy);
    }
    let Some(option) = legacy_only_option(cli) else {
        return Ok(Route::Actor);
    };
    let actor_only = cli.provider.is_some()
        || cli.agent_profile.is_some()
        || cli.context_window.is_some()
        || !cli.fallback.is_empty()
        || cli.summarizer.is_some()
        || cli.escalate_to.is_some()
        || cli.variant.is_some()
        || cli.routing.is_some()
        || cli.allow_network;
    if actor_only {
        anyhow::bail!(
            "{option} runs only on the legacy exec loop, which ignores --provider, \
             --agent-profile, --context-window, --allow-network and routing flags; drop one or the other"
        );
    }
    eprintln!("ramharness: {option} needs the legacy exec loop; running it");
    Ok(Route::Legacy)
}

fn legacy_only_option(cli: &ExecCli) -> Option<&'static str> {
    use codex_exec::Command;
    if let Some(command) = &cli.command {
        return Some(match command {
            Command::Resume(_) => "exec resume",
            Command::Fork(_) => "exec fork",
            Command::Review(_) => "exec review",
        });
    }
    [
        (!cli.images.is_empty(), "--image"),
        (cli.output_schema.is_some(), "--output-schema"),
        (!cli.add_dir.is_empty(), "--add-dir"),
        (cli.config_profile_v2.is_some(), "--profile"),
        (cli.auto_review, "--approve-for-me"),
        (cli.cyber_access_program.is_some(), "--cyber-access-program"),
    ]
    .into_iter()
    .find_map(|(used, name)| used.then_some(name))
}

/// Runs the invocation on the session actor.
pub(crate) async fn run(cli: ExecCli) -> anyhow::Result<()> {
    if cli.worktree && cli.ephemeral {
        anyhow::bail!("--worktree cannot be combined with --ephemeral");
    }
    let prompt = prompt(cli.prompt.as_deref())?;
    let ephemeral = cli.ephemeral.then(ephemeral_root).transpose()?;
    let args = RunArgs {
        prompt: Some(prompt),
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
        add_dirs: Vec::new(),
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
        SandboxModeCliArg::ReadOnly => "read-only",
        SandboxModeCliArg::WorkspaceWrite => "workspace-write",
        SandboxModeCliArg::DangerFullAccess => "danger-full-access",
    })
}

/// Same contract as the fork: no prompt or `-` reads stdin; a prompt plus
/// piped stdin appends it as a `<stdin>` block.
fn prompt(argument: Option<&str>) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let piped = !stdin.is_terminal();
    match argument {
        None | Some("-") => {
            if !piped {
                anyhow::bail!("no prompt: pass one as an argument or pipe it on stdin");
            }
            let mut text = String::new();
            stdin.lock().read_to_string(&mut text)?;
            let text = text.trim().to_string();
            if text.is_empty() {
                anyhow::bail!("no prompt: stdin was empty");
            }
            Ok(text)
        }
        Some(prompt) if piped => {
            let mut text = String::new();
            // A closed or unreadable stdin just means there is nothing to add.
            let _ = stdin.lock().read_to_string(&mut text);
            Ok(with_stdin(prompt, &text))
        }
        Some(prompt) => Ok(prompt.to_string()),
    }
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

    fn parse(args: &[&str]) -> ExecCli {
        ExecCli::try_parse_from(std::iter::once("exec").chain(args.iter().copied()))
            .expect("exec arguments parse")
    }

    #[test]
    fn a_plain_prompt_runs_on_the_actor() {
        let cli = parse(&["--json", "-m", "qwen", "-C", ".", "fix it"]);
        assert_eq!(plan(&cli).expect("plan"), Route::Actor);
    }

    #[test]
    fn legacy_is_opt_in_and_legacy_only_options_fall_back() {
        assert_eq!(
            plan(&parse(&["--legacy", "x"])).expect("plan"),
            Route::Legacy
        );
        assert_eq!(
            plan(&parse(&["--output-schema", "s.json", "x"])).expect("plan"),
            Route::Legacy
        );
        assert_eq!(
            plan(&parse(&["resume", "--last"])).expect("plan"),
            Route::Legacy
        );
    }

    #[test]
    fn actor_options_with_a_legacy_only_option_are_refused() {
        let cli = parse(&["--provider", "nim", "--output-schema", "s.json", "x"]);
        assert!(plan(&cli).is_err());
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
    fn piped_stdin_is_appended_as_a_block() {
        assert_eq!(with_stdin("p", "  \n"), "p");
        assert_eq!(with_stdin("p", "data\n"), "p\n\n<stdin>\ndata\n</stdin>");
    }
}
