//! Run one task through one harness, write the trace bundle, verify the result.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};

use crate::gateway::{GatewayConfig, GatewayHandle};
use crate::manifest::Task;
use crate::redact::Redactor;
use crate::trace::{
    RunSummary, TraceWriter, UsageReport, VerificationReport, read_summary, write_summary,
};

/// NIM base URL used by the gateway.
pub const NIM_BASE_URL: &str = "https://integrate.api.nvidia.com/v1";

/// Default model for lab runs: Lightning is fast and reliable enough.
pub const DEFAULT_MODEL: &str = "nvidia/nemotron-3.5-lightning-30b-a3b";

/// The three compared harnesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    ramharness,
    Codex,
    Claude,
}

impl Harness {
    pub fn name(self) -> &'static str {
        match self {
            Harness::ramharness => "ramharness",
            Harness::Codex => "codex",
            Harness::Claude => "claude",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "ramharness" => Ok(Harness::ramharness),
            "codex" => Ok(Harness::Codex),
            "claude" | "claude-code" => Ok(Harness::Claude),
            other => Err(format!(
                "unknown harness {other:?}; use ramharness, codex or claude"
            )),
        }
    }
}

/// Everything needed for one run.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub harness: Harness,
    pub task: Task,
    pub harness_root: PathBuf,
    pub out_dir: PathBuf,
    pub model: String,
    pub codex_exe: PathBuf,
    pub claude_command: String,
    pub nim_key: String,
    /// The `ramharness` adapter's provider (`nim`, `raminfer`, ...).
    pub provider: String,
    /// A harness variant file passed to `exec --variant` (ADR 0024).
    pub variant: Option<PathBuf>,
    /// A routing file passed to `exec --routing` (ADR 0025): fallbacks,
    /// escalation and per-model variants.
    pub routing: Option<PathBuf>,
    /// `true` runs Codex with `danger-full-access`.
    ///
    /// `codex exec` has no interactive approval channel: ordinary commands under
    /// `workspace-write` are classified as needing approval and are then rejected
    /// by policy. The Lab therefore records the choice explicitly in every trace
    /// and summary instead of silently escalating.
    pub unsandboxed: bool,
}

/// Codex sandbox mode for this run, recorded in the trace and summary.
pub fn sandbox_mode(unsandboxed: bool) -> &'static str {
    if unsandboxed {
        "danger-full-access"
    } else {
        "workspace-write"
    }
}

