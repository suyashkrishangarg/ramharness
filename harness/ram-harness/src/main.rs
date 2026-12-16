//! C0.6 Harness Lab.
//!
//! One binary with four jobs:
//!
//! - `gateway`: run the compatibility gateway for manual testing.
//! - `run`: run one task through one harness.
//! - `run-all`: run every task in the manifest through one harness.
//! - `report`: aggregate run summaries into a Markdown report.

mod evolve;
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

pub(crate) const DEFAULT_MANIFEST: &str = "harness/tasks/manifest.json";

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
        "evolve" => evolve::evolve_command(&args[1..]),
        "evolve-brief" => evolve::brief_command(&args[1..]),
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
        "  run --harness <ramharness|codex|claude> --task <0001> [--manifest PATH] [--out DIR] [--model ID] [--sandboxed]",
        "  run-all --harness <ramharness|codex|claude> [--tasks ID,ID] [--provider P] [--variant FILE] [--routing FILE] [--limit N] [--jobs N] [--retries N] [--retry-delay-secs N] [--manifest PATH] [--out DIR] [--model ID] [--sandboxed]",
        "  evolve --model ID --train ID,ID --holdout ID,ID --proposer-model ID --out DIR [--provider P] [--proposer-provider P] [--base FILE] [--rounds N] [--iterations N] [--jobs N] [--retries N] [--cost]",
        "  evolve-brief DIR   (prints the proposer's brief for a scored folder)",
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
    let jobs = flag(args, "--jobs")
        .map(|value| value.parse::<usize>())
        .transpose()
        .map_err(|error| format!("invalid --jobs: {error}"))?
        .unwrap_or(1)
        .max(1);
    // NIM's free tier rate-limits the whole account, so a parallel sweep can
    // fail a task before the agent starts. Retrying only a rate-limited run
    // keeps the benchmark honest: model and verification failures are never
    // retried, and every attempt stays in the run directory for the report.
    let retries = flag(args, "--retries")
        .map(|value| value.parse::<usize>())
        .transpose()
        .map_err(|error| format!("invalid --retries: {error}"))?
        .unwrap_or(0);
    let retry_delay = std::time::Duration::from_secs(
        flag(args, "--retry-delay-secs")
            .map(|value| value.parse::<u64>())
            .transpose()
            .map_err(|error| format!("invalid --retry-delay-secs: {error}"))?
            .unwrap_or(30),
    );
    // `--tasks 0001,0007` picks tasks by id, in manifest order.
    let wanted: Option<Vec<String>> =
        flag(args, "--tasks").map(|list| list.split(',').map(|id| id.trim().to_string()).collect());
    let tasks: Vec<_> = context
        .manifest
        .tasks
        .iter()
        .filter(|task| wanted.as_ref().is_none_or(|ids| ids.contains(&task.id)))
        .take(limit)
        .cloned()
        .collect();

    let results = run_batch(&context, harness, &tasks, jobs, retries, retry_delay, args);

    let mut passed = 0usize;
    let mut failed = Vec::new();
    for (_, task_id, result) in results {
        match result {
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
                println!("{} {}: ERROR {error}", task_id, harness.name());
                failed.push(task_id);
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

/// One task's outcome in a batch: its index in the batch, id and result.
pub(crate) type BatchResult = (usize, String, Result<trace::RunSummary, String>);

/// Runs `tasks` with `jobs` workers, retrying only rate-limited runs, and
/// returns the results in task order.
pub(crate) fn run_batch(
    context: &Context,
    harness: Harness,
    tasks: &[Task],
    jobs: usize,
    retries: usize,
    retry_delay: std::time::Duration,
    args: &[String],
) -> Vec<BatchResult> {
    // Each task has its own workspace, CODEX_HOME and run directory, so the
    // only shared state is the task cursor and the result list. Scope the
    // threads to this call so a panic in one run still unwinds cleanly.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(tasks.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(task) = tasks.get(index) else {
                        break;
                    };
                    let mut attempt = 0usize;
                    let result = loop {
                        let result = context.run_one(harness, task, args);
                        let retryable = match &result {
                            Ok(summary) => !summary.passed && is_rate_limited(summary),
                            Err(_) => false,
                        };
                        if !retryable || attempt >= retries {
                            break result;
                        }
                        attempt += 1;
                        println!(
                            "{} {}: rate limited, retry {attempt}/{retries} in {}s",
                            task.id,
                            harness.name(),
                            retry_delay.as_secs()
                        );
                        std::thread::sleep(retry_delay);
                    };
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((index, task.id.clone(), result));
                }
            });
        }
    });

    let mut results = results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    results.sort_by_key(|(index, _, _)| *index);
    results
}

