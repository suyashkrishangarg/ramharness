//! `evolve`: the self-improvement loop (ADR 0024).
//!
//! A harness variant (profile changes as data) is scored on a training
//! suite. A meta-agent (ramharness itself, on a proposer model) reads a
//! digest of the failures, the current variant and every earlier candidate
//! with its score, and writes a new candidate. A candidate that beats the
//! current best on training is scored on a held-out suite and promoted only
//! if it is not worse there. Every candidate, digest, score and decision is
//! kept under the output folder, so the history is the proposer's memory and
//! the audit trail.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::Task;
use crate::runner::Harness;
use crate::{BatchResult, Context, absolute, flag, run_batch};

/// One suite's score for one candidate.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Score {
    pub passed: usize,
    pub runs: usize,
    pub tokens: u64,
    pub seconds: f64,
    pub failed: Vec<String>,
}

impl Score {
    /// More passes wins; at equal passes, at least 10% fewer tokens wins.
    pub fn beats(&self, other: &Score) -> bool {
        self.passed > other.passed
            || (self.passed == other.passed
                && other.tokens > 0
                && (self.tokens as f64) < other.tokens as f64 * 0.9)
    }
}

/// One candidate's record in `history.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub parent: Option<String>,
    pub file: String,
    pub rationale: String,
    pub train: Option<Score>,
    pub holdout: Option<Score>,
    pub decision: String,
}

struct Settings {
    harness: Harness,
    provider: String,
    model: String,
    proposer_provider: String,
    proposer_model: String,
    train: Vec<Task>,
    holdout: Vec<Task>,
    rounds: usize,
    iterations: usize,
    jobs: usize,
    retries: usize,
    out: PathBuf,
    codex: PathBuf,
    /// Keep going after training is perfect, to cut tokens (`--cost`).
    cost: bool,
}