/// Execute one task and return its summary.
pub fn run_task(options: &RunOptions) -> Result<RunSummary, String> {
    let started = Instant::now();
    let started_unix_ms = unix_millis();
    let run_id = format!(
        "{}-{}-{}",
        options.task.id,
        options.harness.name(),
        started_unix_ms
    );
    let run_dir = options.out_dir.join(&run_id);
    // Keep agent workspaces outside the repository. Claude Code walks parent
    // directories for project files, and a workspace nested in this repo would
    // see the repo's own agent instructions and git root.
    let work_root = std::env::var_os("RAM_HARNESS_WORK_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("ramharness-lab"));
    // The child's working directory is this path; an env override must not be
    // relative to the parent's cwd or verification would run elsewhere.
    let work_root = if work_root.is_absolute() {
        work_root
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&work_root))
            .map_err(|error| format!("could not resolve work root: {error}"))?
    };
    let workdir = work_root.join(&run_id).join("workspace");
    let codex_home = run_dir.join("codex-home");
    let trace_path = run_dir.join("trace.jsonl");
    let summary_path = run_dir.join("summary.json");

    std::fs::create_dir_all(&workdir)
        .map_err(|error| format!("could not create {}: {error}", workdir.display()))?;
    std::fs::create_dir_all(&codex_home)
        .map_err(|error| format!("could not create {}: {error}", codex_home.display()))?;

    let fixture = options.harness_root.join(&options.task.repo);
    copy_dir(&fixture, &workdir)?;
    let git_initialized = init_git(&workdir);
    let verify_script = options.harness_root.join(&options.task.verify_script);
    if !verify_script.is_file() {
        return Err(format!(
            "verification script not found: {}",
            verify_script.display()
        ));
    }

    let mut redactor = Redactor::from_env();
    redactor.add_secret(&options.nim_key);
    let mut trace = TraceWriter::create(&trace_path, redactor.clone())
        .map_err(|error| format!("could not create trace: {error}"))?;

    trace
        .event(
            "run_start",
            json!({
                "runId": run_id,
                "taskId": options.task.id,
                "taskTitle": options.task.title,
                "harness": options.harness.name(),
                "model": options.model,
                "timeoutSecs": options.task.timeout_secs,
                "sandbox": sandbox_mode(options.unsandboxed),
                "unsandboxed": options.unsandboxed,
                "gitInitialized": git_initialized,
                "workdir": workdir.display().to_string(),
            }),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;
    trace
        .event(
            "prompt",
            json!({"text": options.task.prompt, "repo": options.task.repo}),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;

    let mut gateway: Option<GatewayHandle> = None;
    let mut gateway_log = None;
    if matches!(options.harness, Harness::Codex | Harness::Claude) {
        let log_path = run_dir.join("gateway.jsonl");
        let handle = crate::gateway::start(GatewayConfig {
            upstream_base: NIM_BASE_URL.to_string(),
            api_key: options.nim_key.clone(),
            model: Some(options.model.clone()),
            log_path: log_path.clone(),
        })?;
        trace
            .event(
                "gateway_start",
                json!({"port": handle.port, "log": log_path}),
            )
            .map_err(|error| format!("trace write failed: {error}"))?;
        gateway_log = Some(log_path.display().to_string());
        gateway = Some(handle);
    }

    let mut command = build_command(options, &workdir, &codex_home, gateway.as_ref())?;
    command
        .current_dir(&workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    trace
        .event(
            "harness_command",
            json!({
                "program": format!("{:?}", command.get_program()),
                "args": command
                    .get_args()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
                "envKeys": command
                    .get_envs()
                    .filter_map(|(key, _)| key.to_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
                "cwd": workdir,
            }),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;

    let timeout = Duration::from_secs(options.task.timeout_secs);
    let output = run_child(&mut command, timeout);
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            trace
                .event("harness_error", json!({"error": error}))
                .map_err(|trace_error| format!("trace write failed: {trace_error}"))?;
            trace.finish().ok();
            return Err(error);
        }
    };

    trace
        .event(
            "harness_exit",
            json!({
                "exitCode": output.exit_code,
                "timedOut": output.timed_out,
                "durationMs": output.duration_ms,
            }),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;

    let usage = record_stream(
        &mut trace,
        options.harness,
        &output.stdout,
        &output.stderr,
        options.model.as_str(),
    )?;

    let verification_started = Instant::now();
    let verify_output = run_verification(&verify_script, &options.task.verify_args, &workdir)?;
    let verification = VerificationReport {
        script: options.task.verify_script.clone(),
        exit_code: verify_output.exit_code,
        passed: verify_output.exit_code == Some(0) && !verify_output.timed_out,
        duration_ms: u64::try_from(verification_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        output: truncate(&verify_output.stdout, 8_000),
    };
    trace
        .event(
            "verification",
            json!({
                "script": verification.script,
                "exitCode": verification.exit_code,
                "passed": verification.passed,
                "durationMs": verification.duration_ms,
                "output": verification.output,
            }),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;

    if let Some(gateway) = gateway {
        drop(gateway);
    }

    let passed = output.exit_code == Some(0) && !output.timed_out && verification.passed;
    let summary = RunSummary {
        schema: "ramharness.harness.run.v1".to_string(),
        run_id,
        task_id: options.task.id.clone(),
        task_title: options.task.title.clone(),
        harness: options.harness.name().to_string(),
        model: options.model.clone(),
        sandbox: sandbox_mode(options.unsandboxed).to_string(),
        started_unix_ms,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        prompt: options.task.prompt.clone(),
        exit_code: output.exit_code,
        timed_out: output.timed_out,
        passed,
        usage,
        verification,
        workdir: workdir.display().to_string(),
        trace_path: trace_path.display().to_string(),
        gateway_log,
        error: if output.timed_out {
            Some(format!(
                "harness timed out after {} seconds",
                options.task.timeout_secs
            ))
        } else {
            None
        },
    };
    trace
        .event(
            "run_end",
            json!({"passed": summary.passed, "durationMs": summary.duration_ms}),
        )
        .map_err(|error| format!("trace write failed: {error}"))?;
    trace.finish().ok();
    write_summary(&summary_path, &summary, &redactor)
        .map_err(|error| format!("could not write summary: {error}"))?;

    Ok(summary)
}

fn build_command(
    options: &RunOptions,
    workdir: &Path,
    codex_home: &Path,
    gateway: Option<&GatewayHandle>,
) -> Result<Command, String> {
    match options.harness {
        Harness::ramharness => {
            let sandbox = sandbox_mode(options.unsandboxed);
            write_codex_config(codex_home, &options.model, "nim", None, sandbox)?;
            let mut command = Command::new(&options.codex_exe);
            // `exec` runs on the session actor; the provider and model are
            // passed explicitly because the actor does not read config.toml.
            command
                .args(["exec", "--json", "--skip-git-repo-check"])
                .args(["--provider", &options.provider, "--model", &options.model]);
            if let Some(routing) = &options.routing {
                command.arg("--routing").arg(routing);
            }
            if let Some(variant) = &options.variant {
                command.arg("--variant").arg(variant);
            }
            command
                .arg("-C")
                .arg(workdir)
                .arg("--sandbox")
                .arg(sandbox)
                .arg(&options.task.prompt);
            command
                .env("CODEX_HOME", codex_home)
                .env("RUST_LOG", "error")
                .env("NVIDIA_API_KEY", &options.nim_key)
                // Hermetic runs: no skills, hooks or MCP servers from the
                // host user's home folder.
                .env("RAMHARNESS_USER_HOME", codex_home)
                .stdin(Stdio::null());
            Ok(command)
        }
        Harness::Codex => {
            let gateway = gateway.ok_or("codex harness needs a running gateway")?;
            let sandbox = sandbox_mode(options.unsandboxed);
            write_codex_config(
                codex_home,
                &options.model,
                "lab-gateway",
                Some(&gateway.base_url()),
                sandbox,
            )?;
            let mut command = Command::new(&options.codex_exe);
            command
                .args(["exec", "--json", "--skip-git-repo-check"])
                .arg("-C")
                .arg(workdir)
                .arg("--sandbox")
                .arg(sandbox)
                .arg(&options.task.prompt);
            command
                .env("CODEX_HOME", codex_home)
                .env("RUST_LOG", "error")
                .env("LAB_GATEWAY_TOKEN", "lab-local")
                .stdin(Stdio::null());
            Ok(command)
        }
        Harness::Claude => {
            let gateway = gateway.ok_or("claude harness needs a running gateway")?;
            let mut command = Command::new("cmd.exe");
            command
                .arg("/d")
                .arg("/c")
                .arg(&options.claude_command)
                .arg("-p")
                .arg(&options.task.prompt)
                .arg("--output-format")
                .arg("stream-json")
                .arg("--verbose")
                .arg("--dangerously-skip-permissions")
                .arg("--max-turns")
                .arg("16")
                .arg("--model")
                .arg(&options.model)
                .env("ANTHROPIC_BASE_URL", gateway.base_url())
                .env("ANTHROPIC_AUTH_TOKEN", "lab-local")
                .env("ANTHROPIC_MODEL", &options.model)
                .env("ANTHROPIC_SMALL_FAST_MODEL", &options.model)
                .env("ANTHROPIC_DEFAULT_HAIKU_MODEL", &options.model)
                .env("ANTHROPIC_DEFAULT_SONNET_MODEL", &options.model)
                .env("ANTHROPIC_DEFAULT_OPUS_MODEL", &options.model)
                .env(
                    "CLAUDE_CONFIG_DIR",
                    codex_home
                        .parent()
                        .unwrap_or(codex_home)
                        .join("claude-config"),
                )
                .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
                .env("DISABLE_AUTOUPDATER", "1")
                .stdin(Stdio::null());
            Ok(command)
        }
    }
}

fn write_codex_config(
    codex_home: &Path,
    model: &str,
    provider: &str,
    gateway_url: Option<&String>,
    sandbox: &str,
) -> Result<(), String> {
    let mut config =
        format!("model = {model:?}\nmodel_provider = {provider:?}\nsandbox_mode = {sandbox:?}\n");
    if let Some(url) = gateway_url {
        config.push_str(&format!(
            "\n[model_providers.lab-gateway]\n\
             name = \"Harness Lab gateway\"\n\
             base_url = {:?}\n\
             env_key = \"LAB_GATEWAY_TOKEN\"\n\
             wire_api = \"responses\"\n",
            format!("{url}/v1")
        ));
    }
    let path = codex_home.join("config.toml");
    std::fs::write(&path, config)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

fn run_verification(script: &Path, args: &[String], workdir: &Path) -> Result<ChildOutput, String> {
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(args)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    run_child(&mut command, Duration::from_secs(120))
}

#[derive(Debug)]
struct ChildOutput {
    exit_code: Option<i32>,
    timed_out: bool,
    stdout: String,
    stderr: String,
    duration_ms: u64,
}

fn run_child(command: &mut Command, timeout: Duration) -> Result<ChildOutput, String> {
    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start harness: {error}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "no stdout pipe".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "no stderr pipe".to_string())?;
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut reader = stdout;
        let mut chunk = vec![0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if stdout_tx.send(chunk[..read].to_vec()).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    std::thread::spawn(move || {
        let mut reader = stderr;
        let mut chunk = vec![0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if stderr_tx.send(chunk[..read].to_vec()).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut timed_out = false;
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => return Err(format!("could not poll harness: {error}")),
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            // A wedged GUI grandchild (a model that runs `notepad`) can make
            // taskkill slow, so sweep the tree in the background and make sure
            // the direct child dies immediately. Never wait on taskkill.
            let pid = child.id().to_string();
            let _ = Command::new("taskkill")
                .args(["/PID", &pid, "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    // A surviving grandchild can hold the pipes open. The timeout already
    // declared the run failed, so drain what arrived and stop after a short
    // silence instead of waiting for an EOF that may never come.
    let mut stdout_bytes = Vec::new();
    while let Ok(chunk) = stdout_rx.recv_timeout(Duration::from_millis(250)) {
        stdout_bytes.extend_from_slice(&chunk);
    }
    let mut stderr_bytes = Vec::new();
    while let Ok(chunk) = stderr_rx.recv_timeout(Duration::from_millis(250)) {
        stderr_bytes.extend_from_slice(&chunk);
    }
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();

    Ok(ChildOutput {
        exit_code: exit_status.and_then(|status| status.code()),
        timed_out,
        stdout,
        stderr,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

fn record_stream(
    trace: &mut TraceWriter,
    harness: Harness,
    stdout: &str,
    stderr: &str,
    model: &str,
) -> Result<UsageReport, String> {
    let mut usage = UsageReport {
        pricing: "nim-free-dev".to_string(),
        ..UsageReport::default()
    };
    let mut events = 0usize;
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parsed: Option<Value> = serde_json::from_str(line).ok();
        // Streaming deltas repeat the text the completed item carries. Leave
        // them out so a long reply cannot push the turn's end and its usage
        // past the event cap.
        // `exec --json` wraps session events: {"type":"event","event":{...}}.
        if parsed
            .as_ref()
            .map(|value| value.get("event").unwrap_or(value))
            .and_then(|event| event.get("kind"))
            .and_then(Value::as_str)
            == Some("item.delta")
        {
            continue;
        }
        events += 1;
        if events > 2_000 {
            trace
                .event(
                    "harness_log",
                    json!({"stream": "stdout", "truncated": true}),
                )
                .map_err(|error| format!("trace write failed: {error}"))?;
            break;
        }
        match (harness, parsed) {
            (Harness::ramharness | Harness::Codex, Some(value)) => {
                record_codex_event(trace, &value, &mut usage)?;
            }
            (Harness::Claude, Some(value)) => {
                record_claude_event(trace, &value, &mut usage)?;
            }
            (_, None) => {
                trace
                    .event("harness_log", json!({"stream": "stdout", "line": line}))
                    .map_err(|error| format!("trace write failed: {error}"))?;
            }
        }
    }

    let mut stderr_lines = 0usize;
    for line in stderr.lines() {
        if line.trim().is_empty() {
            continue;
        }
        stderr_lines += 1;
        if stderr_lines > 2_000 {
            trace
                .event(
                    "harness_log",
                    json!({"stream": "stderr", "truncated": true}),
                )
                .map_err(|error| format!("trace write failed: {error}"))?;
            break;
        }
        trace
            .event("harness_stderr", json!({"line": line}))
            .map_err(|error| format!("trace write failed: {error}"))?;
    }

    if usage.total_tokens == 0 {
        usage.total_tokens = usage.input_tokens + usage.output_tokens;
    }
    if usage.pricing.is_empty() {
        usage.pricing = format!("model:{model}");
    }
    Ok(usage)
}

fn record_codex_event(
    trace: &mut TraceWriter,
    value: &Value,
    usage: &mut UsageReport,
) -> Result<(), String> {
    // `exec --json` wraps session events: {"type":"event","event":{...}}.
    let event = value.get("event").unwrap_or(value);
    if event.get("kind").and_then(Value::as_str) == Some("model.call") {
        count_model_call(usage, event.get("payload").unwrap_or(&Value::Null));
    }
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    match kind {
        "item.completed" | "item.started" => {
            let item = value.get("item").cloned().unwrap_or(Value::Null);
            let item_type = item
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let event_kind = match item_type {
                "agent_message" => "message",
                "command_execution" => {
                    if kind == "item.started" {
                        "tool_call"
                    } else {
                        "tool_result"
                    }
                }
                "file_change" => "file_change",
                _ => "harness_event",
            };
            trace
                .event(event_kind, item)
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        "turn.completed" => {
            if let Some(counts) = value.get("usage") {
                usage.input_tokens = counts
                    .get("input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.input_tokens);
                usage.output_tokens = counts
                    .get("output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.output_tokens);
                usage.reasoning_tokens = counts
                    .get("reasoning_output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.reasoning_tokens);
            }
            trace
                .event("turn_completed", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        // The session actor's NDJSON (`ramharness exec` and `run`).
        "event" => {
            let event = value.get("event").cloned().unwrap_or(Value::Null);
            let event_kind = match event.get("kind").and_then(Value::as_str) {
                Some("tool.started") => "tool_call",
                Some("tool.completed" | "tool.failed" | "tool.denied") => "tool_result",
                Some("turn.completed") => "turn_completed",
                Some("turn.failed") => "harness_error",
                _ => "harness_event",
            };
            trace
                .event(event_kind, event)
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        "result" => {
            if let Some(counts) = value.get("usage") {
                let count = |key: &str| counts.get(key).and_then(Value::as_u64);
                usage.input_tokens = count("input_tokens").unwrap_or(usage.input_tokens);
                usage.output_tokens = count("output_tokens").unwrap_or(usage.output_tokens);
                usage.reasoning_tokens =
                    count("reasoning_tokens").unwrap_or(usage.reasoning_tokens);
                usage.total_tokens = count("total_tokens").unwrap_or(usage.total_tokens);
            }
            let kind = if value.get("status").and_then(Value::as_str) == Some("completed") {
                "message"
            } else {
                "harness_error"
            };
            trace
                .event(kind, value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        "turn.failed" | "error" => {
            trace
                .event("harness_error", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        _ => {
            trace
                .event("harness_event", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
    }
    Ok(())
}

/// Adds one `model.call` to the per-model usage.
fn count_model_call(usage: &mut UsageReport, payload: &Value) {
    let model = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let counts = payload.get("usage").unwrap_or(&Value::Null);
    let count = |key: &str| counts.get(key).and_then(Value::as_u64).unwrap_or(0);
    let entry = usage.by_model.entry(model).or_default();
    entry.calls += 1;
    entry.input_tokens += count("input_tokens");
    entry.output_tokens += count("output_tokens");
    entry.total_tokens += count("total_tokens");
}

fn record_claude_event(
    trace: &mut TraceWriter,
    value: &Value,
    usage: &mut UsageReport,
) -> Result<(), String> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    match kind {
        "assistant" | "user" => {
            let content = value
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(Value::as_array);
            if let Some(content) = content {
                for block in content {
                    let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
                    let event_kind = match block_type {
                        "text" => "message",
                        "tool_use" => "tool_call",
                        "tool_result" => "tool_result",
                        _ => "harness_event",
                    };
                    trace
                        .event(event_kind, block.clone())
                        .map_err(|error| format!("trace write failed: {error}"))?;
                }
            }
        }
        "result" => {
            if let Some(counts) = value.get("usage") {
                usage.input_tokens = counts
                    .get("input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.input_tokens);
                usage.output_tokens = counts
                    .get("output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(usage.output_tokens);
            }
            // Claude estimates cost with Anthropic pricing even though this run is
            // routed to NIM's free development tier. Keep the estimate in the
            // trace's `result` event; the summary reports the actual NIM cost.
            trace
                .event("result", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        "system" => {
            trace
                .event("harness_init", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
        _ => {
            trace
                .event("harness_event", value.clone())
                .map_err(|error| format!("trace write failed: {error}"))?;
        }
    }
    Ok(())
}

/// Claude Code resolves a project from the nearest git repository. Give every
/// fixture its own repository so tools stay inside the workspace.
fn init_git(dir: &Path) -> bool {
    Command::new("git")
        .args(["init", "--quiet"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn copy_dir(source: &Path, destination: &Path) -> Result<(), String> {
    if !source.is_dir() {
        return Err(format!("fixture is not a directory: {}", source.display()));
    }
    for entry in std::fs::read_dir(source)
        .map_err(|error| format!("could not read {}: {error}", source.display()))?
    {
        let entry = entry.map_err(|error| format!("could not read fixture entry: {error}"))?;
        let target = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("could not read fixture type: {error}"))?;
        if file_type.is_dir() {
            std::fs::create_dir_all(&target)
                .map_err(|error| format!("could not create {}: {error}", target.display()))?;
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)
                .map_err(|error| format!("could not copy {}: {error}", target.display()))?;
        }
    }
    Ok(())
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        let mut output: String = text.chars().take(limit).collect();
        output.push_str("... <truncated>");
        output
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Aggregate every `summary.json` under `out_dir` into a Markdown report.
pub fn write_report(out_dir: &Path, markdown_path: &Path) -> Result<usize, String> {
    let mut summaries = Vec::new();
    let entries = std::fs::read_dir(out_dir)
        .map_err(|error| format!("could not read {}: {error}", out_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read run directory: {error}"))?;
        let summary_path = entry.path().join("summary.json");
        if summary_path.is_file() {
            summaries.push(read_summary(&summary_path)?);
        }
    }
    // Re-runs create new directories. The report shows the latest run per
    // (task, harness) so a fixed task does not appear twice.
    let mut latest: BTreeMap<(String, String), RunSummary> = BTreeMap::new();
    for summary in summaries {
        let key = (summary.task_id.clone(), summary.harness.clone());
        match latest.get(&key) {
            Some(existing) if existing.started_unix_ms >= summary.started_unix_ms => {}
            _ => {
                latest.insert(key, summary);
            }
        }
    }
    let mut summaries: Vec<RunSummary> = latest.into_values().collect();
    summaries.sort_by(|left, right| {
        left.task_id
            .cmp(&right.task_id)
            .then_with(|| left.harness.cmp(&right.harness))
    });
    if summaries.is_empty() {
        return Err(format!("no run summaries under {}", out_dir.display()));
    }

    let mut markdown = String::new();
    markdown.push_str("# Harness Lab report\n\n");
    let mut sandboxes = std::collections::BTreeSet::new();
    for summary in &summaries {
        sandboxes.insert(summary.sandbox.clone());
    }
    markdown.push_str(&format!(
        "Model: `{}`. Codex sandbox: {}. Runs: {} ({} passed).\n\n",
        summaries
            .first()
            .map(|summary| summary.model.as_str())
            .unwrap_or("unknown"),
        sandboxes.into_iter().collect::<Vec<_>>().join(", "),
        summaries.len(),
        summaries.iter().filter(|summary| summary.passed).count(),
    ));

    markdown.push_str("## By harness\n\n");
    markdown
        .push_str("| Harness | Tasks | Passed | Pass rate | Median | Total tokens | Cost USD |\n");
    markdown.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
    let mut by_harness: BTreeMap<&str, Vec<&RunSummary>> = BTreeMap::new();
    for summary in &summaries {
        by_harness
            .entry(summary.harness.as_str())
            .or_default()
            .push(summary);
    }
    for (harness, runs) in &by_harness {
        let passed = runs.iter().filter(|summary| summary.passed).count();
        let mut durations: Vec<u64> = runs.iter().map(|summary| summary.duration_ms).collect();
        durations.sort_unstable();
        let median = durations
            .get(durations.len() / 2)
            .copied()
            .unwrap_or_default();
        let tokens: u64 = runs.iter().map(|summary| summary.usage.total_tokens).sum();
        let cost: f64 = runs.iter().map(|summary| summary.usage.cost_usd).sum();
        markdown.push_str(&format!(
            "| {harness} | {} | {passed} | {:.0}% | {:.1}s | {tokens} | {cost:.4} |\n",
            runs.len(),
            100.0 * passed as f64 / runs.len() as f64,
            median as f64 / 1000.0,
        ));
    }
    markdown.push('\n');

    markdown.push_str("## Runs\n\n");
    markdown.push_str(
        "| Task | Title | Harness | Pass | Duration | Input | Output | Cost USD | Verification |\n",
    );
    markdown.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for summary in &summaries {
        markdown.push_str(&format!(
            "| {} | {} | {} | {} | {:.2}s | {} | {} | {:.4} | {} |\n",
            summary.task_id,
            summary.task_title,
            summary.harness,
            if summary.passed { "yes" } else { "no" },
            summary.duration_ms as f64 / 1000.0,
            summary.usage.input_tokens,
            summary.usage.output_tokens,
            summary.usage.cost_usd,
            if summary.verification.passed {
                "pass"
            } else {
                "fail"
            },
        ));
    }

    markdown.push_str("\n## Gateway translations\n\n");
    let mut translation_counts = BTreeMap::new();
    for summary in &summaries {
        let Some(log) = &summary.gateway_log else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(log) else {
            continue;
        };
        for line in text.lines() {
            if let Ok(value) = serde_json::from_str::<Value>(line)
                && let Some(protocol) = value.get("protocol").and_then(Value::as_str)
            {
                *translation_counts
                    .entry(protocol.to_string())
                    .or_insert(0usize) += 1;
            }
        }
    }
    if translation_counts.is_empty() {
        markdown.push_str("No gateway requests were recorded.\n");
    } else {
        for (protocol, count) in translation_counts {
            markdown.push_str(&format!("- {protocol}: {count} translated request(s)\n"));
        }
    }

    let mut by_model: BTreeMap<&str, crate::trace::ModelUsage> = BTreeMap::new();
    for summary in &summaries {
        for (model, usage) in &summary.usage.by_model {
            let entry = by_model.entry(model.as_str()).or_default();
            entry.calls += usage.calls;
            entry.input_tokens += usage.input_tokens;
            entry.output_tokens += usage.output_tokens;
            entry.total_tokens += usage.total_tokens;
        }
    }
    if !by_model.is_empty() {
        markdown.push_str("\n## Tokens by model\n\n| Model | Calls | Input | Output | Total |\n| --- | ---: | ---: | ---: | ---: |\n");
        for (model, usage) in &by_model {
            markdown.push_str(&format!(
                "| {model} | {} | {} | {} | {} |\n",
                usage.calls, usage.input_tokens, usage.output_tokens, usage.total_tokens
            ));
        }
    }

    let failures: Vec<&RunSummary> = summaries.iter().filter(|summary| !summary.passed).collect();
    if !failures.is_empty() {
        markdown.push_str("\n## Failures\n\n");
        for summary in failures {
            markdown.push_str(&format!(
                "- {} / {}: verification={} exit={:?} timed_out={}\n",
                summary.task_id,
                summary.harness,
                summary.verification.passed,
                summary.exit_code,
                summary.timed_out
            ));
        }
    }

    if let Some(parent) = markdown_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    std::fs::write(markdown_path, markdown)
        .map_err(|error| format!("could not write {}: {error}", markdown_path.display()))?;
    Ok(summaries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_calls_are_counted_per_model() {
        let mut usage = UsageReport::default();
        for (model, total) in [("nim:a", 10), ("nim:b", 5), ("nim:a", 7)] {
            count_model_call(
                &mut usage,
                &serde_json::json!({"model": model, "usage": {"input_tokens": total - 1, "output_tokens": 1, "total_tokens": total}}),
            );
        }
        assert_eq!(usage.by_model["nim:a"].calls, 2);
        assert_eq!(usage.by_model["nim:a"].total_tokens, 17);
        assert_eq!(usage.by_model["nim:b"].output_tokens, 1);
    }

    #[test]
    fn model_calls_are_counted_from_the_exec_stream() {
        let path =
            std::env::temp_dir().join(format!("ram-harness-models-{}.jsonl", std::process::id()));
        let mut trace = TraceWriter::create(&path, Redactor::default()).expect("trace");
        let line = serde_json::json!({"type": "event", "session_id": "s", "event": {
            "kind": "model.call", "seq": 3,
            "payload": {"model": "nim:x", "usage": {"input_tokens": 9, "output_tokens": 1, "total_tokens": 10}}}});
        let usage = record_stream(&mut trace, Harness::ramharness, &line.to_string(), "", "x")
            .expect("record");
        assert_eq!(usage.by_model["nim:x"].calls, 1);
        assert_eq!(usage.by_model["nim:x"].total_tokens, 10);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn deltas_do_not_push_the_turn_end_past_the_cap() {
        let path =
            std::env::temp_dir().join(format!("ram-harness-deltas-{}.jsonl", std::process::id()));
        let mut trace = TraceWriter::create(&path, Redactor::default()).expect("trace");
        let delta = serde_json::json!({"type": "event", "event": {"kind": "item.delta",
            "payload": {"delta": "x"}}})
        .to_string();
        let mut stdout = vec![delta; 3_000];
        stdout.push(
            serde_json::json!({"type": "event", "event": {"kind": "model.call",
                "payload": {"model": "nim:x", "usage": {"total_tokens": 5}}}})
            .to_string(),
        );
        stdout.push(
            serde_json::json!({"type": "result", "status": "completed", "message": "ok",
                "usage": {"input_tokens": 4, "output_tokens": 1, "total_tokens": 5}})
            .to_string(),
        );
        let usage = record_stream(&mut trace, Harness::ramharness, &stdout.join("\n"), "", "x")
            .expect("record");
        drop(trace);
        let text = std::fs::read_to_string(&path).expect("read");
        let _ = std::fs::remove_file(&path);
        assert_eq!(usage.by_model["nim:x"].total_tokens, 5);
        assert_eq!(usage.input_tokens, 4);
        assert!(!text.contains("item.delta"), "deltas were written");
    }

    #[test]
    fn actor_ndjson_yields_usage_and_trace_kinds() {
        let path =
            std::env::temp_dir().join(format!("ram-harness-actor-{}.jsonl", std::process::id()));
        let mut trace = TraceWriter::create(&path, Redactor::default()).expect("trace");
        let mut usage = UsageReport::default();
        let lines = [
            json!({"type": "session", "session_id": "s"}),
            json!({"type": "event", "event": {"kind": "tool.started", "payload": {}}}),
            json!({"type": "result", "status": "completed", "message": "ok",
                   "usage": {"input_tokens": 120, "output_tokens": 30, "total_tokens": 150}}),
        ];
        for line in &lines {
            record_codex_event(&mut trace, line, &mut usage).expect("record");
        }
        trace.finish().expect("finish");
        let text = std::fs::read_to_string(&path).expect("read trace");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            (usage.input_tokens, usage.output_tokens, usage.total_tokens),
            (120, 30, 150)
        );
        assert!(text.contains("\"tool_call\""), "{text}");
        assert!(text.contains("\"message\""), "{text}");
    }
}
