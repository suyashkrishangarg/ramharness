//! C0.6 Harness Lab.
//!
//! One binary with four jobs:
//!
//! - `gateway`: run the compatibility gateway for manual testing.
//! - `run`: run one task through one harness.
//! - `run-all`: run every task in the manifest through one harness.
//! - `report`: aggregate run summaries into a Markdown report.

mod gateway;
mod manifest;
mod redact;
mod runner;
mod trace;
mod translate;

use std::path::{Path, PathBuf};

use gateway::GatewayConfig;
use manifest::{Manifest, Task};
use runner::{DEFAULT_MODEL, Harness, NIM_BASE_URL, RunOptions, run_task, write_report};

const DEFAULT_MANIFEST: &str = "harness/tasks/manifest.json";

fn main() {
    if let Err(error) = dispatch() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn dispatch() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        return Err(usage());
    };
    match command {
        "run" => run_command(&args[1..]),
        "run-all" => run_all_command(&args[1..]),
        "report" => report_command(&args[1..]),
        "gateway" => gateway_command(&args[1..]),
        "help" | "--help" | "-h" => {
            println!("{}", usage());
            Ok(())
        }
        other => Err(format!("unknown command {other:?}\n\n{}", usage())),
    }
}

fn usage() -> String {
    [
        "ram-harness commands:",
        "  run --harness <ramya|codex|claude> --task <0001> [--manifest PATH] [--out DIR] [--model ID] [--sandboxed]",
        "  run-all --harness <ramya|codex|claude> [--limit N] [--manifest PATH] [--out DIR] [--model ID] [--sandboxed]",
        "  report [--out DIR] [--markdown PATH]",
        "  gateway [--log PATH] [--model ID]",
        "",
        "--sandboxed runs Codex in workspace-write; the default is danger-full-access",
        "because `codex exec` cannot answer an approval prompt. Every trace records the mode.",
    ]
    .join("\n")
}

fn run_command(args: &[String]) -> Result<(), String> {
    let manifest_path =
        PathBuf::from(flag(args, "--manifest").unwrap_or_else(|| DEFAULT_MANIFEST.to_string()));
    let context = Context::load(&manifest_path)?;
    let harness = Harness::parse(&required_flag(args, "--harness")?)?;
    let task_id = required_flag(args, "--task")?;
    let task = context
        .manifest
        .task(&task_id)
        .ok_or_else(|| format!("task {task_id} is not in {}", manifest_path.display()))?
        .clone();
    let summary = context.run_one(harness, &task, args)?;
    println!(
        "{} {}: {} in {:.2}s (trace {})",
        summary.task_id,
        summary.harness,
        if summary.passed { "PASS" } else { "FAIL" },
        summary.duration_ms as f64 / 1000.0,
        summary.trace_path
    );
    if summary.passed {
        Ok(())
    } else {
        Err(format!(
            "task {} failed for {} (exit {:?}, timed out={})",
            summary.task_id, summary.harness, summary.exit_code, summary.timed_out
        ))
    }
}

fn run_all_command(args: &[String]) -> Result<(), String> {
    let manifest_path =
        PathBuf::from(flag(args, "--manifest").unwrap_or_else(|| DEFAULT_MANIFEST.to_string()));
    let context = Context::load(&manifest_path)?;
    let harness = Harness::parse(&required_flag(args, "--harness")?)?;
    let limit = flag(args, "--limit")
        .map(|value| value.parse::<usize>())
        .transpose()
        .map_err(|error| format!("invalid --limit: {error}"))?
        .unwrap_or(usize::MAX);

    let mut passed = 0usize;
    let mut failed = Vec::new();
    for task in context.manifest.tasks.iter().take(limit) {
        match context.run_one(harness, task, args) {
            Ok(summary) if summary.passed => {
                passed += 1;
                println!(
                    "{} {}: PASS in {:.2}s",
                    summary.task_id,
                    summary.harness,
                    summary.duration_ms as f64 / 1000.0
                );
            }
            Ok(summary) => {
                println!(
                    "{} {}: FAIL in {:.2}s",
                    summary.task_id,
                    summary.harness,
                    summary.duration_ms as f64 / 1000.0
                );
                failed.push(summary.task_id);
            }
            Err(error) => {
                println!("{} {}: ERROR {error}", task.id, harness.name());
                failed.push(task.id.clone());
            }
        }
    }

    println!(
        "{}: {passed} passed, {} failed",
        harness.name(),
        failed.len()
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("failed tasks: {}", failed.join(", ")))
    }
}