pub fn evolve_command(args: &[String]) -> Result<(), String> {
    let manifest =
        PathBuf::from(flag(args, "--manifest").unwrap_or_else(|| crate::DEFAULT_MANIFEST.into()));
    let context = Context::load(&manifest)?;
    let pick = |name: &str| -> Result<Vec<Task>, String> {
        let list = flag(args, name).ok_or_else(|| format!("{name} ID,ID,... is required"))?;
        list.split(',')
            .map(str::trim)
            .map(|id| {
                context
                    .manifest
                    .tasks
                    .iter()
                    .find(|task| task.id == id)
                    .cloned()
                    .ok_or_else(|| format!("unknown task {id}"))
            })
            .collect()
    };
    let number = |name: &str, default: usize| -> Result<usize, String> {
        flag(args, name)
            .map(|value| {
                value
                    .parse::<usize>()
                    .map_err(|err| format!("{name}: {err}"))
            })
            .transpose()
            .map(|value| value.unwrap_or(default))
    };
    let out = absolute(Path::new(
        &flag(args, "--out").ok_or("--out DIR is required")?,
    ))?;
    let settings = Settings {
        harness: Harness::ramharness,
        provider: flag(args, "--provider").unwrap_or_else(|| "nim".into()),
        model: flag(args, "--model").ok_or("--model is required")?,
        proposer_provider: flag(args, "--proposer-provider").unwrap_or_else(|| "nim".into()),
        proposer_model: flag(args, "--proposer-model").ok_or("--proposer-model is required")?,
        train: pick("--train")?,
        holdout: pick("--holdout")?,
        rounds: number("--rounds", 1)?.max(1),
        iterations: number("--iterations", 3)?,
        jobs: number("--jobs", 2)?.max(1),
        retries: number("--retries", 2)?,
        out,
        codex: context.codex_exe.clone(),
        cost: args.iter().any(|arg| arg == "--cost"),
    };
    if settings
        .train
        .iter()
        .any(|t| settings.holdout.iter().any(|h| h.id == t.id))
    {
        return Err("--train and --holdout must not share tasks".into());
    }
    std::fs::create_dir_all(settings.out.join("candidates"))
        .map_err(|err| format!("{}: {err}", settings.out.display()))?;

    // The starting point: an empty variant unless --base names one.
    let base_text = match flag(args, "--base") {
        Some(path) => std::fs::read_to_string(&path).map_err(|err| format!("{path}: {err}"))?,
        None => "{\"schema\": \"ramharness.variant.v1\", \"name\": \"base\"}".to_string(),
    };
    let base_file = settings.out.join("candidates/c0.json");
    write(&base_file, &base_text)?;
    check_variant(&settings.codex, &base_file)?;

    let mut history: Vec<Candidate> = Vec::new();
    let mut best = Candidate {
        id: "c0".into(),
        parent: None,
        file: base_file.display().to_string(),
        rationale: "starting variant".into(),
        train: None,
        holdout: None,
        decision: "baseline".into(),
    };
    println!("evolve: scoring the baseline");
    best.train = Some(score(
        &context,
        &settings,
        &base_file,
        &settings.train,
        "c0-train",
    )?);
    best.holdout = Some(score(
        &context,
        &settings,
        &base_file,
        &settings.holdout,
        "c0-holdout",
    )?);
    report_line(&best);
    history.push(best.clone());
    save_history(&settings.out, &history)?;

    for iteration in 1..=settings.iterations {
        let id = format!("c{iteration}");
        let train_best = best.train.clone().unwrap_or_default();
        if train_best.failed.is_empty() && !settings.cost {
            println!("evolve: the best variant passes every training run; stopping");
            break;
        }
        let dir = settings.out.join(format!("iter-{iteration}"));
        std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let brief = failure_brief(
            &settings.out.join(format!("{}-train", best.id)),
            &train_best,
        );
        write(&dir.join("brief.md"), &brief)?;
        write(&dir.join("schema.md"), SCHEMA_DOC)?;
        std::fs::copy(&best.file, dir.join("current.json"))
            .map_err(|err| format!("copy current: {err}"))?;
        write(
            &dir.join("history.json"),
            &serde_json::to_string_pretty(&history).unwrap_or_default(),
        )?;
        println!("evolve: iteration {iteration}: asking the proposer");
        let candidate_file = settings.out.join(format!("candidates/{id}.json"));
        let rationale = match propose(&settings, &dir, &candidate_file) {
            Ok(rationale) => rationale,
            Err(err) => {
                println!("evolve: iteration {iteration}: no valid candidate ({err})");
                history.push(Candidate {
                    id,
                    parent: Some(best.id.clone()),
                    file: candidate_file.display().to_string(),
                    rationale: String::new(),
                    train: None,
                    holdout: None,
                    decision: format!("invalid: {err}"),
                });
                save_history(&settings.out, &history)?;
                continue;
            }
        };
        let mut candidate = Candidate {
            id: id.clone(),
            parent: Some(best.id.clone()),
            file: candidate_file.display().to_string(),
            rationale,
            train: None,
            holdout: None,
            decision: String::new(),
        };
        let train = score(
            &context,
            &settings,
            &candidate_file,
            &settings.train,
            &format!("{id}-train"),
        )?;
        candidate.decision = if train.beats(&train_best) {
            let holdout = score(
                &context,
                &settings,
                &candidate_file,
                &settings.holdout,
                &format!("{id}-holdout"),
            )?;
            let held = best.holdout.clone().unwrap_or_default();
            let decision = if holdout.passed >= held.passed {
                "promoted".to_string()
            } else {
                format!(
                    "rejected: held-out {}/{} below the best's {}/{}",
                    holdout.passed, holdout.runs, held.passed, held.runs
                )
            };
            candidate.holdout = Some(holdout);
            decision
        } else {
            format!(
                "rejected: training {}/{} does not beat {}/{}",
                train.passed, train.runs, train_best.passed, train_best.runs
            )
        };
        candidate.train = Some(train);
        report_line(&candidate);
        if candidate.decision == "promoted" {
            best = candidate.clone();
        }
        history.push(candidate);
        save_history(&settings.out, &history)?;
    }

    std::fs::copy(&best.file, settings.out.join("best.json"))
        .map_err(|err| format!("copy best: {err}"))?;
    write(
        &settings.out.join("report.md"),
        &report(&settings, &history, &best),
    )?;
    println!(
        "evolve: best {} ({}); report at {}",
        best.id,
        best.decision,
        settings.out.join("report.md").display()
    );
    Ok(())
}

