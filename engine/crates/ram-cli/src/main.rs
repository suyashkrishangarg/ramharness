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
use ram_events::index::SessionIndex;
use ram_events::segment::replay_session;
use ram_events::validate_session_id;
use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;
use std::path::PathBuf;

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

    /// List recently updated durable sessions.
    Sessions {
        /// Maximum number of sessions to print.
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },

    /// Replay the durable event log for one session.
    Log {
        /// Session (thread) id.
        session_id: String,

        /// Print each event's full payload.
        #[arg(long)]
        full: bool,
    },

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
            Command::Sessions { limit } => sessions(limit).await?,
            Command::Log { session_id, full } => log(&session_id, full)?,
            Command::Doctor => doctor()?,
        }
        Ok(())
    })
}

fn events_root() -> anyhow::Result<PathBuf> {
    let home = codex_utils_home_dir::find_codex_home()
        .map_err(|err| anyhow::anyhow!("cannot resolve RAMYA_HOME: {err}"))?;
    Ok(home.as_path().join("ram-events"))
}

async fn sessions(limit: u32) -> anyhow::Result<()> {
    let root = events_root()?;
    if !root.is_dir() {
        println!("no sessions yet ({})", root.display());
        return Ok(());
    }
    let index = SessionIndex::open(&root).await?;
    let rows = index.list_recent(limit).await?;
    if rows.is_empty() {
        println!("no sessions yet ({})", root.display());
    }
    for row in rows {
        let last_seq = row
            .last_seq
            .map(|seq| seq.to_string())
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{}  {:<11}  events {:>6}  last_seq {:>6}  updated_at_ms {}  {}",
            row.session_id,
            row.status.as_str(),
            row.event_count,
            last_seq,
            row.updated_at_ms,
            row.session_dir
        );
    }
    index.close().await;
    Ok(())
}

fn log(session_id: &str, full: bool) -> anyhow::Result<()> {
    validate_session_id(session_id).map_err(|err| anyhow::anyhow!("invalid session id: {err}"))?;
    let root = events_root()?;
    let session_dir = root.join(session_id);
    if !session_dir.is_dir() {
        anyhow::bail!(
            "no durable log for session {session_id:?} under {}",
            root.display()
        );
    }
    let replay = replay_session(&session_dir, true)?;
    println!("session {session_id}");
    println!(
        "events {}  segments {}  torn_tail {}  interrupted_items {}",
        replay.events.len(),
        replay.segments,
        replay.torn_tail,
        replay.interrupted_items.len()
    );
    for event in &replay.events {
        let payload = if full {
            serde_json::to_string(&event.payload)?
        } else {
            summarize(&event.payload)
        };
        println!("{:>6}  {:<32}  {}", event.seq, event.kind, payload);
    }
    Ok(())
}

fn summarize(payload: &serde_json::Value) -> String {
    let text = serde_json::to_string(payload).unwrap_or_default();
    if text.chars().count() > 120 {
        let mut short: String = text.chars().take(120).collect();
        short.push_str("...");
        short
    } else {
        text
    }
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
    use std::path::Path;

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
    fn parses_sessions_and_log() {
        let cli = TopCli::try_parse_from(["ramya", "sessions", "--limit", "5"])
            .expect("ramya sessions must parse");
        match cli.command {
            Command::Sessions { limit } => assert_eq!(limit, 5),
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TopCli::try_parse_from(["ramya", "log", "thread-1", "--full"])
            .expect("ramya log must parse");
        match cli.command {
            Command::Log { session_id, full } => {
                assert_eq!(session_id, "thread-1");
                assert!(full);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn summarize_truncates_long_payloads() {
        let short = summarize(&serde_json::json!({"ok": true}));
        assert_eq!(short, "{\"ok\":true}");
        let long = summarize(&serde_json::json!({"text": "x".repeat(300)}));
        assert!(long.ends_with("..."));
        assert_eq!(long.chars().count(), 123);
    }

    /// Risk 1 fence: fork code may depend on Ramya crates, never the reverse.
    /// `ramya-cli` is the binary boundary and may call the fork's exec crate.
    #[test]
    fn the_engine_crates_keep_the_seam_direction() {
        let crates_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("engine/crates");
        for entry in std::fs::read_dir(crates_dir).expect("read engine/crates") {
            let entry = entry.expect("crate entry");
            if !entry.file_type().expect("file type").is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("ram-") || name == "ram-cli" {
                continue;
            }
            let manifest =
                std::fs::read_to_string(entry.path().join("Cargo.toml")).expect("manifest");
            for line in manifest.lines() {
                let line = line.trim();
                assert!(
                    !line.starts_with("codex-"),
                    "{name} must not depend on fork crates, found: {line}"
                );
            }
            let mut sources = Vec::new();
            collect_rust_sources(&entry.path().join("src"), &mut sources);
            for source in sources {
                let text = std::fs::read_to_string(&source).expect("source");
                assert!(
                    !text.contains("codex_"),
                    "{} must stay fork-free, found `codex_`",
                    source.display()
                );
            }
        }
    }

    fn collect_rust_sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read source dir") {
            let entry = entry.expect("source entry");
            let path = entry.path();
            if path.is_dir() {
                collect_rust_sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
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