fn report_command(args: &[String]) -> Result<(), String> {
    let manifest_path =
        PathBuf::from(flag(args, "--manifest").unwrap_or_else(|| DEFAULT_MANIFEST.to_string()));
    let context = Context::load(&manifest_path)?;
    let out_dir = args
        .iter()
        .position(|arg| arg == "--out")
        .and_then(|_| flag(args, "--out"))
        .map(PathBuf::from)
        .unwrap_or_else(|| context.harness_root.join(".runs"));
    let markdown = flag(args, "--markdown")
        .map(PathBuf::from)
        .unwrap_or_else(|| context.harness_root.join("reports/c06.md"));
    let count = write_report(&out_dir, &markdown)?;
    println!("wrote {count} run(s) to {}", markdown.display());
    Ok(())
}

fn gateway_command(args: &[String]) -> Result<(), String> {
    let manifest_path =
        PathBuf::from(flag(args, "--manifest").unwrap_or_else(|| DEFAULT_MANIFEST.to_string()));
    let context = Context::load(&manifest_path)?;
    let model = flag(args, "--model").unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let log = flag(args, "--log")
        .map(PathBuf::from)
        .unwrap_or_else(|| context.harness_root.join(".runs/gateway-manual.jsonl"));
    let handle = gateway::start(GatewayConfig {
        upstream_base: NIM_BASE_URL.to_string(),
        api_key: context.nim_key,
        model: Some(model),
        log_path: log.clone(),
    })?;
    println!("gateway listening on {}", handle.base_url());
    println!("translation log: {}", log.display());
    println!("press Ctrl+C to stop");
    loop {
        std::thread::park();
    }
}

struct Context {
    harness_root: PathBuf,
    manifest: Manifest,
    nim_key: String,
    codex_exe: PathBuf,
    claude_command: String,
}

impl Context {
    fn load(manifest_path: &Path) -> Result<Self, String> {
        let manifest_path = absolute(manifest_path)?;
        let harness_root = manifest_path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| {
                format!(
                    "manifest {} must live under <harness root>/tasks/",
                    manifest_path.display()
                )
            })?
            .to_path_buf();
        let repo_root = harness_root
            .parent()
            .ok_or_else(|| format!("{} has no parent repository", harness_root.display()))?
            .to_path_buf();
        let manifest = Manifest::load(&manifest_path).map_err(|error| error.to_string())?;
        let nim_key = load_nim_key(&repo_root)?;
        let codex_exe = flag(&std::env::args().collect::<Vec<_>>(), "--codex")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                repo_root
                    .join("vendor/codex/codex-rs/target/debug")
                    .join(if cfg!(windows) { "codex.exe" } else { "codex" })
            });
        let claude_command = default_claude_command();
        Ok(Self {
            harness_root,
            manifest,
            nim_key,
            codex_exe,
            claude_command,
        })
    }

    fn run_one(
        &self,
        harness: Harness,
        task: &Task,
        args: &[String],
    ) -> Result<trace::RunSummary, String> {
        if !self.codex_exe.is_file() {
            return Err(format!(
                "codex binary not found at {}; build codex-cli first",
                self.codex_exe.display()
            ));
        }
        let model = flag(args, "--model").unwrap_or_else(|| DEFAULT_MODEL.to_string());
        let out_dir = flag(args, "--out")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.harness_root.join(".runs"));
        run_task(&RunOptions {
            harness,
            task: task.clone(),
            harness_root: self.harness_root.clone(),
            out_dir,
            model,
            codex_exe: self.codex_exe.clone(),
            claude_command: self.claude_command.clone(),
            nim_key: self.nim_key.clone(),
            unsandboxed: !args.iter().any(|arg| arg == "--sandboxed"),
        })
    }
}

/// Load the NIM key from the process environment, then from `.env.local`.
///
/// The value is never printed; failures name the file, not the secret.
fn load_nim_key(repo_root: &Path) -> Result<String, String> {
    if let Ok(value) = std::env::var("NVIDIA_API_KEY") {
        let value = value.trim().to_string();
        if value.len() >= 8 {
            return Ok(value);
        }
    }
    let path = repo_root.join(".env.local");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(value) = line.strip_prefix("NVIDIA_API_KEY=") {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if value.len() >= 8 {
                return Ok(value.to_string());
            }
        }
    }
    Err(format!(
        "NVIDIA_API_KEY is not set and not present in {}",
        path.display()
    ))
}

fn default_claude_command() -> String {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let candidate = Path::new(&appdata).join("npm").join("claude.cmd");
        if candidate.is_file() {
            return candidate.display().to_string();
        }
    }
    "claude.cmd".to_string()
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn required_flag(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name).ok_or_else(|| format!("missing required flag {name}"))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .map_err(|error| format!("could not resolve {}: {error}", path.display()))
}