/// `evolve-brief DIR`: prints the proposer's brief for a scored folder.
pub fn brief_command(args: &[String]) -> Result<(), String> {
    let dir = args.first().ok_or("evolve-brief DIR")?;
    let mut summaries = Vec::new();
    collect_summaries(Path::new(dir), &mut summaries);
    let mut score = Score::default();
    for (_, path) in &summaries {
        if let Ok(summary) = crate::trace::read_summary(path) {
            score.runs += 1;
            score.tokens += summary.usage.total_tokens;
            score.passed += usize::from(summary.passed);
        }
    }
    println!("{}", failure_brief(Path::new(dir), &score));
    Ok(())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|err| format!("{}: {err}", path.display()))
}

fn save_history(out: &Path, history: &[Candidate]) -> Result<(), String> {
    write(
        &out.join("history.json"),
        &serde_json::to_string_pretty(history).map_err(|err| err.to_string())?,
    )
}

fn report_line(candidate: &Candidate) {
    let fmt = |score: &Option<Score>| {
        score.as_ref().map_or("-".to_string(), |s| {
            format!("{}/{} ({} tok)", s.passed, s.runs, s.tokens)
        })
    };
    println!(
        "evolve: {} train {} held-out {}: {}",
        candidate.id,
        fmt(&candidate.train),
        fmt(&candidate.holdout),
        candidate.decision
    );
}

/// Runs `tasks` `rounds` times with the variant and adds up the results.
fn score(
    context: &Context,
    settings: &Settings,
    variant: &Path,
    tasks: &[Task],
    label: &str,
) -> Result<Score, String> {
    let mut total = Score::default();
    let started = std::time::Instant::now();
    for round in 1..=settings.rounds {
        let out = settings.out.join(label).join(format!("r{round}"));
        let args: Vec<String> = [
            "--provider",
            &settings.provider,
            "--model",
            &settings.model,
            "--variant",
            &variant.display().to_string(),
            "--out",
            &out.display().to_string(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let results: Vec<BatchResult> = run_batch(
            context,
            settings.harness,
            tasks,
            settings.jobs,
            settings.retries,
            Duration::from_secs(30),
            &args,
        );
        for (_, id, result) in results {
            total.runs += 1;
            match result {
                Ok(summary) => {
                    total.tokens += summary.usage.total_tokens;
                    if summary.passed {
                        total.passed += 1;
                    } else {
                        total.failed.push(format!("{id}@r{round}"));
                    }
                }
                Err(_) => total.failed.push(format!("{id}@r{round}")),
            }
        }
    }
    total.seconds = started.elapsed().as_secs_f64();
    Ok(total)
}

/// What the proposer reads about each failed run: the task, what the
/// verifier said, and the agent's last tool steps.
fn failure_brief(train_dir: &Path, score: &Score) -> String {
    let mut text = format!(
        "# Failures of the current variant\n\nTraining score: {}/{} runs passed, {} tokens.\n",
        score.passed, score.runs, score.tokens
    );
    let mut summaries = Vec::new();
    collect_summaries(train_dir, &mut summaries);
    summaries.sort_by(|a, b| a.0.cmp(&b.0));
    let runs: Vec<_> = summaries
        .iter()
        .filter_map(|(_, path)| crate::trace::read_summary(path).ok())
        .collect();
    text.push_str(
        "\n| Task | Passed | Tokens | Model steps | Seconds |\n| --- | --- | --- | --- | --- |\n",
    );
    for run in &runs {
        let steps = last_steps(Path::new(&run.trace_path), usize::MAX)
            .iter()
            .filter(|step| step.starts_with("model step"))
            .count();
        text.push_str(&format!(
            "| {} | {} | {} | {} | {:.0} |\n",
            run.task_id,
            if run.passed { "yes" } else { "no" },
            run.usage.total_tokens,
            steps,
            run.duration_ms as f64 / 1000.0
        ));
    }
    let mut first_calls: Vec<u64> = runs
        .iter()
        .filter_map(|run| first_call_input(Path::new(&run.trace_path)))
        .collect();
    if !first_calls.is_empty() {
        first_calls.sort_unstable();
        let median = first_calls[first_calls.len() / 2];
        let steps: Vec<usize> = runs
            .iter()
            .map(|run| {
                last_steps(Path::new(&run.trace_path), usize::MAX)
                    .iter()
                    .filter(|step| step.starts_with("model step"))
                    .count()
            })
            .collect();
        let mean_steps = steps.iter().sum::<usize>() as f64 / steps.len().max(1) as f64;
        text.push_str(&format!(
            "\nFixed cost: the first model call of a run reads a median of {median} input tokens \
             (system prompt, rules, lessons, tool schemas and the task), and every later call \
             reads them again. Runs average {mean_steps:.1} model steps, so each 100 tokens of \
             rules or descriptions costs about {:.0} tokens per run. Removing or shortening text \
             saves as much as adding it costs.\n",
            100.0 * mean_steps
        ));
    }
    if runs.iter().all(|run| run.passed) {
        text.push_str(
            "\nEvery run passed. The goal now is cost: the same passes with fewer tokens and \
             steps. The most expensive runs:\n",
        );
        let mut costly: Vec<_> = runs.iter().collect();
        costly.sort_by_key(|run| std::cmp::Reverse(run.usage.total_tokens));
        for run in costly.into_iter().take(2) {
            text.push_str(&format!(
                "\n## Task {} — {} (passed, {} tokens)\n\nPrompt: {}\n\nSteps:\n",
                run.task_id, run.task_title, run.usage.total_tokens, run.prompt
            ));
            for step in last_steps(Path::new(&run.trace_path), 20) {
                text.push_str(&format!("- {step}\n"));
            }
        }
    }
    for summary in runs {
        if summary.passed {
            continue;
        }
        text.push_str(&format!(
            "\n## Task {} — {}\n\nPrompt: {}\n\nVerifier (exit {:?}): {}\n",
            summary.task_id,
            summary.task_title,
            summary.prompt,
            summary.verification.exit_code,
            clip(summary.verification.output.trim(), 500)
        ));
        if summary.timed_out {
            text.push_str("\nThe run timed out.\n");
        }
        if let Some(error) = &summary.error {
            text.push_str(&format!("\nHarness error: {}\n", clip(error, 300)));
        }
        text.push_str("\nLast steps:\n");
        for step in last_steps(Path::new(&summary.trace_path), 14) {
            text.push_str(&format!("- {step}\n"));
        }
    }
    text
}

/// Input tokens of the first `model.call` in a trace: the fixed prompt cost.
fn first_call_input(trace: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(trace).ok()?;
    text.lines().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        let data = value.get("data")?;
        if data.get("kind").and_then(Value::as_str) != Some("model.call") {
            return None;
        }
        data.pointer("/payload/usage/input_tokens")
            .and_then(Value::as_u64)
    })
}