/// A run is retryable only when its last recorded error is a rate limit.
fn is_rate_limited(summary: &trace::RunSummary) -> bool {
    std::fs::read_to_string(&summary.trace_path)
        .map(|trace| last_error_is_rate_limit(&trace))
        .unwrap_or(false)
}

fn last_error_is_rate_limit(trace: &str) -> bool {
    // The fork logs `harness_error`; the actor engine logs `harness_stderr`
    // ("HTTP 429", "rate-limited; attempt N"). A run that timed out while
    // waiting out rate limits is retryable too.
    trace
        .lines()
        .rev()
        .find(|line| {
            line.contains("\"kind\":\"harness_error\"")
                || line.contains("\"kind\":\"harness_stderr\"")
        })
        .is_some_and(|line| {
            line.contains("429 Too Many Requests")
                || line.contains("exceeded retry limit")
                || line.contains("HTTP 429")
                || line.contains("rate-limited")
        })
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

pub(crate) struct Context {
    harness_root: PathBuf,
    pub(crate) manifest: Manifest,
    nim_key: String,
    pub(crate) codex_exe: PathBuf,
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

    pub(crate) fn run_one(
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
        // The child runs in a temporary workspace, so a relative out directory
        // would make its CODEX_HOME point somewhere that does not exist.
        let out_dir = absolute(
            &flag(args, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| self.harness_root.join(".runs")),
        )?;
        run_task(&RunOptions {
            harness,
            task: task.clone(),
            harness_root: self.harness_root.clone(),
            out_dir,
            model,
            codex_exe: absolute(&self.codex_exe)?,
            claude_command: self.claude_command.clone(),
            nim_key: self.nim_key.clone(),
            provider: flag(args, "--provider").unwrap_or_else(|| "nim".to_string()),
            variant: flag(args, "--variant")
                .map(|path| absolute(Path::new(&path)))
                .transpose()?,
            routing: flag(args, "--routing")
                .map(|path| absolute(Path::new(&path)))
                .transpose()?,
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

pub(crate) fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn required_flag(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name).ok_or_else(|| format!("missing required flag {name}"))
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .map_err(|error| format!("could not resolve {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::last_error_is_rate_limit;

    #[test]
    fn a_rate_limit_is_retryable() {
        let trace = concat!(
            "{\"kind\":\"harness_event\"}\n",
            "{\"kind\":\"harness_error\",\"data\":{\"message\":\"exceeded retry limit, ",
            "last status: 429 Too Many Requests\"}}\n",
        );
        assert!(last_error_is_rate_limit(trace));
    }

    #[test]
    fn a_later_model_error_is_not_retryable() {
        let trace = concat!(
            "{\"kind\":\"harness_error\",\"data\":{\"message\":\"429 Too Many Requests\"}}\n",
            "{\"kind\":\"harness_error\",\"data\":{\"message\":\"model wrote the wrong file\"}}\n",
        );
        assert!(!last_error_is_rate_limit(trace));
    }

    #[test]
    fn a_trace_without_an_error_is_not_retryable() {
        assert!(!last_error_is_rate_limit(
            "{\"kind\":\"harness_exit\",\"data\":{\"exitCode\":0}}\n"
        ));
    }

    #[test]
    fn an_actor_engine_rate_limit_is_retryable() {
        let trace = concat!(
            "{\"kind\":\"harness_event\"}\n",
            "{\"kind\":\"harness_stderr\",\"data\":{\"line\":\"ramharness: turn failed: provider error: ",
            "provider \\\"nim\\\" gave up after 6 attempts: HTTP 429\"}}\n",
        );
        assert!(last_error_is_rate_limit(trace));
    }
}
