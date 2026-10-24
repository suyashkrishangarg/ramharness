//! `ramya` — the Ramya engine command-line entry point.
//!
//! The engine is headless: `ramya exec` runs one non-interactive turn through
//! the fork's exec loop. Interactive, cloud and TUI entry points are not part
//! of the engine workspace.

use clap::Parser;
use clap::Subcommand;
use codex_arg0::Arg0DispatchPaths;
use codex_arg0::arg0_dispatch_or_else;
use codex_exec::Cli as ExecCli;
use codex_utils_cli::CliConfigOverrides;
use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;

#[derive(Debug, Parser)]
#[command(
    name = "ramya",
    bin_name = "ramya",
    version,
    about = "Ramya Engine — headless agent runtime",
    arg_required_else_help = true
)]
struct TopCli {
    /// Override configuration with key=value; dotted paths are supported.
    #[clap(flatten)]
    config_overrides: CliConfigOverrides,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run one non-interactive turn and stream its events.
    Exec(Box<ExecCli>),

    /// Print engine, protocol and home-directory diagnostics.
    Doctor,
}

fn main() -> anyhow::Result<()> {
    arg0_dispatch_or_else(|arg0_paths: Arg0DispatchPaths| async move {
        let top_cli = TopCli::parse();
        match top_cli.command {
            Command::Exec(mut exec_cli) => {
                exec_cli
                    .config_overrides
                    .prepend_root_overrides(top_cli.config_overrides);
                codex_exec::run_main(*exec_cli, arg0_paths).await?;
            }
            Command::Doctor => doctor()?,
        }
        Ok(())
    })
}

fn doctor() -> anyhow::Result<()> {
    println!("ramya {}", env!("CARGO_PKG_VERSION"));
    println!("protocol {PROTOCOL_NAME}/{CURRENT_SCHEMA_VERSION}");
    match codex_utils_home_dir::find_codex_home() {
        Ok(home) => {
            let path = home.as_path();
            println!("home {}", path.display());
            println!("home exists {}", path.is_dir());
            Ok(())
        }
        Err(err) => {
            eprintln!("home unavailable: {err}");
            anyhow::bail!("RAMYA_HOME is not usable")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use pretty_assertions::assert_eq;

    #[test]
    fn parses_the_exec_subcommand() {
        let cli = TopCli::try_parse_from(["ramya", "exec", "--skip-git-repo-check", "hello"])
            .expect("ramya exec must parse");
        assert!(matches!(cli.command, Command::Exec(_)));
    }

    #[test]
    fn parses_doctor() {
        let cli = TopCli::try_parse_from(["ramya", "doctor"]).expect("ramya doctor must parse");
        assert!(matches!(cli.command, Command::Doctor));
    }

    #[test]
    fn version_and_help_use_the_ramya_name() {
        let mut command = TopCli::command();
        assert_eq!(
            command.render_version(),
            format!("ramya {}\n", env!("CARGO_PKG_VERSION"))
        );
        let help = command.render_long_help().to_string();
        assert!(help.contains("Ramya Engine"), "help was: {help}");
        assert!(
            !help.to_lowercase().contains("codex") && !help.to_lowercase().contains("openai"),
            "user-facing help leaks a previous brand: {help}"
        );
    }
}