fn collect_summaries(dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_summaries(&path, out);
        } else if path.file_name().is_some_and(|name| name == "summary.json") {
            out.push((path.display().to_string(), path));
        }
    }
}

/// The agent's steps from a trace, condensed and newest last: each model
/// call (its text and tool calls), each tool result, and the final message.
/// Streaming deltas and bookkeeping events are left out.
fn last_steps(trace: &Path, keep: usize) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(trace) else {
        return Vec::new();
    };
    let steps: Vec<String> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|event| step_line(event.get("data")?))
        .collect();
    let skip = steps.len().saturating_sub(keep);
    steps.into_iter().skip(skip).collect()
}

fn step_line(data: &Value) -> Option<String> {
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    if data.get("type").and_then(Value::as_str) == Some("result") {
        return Some(format!(
            "final reply: {}",
            clip(&text(data.get("message")), 300)
        ));
    }
    let payload = data.get("payload")?;
    match data.get("kind")?.as_str()? {
        "model.call" => {
            let calls: Vec<String> = payload
                .get("tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|call| {
                    format!(
                        "{}({})",
                        text(call.get("name")),
                        clip(&text(call.get("arguments")), 200)
                    )
                })
                .collect();
            let said = text(payload.get("text"));
            let mut line = format!("model step {}:", payload.get("step")?);
            if !said.is_empty() {
                line.push_str(&format!(" says {:?}", clip(&said, 200)));
            }
            if calls.is_empty() {
                line.push_str(" no tool call");
            } else {
                line.push_str(&format!(" calls {}", calls.join(", ")));
            }
            Some(line)
        }
        kind @ ("tool.completed" | "tool.failed" | "tool.denied") => {
            let output = text(payload.get("output"));
            // The meter line is the harness's, not the tool's.
            let output = output.split("\n[meter]").next().unwrap_or("").trim();
            let label = match kind {
                "tool.completed" => "result",
                "tool.failed" => "FAILED",
                _ => "DENIED",
            };
            Some(format!("  {label}: {}", clip(output, 260)))
        }
        "context.note" => Some(format!(
            "  note: {}",
            clip(&text(payload.get("message")), 200)
        )),
        _ => None,
    }
}

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit).collect();
    format!("{head}…")
}

fn check_variant(codex: &Path, file: &Path) -> Result<(), String> {
    let output = Command::new(codex)
        .arg("variant-check")
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("variant-check did not start: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Asks the meta-agent for a candidate; one retry with the error when the
/// file is missing or invalid. Returns the candidate's rationale.
fn propose(settings: &Settings, dir: &Path, candidate_file: &Path) -> Result<String, String> {
    let mut feedback = String::new();
    for attempt in 1..=2 {
        let prompt = format!("{PROPOSER_PROMPT}{feedback}");
        let output = Command::new(&settings.codex)
            .args(["exec", "--json", "--provider", &settings.proposer_provider])
            .args([
                "--model",
                &settings.proposer_model,
                "--sandbox",
                "workspace-write",
            ])
            .arg("-C")
            .arg(dir)
            .arg(&prompt)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| format!("the proposer did not start: {err}"))?;
        write(
            &dir.join(format!("proposer-{attempt}.jsonl")),
            &String::from_utf8_lossy(&output.stdout),
        )?;
        let written = dir.join("candidate.json");
        let problem = if !written.is_file() {
            "candidate.json was not written".to_string()
        } else {
            match check_variant(&settings.codex, &written) {
                Ok(()) => {
                    std::fs::copy(&written, candidate_file)
                        .map_err(|err| format!("copy candidate: {err}"))?;
                    let rationale = std::fs::read_to_string(&written)
                        .ok()
                        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                        .and_then(|value| value.get("rationale")?.as_str().map(str::to_string))
                        .unwrap_or_default();
                    return Ok(rationale);
                }
                Err(err) => err,
            }
        };
        feedback = format!(
            "\n\nYour previous attempt failed: {problem}. Fix candidate.json so `ramharness variant-check` accepts it."
        );
    }
    Err("the proposer gave no valid candidate in two attempts".into())
}

fn report(settings: &Settings, history: &[Candidate], best: &Candidate) -> String {
    let fmt = |score: &Option<Score>| {
        score.as_ref().map_or("-".to_string(), |s| {
            format!(
                "{}/{} · {} tok · {:.0} s",
                s.passed, s.runs, s.tokens, s.seconds
            )
        })
    };
    let mut text = format!(
        "# Evolve report\n\nTarget: `{}:{}`. Proposer: `{}:{}`. Rounds per task: {}.\n\nTraining tasks: {}. Held-out tasks: {}.\n\n| Candidate | Parent | Training | Held-out | Decision |\n| --- | --- | --- | --- | --- |\n",
        settings.provider,
        settings.model,
        settings.proposer_provider,
        settings.proposer_model,
        settings.rounds,
        ids(&settings.train),
        ids(&settings.holdout),
    );
    for candidate in history {
        text.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            candidate.id,
            candidate.parent.as_deref().unwrap_or("-"),
            fmt(&candidate.train),
            fmt(&candidate.holdout),
            candidate.decision.replace('|', "/")
        ));
    }
    text.push_str(&format!("\nBest: `{}` ({}).\n", best.id, best.file));
    for candidate in history.iter().filter(|c| !c.rationale.is_empty()) {
        text.push_str(&format!(
            "\n**{} rationale:** {}\n",
            candidate.id, candidate.rationale
        ));
    }
    text
}

fn ids(tasks: &[Task]) -> String {
    tasks
        .iter()
        .map(|t| t.id.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

const PROPOSER_PROMPT: &str = "You improve an AI coding-agent harness. Its behaviour is set by a \
variant file. Read brief.md (the failures of the current variant on training tasks, with the \
verifier's output and the agent's last steps), schema.md (what a variant can change), \
current.json (the current variant) and history.json (every earlier candidate, its rationale \
and its scores). Find the causes behind the failures and write candidate.json: the current \
variant changed to fix those causes. Prefer general rules and lessons that would help on \
unseen tasks over hints about these exact tasks; never quote task answers. Change only what \
the evidence supports, and do not repeat a change history.json shows did not help. Put a \
short explanation in its rationale field. Write candidate.json with the edit tool (empty \
old_string creates the file), then reply with one line saying what you changed. If every run \
passed, aim at cost instead: fewer tokens and steps (shorter rules, fewer or tighter tool \
descriptions, disabled tools nobody needs) without risking correctness.";

const SCHEMA_DOC: &str = r#"# Variant schema (ramharness.variant.v1)

A JSON object; every field is optional; unknown fields are refused.

- schema: "ramharness.variant.v1"
- name: short name
- rationale: why this variant (a few sentences)
- rules: list of working rules appended to the agent's system prompt (max 20 rules and lessons together, 600 characters each)
- lessons: list of lessons from earlier runs, appended under "Lessons from earlier runs of this harness"
- tool_descriptions: object, tool name -> replacement description. Tools: read, glob, grep, list_dir, edit, apply_patch, pwsh (or bash), forget, job_output, job_stop
- disabled_tools: list of tool names to remove (not all)
- max_steps: model calls per turn, 4..=200 (default 60)
- meter: bool, the per-step meter line (default true)
- clear_tool_outputs_at: 0..=0.95 share of the context window at which old tool outputs are cleared; 0 = off (default 0.6)
- compact_at: 0..=0.95 share at which the context is summarized; 0 = off (default 0.85)
- keep_recent_steps: 0..=20 (default 3)
- max_output_share: 0.02..=0.5 largest share of the window one tool output may take (default 0.25)

The agent's built-in rules already say: read before edit; edit for small changes, apply_patch for
multi-file changes; grep/glob to search; the shell for running programs, deleting/moving/copying
and git; independent calls together; check the work; keep the final reply short. `edit` with an
empty old_string creates a missing file. The shell on this host is Windows PowerShell 5.1
(`>` writes UTF-16; Set-Content defaults to the ANSI code page).
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn score(passed: usize, tokens: u64) -> Score {
        Score {
            passed,
            runs: 10,
            tokens,
            ..Score::default()
        }
    }

    #[test]
    fn the_first_call_input_is_the_fixed_cost() {
        let path =
            std::env::temp_dir().join(format!("ram-evolve-first-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            [
                r#"{"kind":"harness_event","data":{"kind":"turn.started","payload":{}}}"#,
                r#"{"kind":"harness_event","data":{"kind":"model.call","payload":{"usage":{"input_tokens":2600}}}}"#,
                r#"{"kind":"harness_event","data":{"kind":"model.call","payload":{"usage":{"input_tokens":5100}}}}"#,
            ]
            .join("\n"),
        )
        .expect("write");
        assert_eq!(first_call_input(&path), Some(2600));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn more_passes_win_and_ties_need_ten_percent_fewer_tokens() {
        assert!(score(6, 900).beats(&score(5, 100)));
        assert!(!score(5, 100).beats(&score(6, 900)));
        assert!(score(5, 890).beats(&score(5, 1000)));
        assert!(!score(5, 950).beats(&score(5, 1000)));
        assert!(!score(5, 1000).beats(&score(5, 1000)));
    }

    #[test]
    fn last_steps_condense_the_trace_and_keep_the_newest() {
        let dir = std::env::temp_dir().join(format!("evolve-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let trace = dir.join("trace.jsonl");
        let lines = [
            r#"{"kind":"run_start","data":{"taskId":"0001"}}"#,
            r#"{"kind":"harness_event","data":{"kind":"model.call","payload":{"step":1,"text":"","tool_calls":[{"name":"read","arguments":"{\"path\":\"a.txt\"}"}]}}}"#,
            r#"{"kind":"tool_result","data":{"kind":"tool.completed","payload":{"output":"hello\n[meter] step 1/60"}}}"#,
            r#"{"kind":"tool_result","data":{"kind":"tool.failed","payload":{"output":"not_found: x"}}}"#,
            r#"{"kind":"harness_event","data":{"kind":"item.delta","payload":{"delta":"Do"}}}"#,
            r#"{"kind":"harness_event","data":{"kind":"model.call","payload":{"step":2,"text":"Done.","tool_calls":[]}}}"#,
            r#"{"kind":"message","data":{"type":"result","message":"Done."}}"#,
        ];
        std::fs::write(&trace, lines.join("\n")).expect("trace");
        let steps = last_steps(&trace, 3);
        assert_eq!(
            steps,
            vec![
                "  FAILED: not_found: x",
                "model step 2: says \"Done.\" no tool call",
                "final reply: Done.",
            ]
        );
        let all = last_steps(&trace, 10);
        assert_eq!(all[1], "  result: hello");
        assert_eq!(all[0], r#"model step 1: calls read({"path":"a.txt"})"#);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
