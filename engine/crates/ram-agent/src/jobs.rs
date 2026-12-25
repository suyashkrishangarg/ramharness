//! Background jobs: tool calls that keep running while the model works on
//! (ADR 0022).
//!
//! A call with `"run_in_background": true` goes through the policy, the
//! checkpoint and the durable `tool.started` record like any other call,
//! then runs here instead of in the step's batch. Its result answers
//! `job_output`, which is logged like every tool result, so what the model
//! reads stays in the log. Jobs belong to the session: they outlive the turn
//! that started them and stop when the session's provider is dropped.

use std::future::Future;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use ram_core::ToolStatus;
use ram_sandbox::CancelToken;
use serde_json::Value;
use serde_json::json;
use tokio::sync::Notify;

use crate::model::ToolSchema;

/// The argument that sends a call to the background.
pub const BACKGROUND_ARG: &str = "run_in_background";
/// The argument that streams a background command's lines to the model
/// (Claude Code's Monitor).
pub const MONITOR_ARG: &str = "monitor";

/// The most lines of one watched job in one note; older ones are counted.
const MAX_WATCH_LINES: usize = 100;
/// A line longer than this is cut.
const MAX_WATCH_LINE: usize = 2_000;

/// Reads a job's output after an offset: `(text, new total, dropped)`.
pub type WatchRead = Box<dyn Fn(u64) -> Option<(String, u64, u64)> + Send>;

/// A watched job's reader and how far it was read.
struct Watch {
    read: WatchRead,
    offset: u64,
    /// The start of a line not yet ended.
    partial: String,
}
pub const JOB_OUTPUT_TOOL: &str = "job_output";
pub const JOB_STOP_TOOL: &str = "job_stop";
pub const JOB_INPUT_TOOL: &str = "job_input";
/// The argument that starts a command in the background with its input open.
pub const INTERACTIVE_ARG: &str = "interactive";

/// How long to wait for what an interactive command prints.
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// An answer is over when nothing more came for this long.
const ANSWER_QUIET: Duration = Duration::from_millis(400);

/// The longest `job_output` waits in one call.
pub const MAX_WAIT: Duration = Duration::from_secs(600);

/// How a job ended, or that it has not.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Running,
    Done { status: ToolStatus, output: String },
    Stopped,
}

struct Job {
    id: String,
    tool: String,
    summary: String,
    started: Instant,
    ended: Option<Instant>,
    state: State,
    /// Whether the model was told the job ended.
    reported: bool,
    /// Whether the user stopped it and the model has not heard of that.
    by_user: bool,
    stop: Option<Box<dyn FnOnce() + Send>>,
    /// Set for a program that can run on after the session ([`Jobs::leave`]).
    leave: Option<CancelToken>,
    /// The output so far, for a job whose backend streams it.
    peek: Option<Box<dyn Fn() -> Option<String> + Send>>,
    /// Set for a monitored job: its new lines go to the model.
    watch: Option<Watch>,
    /// Set for an interactive job: its input and its output so far.
    input: Option<CancelToken>,
}

#[derive(Default)]
struct Inner {
    next: u32,
    jobs: Vec<Job>,
}

/// The jobs of one session.
#[derive(Default)]
pub struct Jobs {
    inner: Mutex<Inner>,
    changed: Notify,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Jobs")
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        let inner = self
            .inner
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for job in &mut inner.jobs {
            if let Some(stop) = job.stop.take() {
                stop();
            }
        }
    }
}

impl Jobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts `work` as a job; `stop` ends it early. Returns the job id.
    pub fn start(
        self: &Arc<Self>,
        tool: &str,
        summary: &str,
        work: impl Future<Output = (ToolStatus, String)> + Send + 'static,
        stop: impl FnOnce() + Send + 'static,
    ) -> String {
        self.start_with_peek(tool, summary, work, stop, None)
    }

    /// Like [`Self::start`]; `peek` returns the output so far while the job
    /// runs, which `job_output` shows.
    pub fn start_with_peek(
        self: &Arc<Self>,
        tool: &str,
        summary: &str,
        work: impl Future<Output = (ToolStatus, String)> + Send + 'static,
        stop: impl FnOnce() + Send + 'static,
        peek: Option<Box<dyn Fn() -> Option<String> + Send>>,
    ) -> String {
        let id = {
            let mut inner = self.lock();
            inner.next += 1;
            let id = format!("job-{}", inner.next);
            inner.jobs.push(Job {
                id: id.clone(),
                tool: tool.to_string(),
                summary: summary.chars().take(80).collect(),
                started: Instant::now(),
                ended: None,
                state: State::Running,
                reported: false,
                by_user: false,
                stop: Some(Box::new(stop)),
                leave: None,
                peek,
                watch: None,
                input: None,
            });
            id
        };
        let jobs = Arc::downgrade(self);
        let job_id = id.clone();
        tokio::spawn(async move {
            let (status, output) = work.await;
            if let Some(jobs) = jobs.upgrade() {
                {
                    let mut inner = jobs.lock();
                    if let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id)
                        && job.state == State::Running
                    {
                        job.state = State::Done { status, output };
                        job.ended = Some(Instant::now());
                        job.stop = None;
                        job.peek = None;
                    }
                }
                jobs.changed.notify_waiters();
            }
        });
        id
    }

    /// Streams job `id`'s new lines to the model ([`Self::take_watched`]).
    pub fn watch(&self, id: &str, read: WatchRead) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|job| job.id == id) {
            job.watch = Some(Watch {
                read,
                offset: 0,
                partial: String::new(),
            });
        }
    }

    /// Lets [`Self::input`] write to job `id` through `token`.
    pub fn open_input(&self, id: &str, token: CancelToken) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|job| job.id == id) {
            job.input = Some(token);
        }
    }

    /// The shell tool a job runs in, for the policy: what is typed into a
    /// shell can do what a command can.
    pub fn tool(&self, id: &str) -> Option<String> {
        let inner = self.lock();
        let job = inner.jobs.iter().find(|job| job.id == id)?;
        Some(job.tool.clone())
    }

    /// Answers `job_input`: writes to a running interactive job and returns
    /// what it printed since.
    pub async fn input(&self, id: &str, text: &str, close: bool) -> Result<String, String> {
        let token = {
            let inner = self.lock();
            let Some(job) = inner.jobs.iter().find(|job| job.id == id) else {
                return Err(unknown(id));
            };
            if job.state != State::Running {
                return Err(format!(
                    "{id} already ended: {}. Read it with job_output.",
                    state_word(&job.state)
                ));
            }
            job.input.clone().ok_or_else(|| {
                format!(
                    "{id} takes no input.\nRemedy: stop it and start the command again with `{INTERACTIVE_ARG}` set to true."
                )
            })?
        };
        let before = token.tapped_since(0).map_or(0, |(_, total, _)| total);
        let bytes = text.as_bytes().to_vec();
        let writer = token.clone();
        // A command that does not read can block the write.
        let written = tokio::task::spawn_blocking(move || writer.write_input(&bytes, close));
        match tokio::time::timeout(ANSWER_WAIT, written).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => return Err(format!("could not write to {id}: {error}.")),
            Ok(Err(_)) => return Err(format!("could not write to {id}.")),
            Err(_) => return Err(format!("{id} does not read its input now.")),
        }
        Ok(format!("Sent. {}", self.printed(id, &token, before).await))
    }

    /// Waits a moment for what job `id` prints after its first `before`
    /// bytes, until it is quiet again.
    pub async fn printed(&self, id: &str, token: &CancelToken, before: u64) -> String {
        let runs = || self.running().iter().any(|job| job == id);
        let started = Instant::now();
        let mut seen = before;
        let mut last = Instant::now();
        while started.elapsed() < ANSWER_WAIT && runs() {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let total = (token.tapped_since(before)).map_or(before, |(_, total, _)| total);
            if total != seen {
                seen = total;
                last = Instant::now();
            }
            if seen > before && last.elapsed() >= ANSWER_QUIET {
                break;
            }
        }
        let new = (token.tapped_since(before)).map_or(String::new(), |(new, _, _)| new);
        let state = match runs() {
            true => "is running",
            false => "ended; read its result with job_output",
        };
        match new.trim().is_empty() {
            true => format!("{id} {state} and has printed nothing."),
            false => format!("{id} {state}. It printed:\n{}", last_lines(&new, 200)),
        }
    }

    /// The lines watched jobs printed since the last call, as one note;
    /// `None` when there are none. A line is given once it ends; a job's
    /// unended last line comes with its end.
    pub fn take_watched(&self) -> Option<String> {
        let mut inner = self.lock();
        let mut parts: Vec<String> = Vec::new();
        for job in &mut inner.jobs {
            let running = job.state == State::Running;
            let Some(watch) = job.watch.as_mut() else {
                continue;
            };
            let mut lines: Vec<String> = Vec::new();
            let mut skipped = 0usize;
            if let Some((text, total, dropped)) = (watch.read)(watch.offset) {
                watch.offset = total;
                if dropped > 0 {
                    watch.partial.clear();
                    lines.push(format!("({dropped} bytes of output came too fast to show)"));
                }
                watch.partial.push_str(&text);
            }
            let mut pending = std::mem::take(&mut watch.partial);
            if !running {
                if !pending.is_empty() && !pending.ends_with('\n') {
                    pending.push('\n');
                }
                job.watch = None;
            }
            let ended = pending.rfind('\n').map_or(0, |at| at + 1);
            let rest = pending.split_off(ended);
            if let Some(watch) = job.watch.as_mut() {
                // An endless line is shown in pieces.
                if rest.len() > MAX_WATCH_LINE {
                    pending.push_str(&rest);
                    pending.push('\n');
                } else {
                    watch.partial = rest;
                }
            }
            for line in pending.lines() {
                let line = line.trim_end_matches('\r');
                if line.trim().is_empty() {
                    continue;
                }
                lines.push(line.chars().take(MAX_WATCH_LINE).collect());
            }
            if lines.len() > MAX_WATCH_LINES {
                skipped = lines.len() - MAX_WATCH_LINES;
                lines.drain(..skipped);
            }
            if lines.is_empty() {
                continue;
            }
            let mut text = format!("[monitor {} ({})]", job.id, job.summary);
            if skipped > 0 {
                text.push_str(&format!(" {skipped} earlier lines skipped"));
            }
            for line in lines {
                text.push('\n');
                text.push_str(&line);
            }
            parts.push(text);
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// Whether the session has started no job yet.
    pub fn is_empty(&self) -> bool {
        self.lock().jobs.is_empty()
    }

    /// Whether any job is still running.
    pub fn running(&self) -> Vec<String> {
        self.lock()
            .jobs
            .iter()
            .filter(|job| job.state == State::Running)
            .map(|job| job.id.clone())
            .collect()
    }

    /// One line per job that ended since the model last heard of it; marks
    /// them told.
    pub fn take_endings(&self) -> Vec<String> {
        let mut inner = self.lock();
        inner
            .jobs
            .iter_mut()
            .filter(|job| job.state != State::Running && !job.reported)
            .map(|job| {
                job.reported = true;
                format!(
                    "{} ({}: {}) ended: {}. Read it with job_output.",
                    job.id,
                    job.tool,
                    job.summary,
                    state_word(&job.state)
                )
            })
            .collect()
    }

    /// Answers `job_output`: one job's result, waiting up to `wait` for it,
    /// or the list of jobs when `id` is `None`.
    pub async fn output(&self, id: Option<&str>, wait: Duration) -> String {
        let Some(id) = id else {
            return self.list();
        };
        let deadline = Instant::now() + wait.min(MAX_WAIT);
        loop {
            let notified = self.changed.notified();
            {
                let mut inner = self.lock();
                let Some(job) = inner.jobs.iter_mut().find(|job| job.id == id) else {
                    return unknown(id);
                };
                if job.state != State::Running || Instant::now() >= deadline {
                    return render(job);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let _ = tokio::time::timeout(left, notified).await;
        }
    }

    /// Answers `job_stop`.
    pub fn stop(&self, id: &str) -> String {
        let stop = {
            let mut inner = self.lock();
            let Some(job) = inner.jobs.iter_mut().find(|job| job.id == id) else {
                return unknown(id);
            };
            if job.state != State::Running {
                return format!("{id} already ended: {}.", state_word(&job.state));
            }
            job.state = State::Stopped;
            job.ended = Some(Instant::now());
            job.reported = true;
            job.stop.take()
        };
        if let Some(stop) = stop {
            stop();
        }
        self.changed.notify_waiters();
        format!("{id} stopped.")
    }

    /// What runs now, for the user to see: id, tool, what it does and for how
    /// many seconds.
    pub fn shown(&self) -> Value {
        self.lock()
            .jobs
            .iter()
            .filter(|job| job.state == State::Running)
            .map(|job| {
                serde_json::json!({
                    "id": job.id,
                    "tool": job.tool,
                    "summary": job.summary,
                    "seconds": elapsed(job).as_secs(),
                })
            })
            .collect()
    }

    /// Stops a job because the user asked. The model hears of it at its next
    /// step, or it would take the end for a crash. `false` when it did not run.
    pub fn stop_for_user(&self, id: &str) -> bool {
        if !self.running().iter().any(|running| running == id) {
            return false;
        }
        self.stop(id);
        if let Some(job) = self.lock().jobs.iter_mut().find(|job| job.id == id) {
            job.by_user = true;
        }
        true
    }

    /// What the model has to hear before its next step: the jobs the user
    /// stopped since the last one.
    pub fn take_stopped_by_user(&self) -> Option<String> {
        let mut inner = self.lock();
        let lines: Vec<String> = inner
            .jobs
            .iter_mut()
            .filter(|job| job.by_user)
            .map(|job| {
                job.by_user = false;
                format!(
                    "[jobs] {} ({}: {}) was stopped by the user. Do not start it again unless they ask.",
                    job.id, job.tool, job.summary
                )
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Lets job `id`, a command outside the sandbox, run on when the session ends.
    pub fn may_stay(&self, id: &str, token: CancelToken) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|job| job.id == id) {
            job.leave = Some(token);
        }
    }

    /// Stops watching the jobs that may stay, and says what they are. They run on.
    pub fn leave(&self) -> Vec<String> {
        let mut inner = self.lock();
        inner
            .jobs
            .iter_mut()
            .filter(|job| job.state == State::Running)
            .filter_map(|job| {
                job.leave.take()?.leave();
                job.stop = None;
                job.state = State::Stopped;
                job.ended = Some(Instant::now());
                job.reported = true;
                Some(job.summary.clone())
            })
            .collect()
    }

    /// Stops every running job.
    pub fn stop_all(&self) {
        for id in self.running() {
            self.stop(&id);
        }
    }

    fn list(&self) -> String {
        let inner = self.lock();
        if inner.jobs.is_empty() {
            return "No jobs in this session.".to_string();
        }
        inner
            .jobs
            .iter()
            .map(|job| {
                format!(
                    "{} ({}: {}): {}, {} s",
                    job.id,
                    job.tool,
                    job.summary,
                    state_word(&job.state),
                    elapsed(job).as_secs()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn elapsed(job: &Job) -> Duration {
    job.ended.unwrap_or_else(Instant::now) - job.started
}

fn state_word(state: &State) -> &'static str {
    match state {
        State::Running => "running",
        State::Done {
            status: ToolStatus::Completed,
            ..
        } => "completed",
        State::Done { .. } => "failed",
        State::Stopped => "stopped",
    }
}

fn render(job: &mut Job) -> String {
    let secs = elapsed(job).as_secs();
    match &job.state {
        State::Running => {
            let mut text = format!(
                "{} ({}: {}) is still running after {secs} s. Wait longer with wait_secs, keep working, or stop it with job_stop.",
                job.id, job.tool, job.summary
            );
            if let Some(so_far) = job.peek.as_ref().and_then(|peek| peek())
                && !so_far.trim().is_empty()
            {
                text.push_str(&format!(
                    "\nOutput so far (its last lines):\n{}",
                    last_lines(&so_far, 40)
                ));
            }
            let ports = ram_sandbox::door::ports();
            if !ports.is_empty() {
                let ports: Vec<String> = ports.iter().map(u16::to_string).collect();
                text.push_str(&format!(
                    "\nPorts of commands in the sandbox that the user's browser can open at http://localhost: {}",
                    ports.join(", ")
                ));
            }
            text
        }
        State::Stopped => format!("{} was stopped after {secs} s.", job.id),
        State::Done { output, .. } => {
            job.reported = true;
            format!(
                "{} ({}: {}) {} after {secs} s.\n{output}",
                job.id,
                job.tool,
                job.summary,
                state_word(&job.state)
            )
        }
    }
}

/// The last `count` lines of `text`, dropping a cut first line.
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(count);
    lines[start..].join("\n")
}

fn unknown(id: &str) -> String {
    format!(
        "unknown_job: there is no job {id:?}.\nRemedy: call job_output without an id to list the jobs."
    )
}

/// Adds `run_in_background` to a tool's parameters.
pub fn with_background(mut schema: ToolSchema, what: &str) -> ToolSchema {
    if let Some(properties) = schema
        .parameters
        .get_mut("properties")
        .and_then(Value::as_object_mut)
    {
        properties.insert(
            BACKGROUND_ARG.to_string(),
            json!({
                "type": "boolean",
                "description": format!(
                    "Start the {what} as a background job and return at once with its id; read its result later with job_output. Use it for slow work you do not need right away."
                )
            }),
        );
    }
    schema
}

/// Adds `monitor` to a shell tool's parameters.
pub fn with_monitor(mut schema: ToolSchema) -> ToolSchema {
    if let Some(properties) = schema
        .parameters
        .get_mut("properties")
        .and_then(Value::as_object_mut)
    {
        properties.insert(
            MONITOR_ARG.to_string(),
            json!({
                "type": "boolean",
                "description": "Run the command in the background and stream it to you: each new line it prints reaches you before your next step, so you need not poll job_output. Use it to watch a log, a build, a test run or a server."
            }),
        );
        properties.insert(
            INTERACTIVE_ARG.to_string(),
            json!({
                "type": "boolean",
                "description": "Run the command in the background with its input open, and answer its questions with job_input. Otherwise a command reads an empty input."
            }),
        );
    }
    schema
}

/// Whether a tool's schema offers `run_in_background`.
pub fn offers_background(schema: &ToolSchema) -> bool {
    schema
        .parameters
        .pointer(&format!("/properties/{BACKGROUND_ARG}"))
        .is_some()
}

/// Whether `name` is one of the tools for jobs.
pub fn is_job_tool(name: &str) -> bool {
    [JOB_OUTPUT_TOOL, JOB_STOP_TOOL, JOB_INPUT_TOOL].contains(&name)
}

pub fn job_tools() -> Vec<ToolSchema> {
    vec![
        ToolSchema {
            name: JOB_OUTPUT_TOOL.to_string(),
            description: "Read a background job's result. Without an id, list the session's jobs. With wait_secs, wait up to that long for the job to end."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The job id, such as job-1."},
                    "wait_secs": {"type": "integer", "minimum": 0, "maximum": 600, "description": "How long to wait for the end. Default 0."}
                },
                "additionalProperties": false
            }),
        },
        ToolSchema {
            name: JOB_STOP_TOOL.to_string(),
            description: "Stop a running background job.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {"id": {"type": "string", "description": "The job id."}},
                "required": ["id"],
                "additionalProperties": false
            }),
        },
        ToolSchema {
            name: JOB_INPUT_TOOL.to_string(),
            description: "Type into a background command started with interactive, and get what it prints in answer."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The job id."},
                    "text": {"type": "string", "description": "What to type; Enter is added."},
                    "close": {"type": "boolean", "description": "End the input after the text."}
                },
                "required": ["id", "text"],
                "additionalProperties": false
            }),
        },
    ]
}

/// Answers a job tool call.
pub async fn answer(jobs: &Jobs, name: &str, arguments: &Value) -> String {
    let id = arguments.get("id").and_then(Value::as_str);
    if name == JOB_STOP_TOOL {
        return match id {
            Some(id) => jobs.stop(id),
            None => "invalid_arguments: `id` is required.".to_string(),
        };
    }
    let wait = arguments
        .get("wait_secs")
        .and_then(Value::as_u64)
        .map(Duration::from_secs)
        .unwrap_or_default();
    jobs.output(id, wait).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_job_the_user_stops_is_told_to_the_model_once() {
        let jobs = Arc::new(Jobs::default());
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stopped.clone();
        let id = jobs.start(
            "bash",
            "Start the web server",
            std::future::pending(),
            move || {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            },
        );
        let shown = jobs.shown();
        assert_eq!(shown[0]["id"], id.as_str());
        assert_eq!(shown[0]["summary"], "Start the web server");
        assert!(!jobs.stop_for_user("job-9"));
        assert!(jobs.stop_for_user(&id));
        assert!(stopped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(jobs.shown(), serde_json::json!([]));
        assert!(!jobs.stop_for_user(&id), "it runs no more");
        assert!(jobs.take_endings().is_empty(), "told in its own words");
        let told = jobs.take_stopped_by_user().expect("told");
        assert!(told.contains("was stopped by the user"), "{told}");
        assert_eq!(jobs.take_stopped_by_user(), None);
    }

    #[tokio::test]
    async fn a_watched_job_streams_each_line_once() {
        let jobs = Arc::new(Jobs::default());
        let tap = ram_sandbox::CancelToken::with_output_tap();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let id = jobs.start(
            "bash",
            "tail log",
            async move {
                let _ = done_rx.await;
                (ToolStatus::Completed, "ended".to_string())
            },
            || {},
        );
        let reader = tap.clone();
        jobs.watch(&id, Box::new(move |since| reader.tapped_since(since)));
        assert_eq!(jobs.take_watched(), None);
        tap.tap(b"starting\nhalf a li");
        assert_eq!(
            jobs.take_watched().as_deref(),
            Some("[monitor job-1 (tail log)]\nstarting")
        );
        assert_eq!(
            jobs.take_watched(),
            None,
            "a line is given once, when it ends"
        );
        tap.tap(b"ne\r\n\nERROR disk full\n");
        assert_eq!(
            jobs.take_watched().as_deref(),
            Some("[monitor job-1 (tail log)]\nhalf a line\nERROR disk full")
        );
        // Output faster than the tap keeps is counted, not lost silently.
        tap.tap(&vec![b'y'; ram_sandbox::cancel::TAP_BYTES + 5]);
        tap.tap(b"\nlast words");
        let burst = jobs.take_watched().expect("burst");
        assert!(
            burst.contains("bytes of output came too fast to show"),
            "{burst}"
        );
        // The job ends: its unended last line comes with the end, then the
        // watch stops.
        done_tx.send(()).expect("end");
        for _ in 0..50 {
            if jobs.running().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            jobs.take_watched().as_deref(),
            Some("[monitor job-1 (tail log)]\nlast words")
        );
        assert_eq!(jobs.take_watched(), None);
    }

    #[tokio::test]
    async fn a_running_job_shows_its_output_so_far() {
        let jobs = Arc::new(Jobs::default());
        let id = jobs.start_with_peek(
            "bash",
            "server",
            std::future::pending(),
            || {},
            Some(Box::new(|| {
                Some("booting\nlistening on 8080\n".to_string())
            })),
        );
        let text = jobs.output(Some(&id), Duration::ZERO).await;
        assert!(text.contains("is still running"), "{text}");
        assert!(text.contains("Output so far"), "{text}");
        assert!(text.ends_with("booting\nlistening on 8080"), "{text}");
    }

    #[tokio::test]
    async fn a_job_runs_on_and_its_result_is_read_once_it_ends() {
        let jobs = Arc::new(Jobs::default());
        let id = jobs.start(
            "bash",
            "sleep then print",
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                (ToolStatus::Completed, "printed 77".to_string())
            },
            || {},
        );
        assert_eq!(id, "job-1");
        let early = jobs.output(Some("job-1"), Duration::ZERO).await;
        assert!(early.contains("still running"), "{early}");
        assert_eq!(jobs.running(), vec!["job-1".to_string()]);
        let done = jobs.output(Some("job-1"), Duration::from_secs(5)).await;
        assert!(
            done.contains("completed") && done.contains("printed 77"),
            "{done}"
        );
        // Reading it counts as being told.
        assert!(jobs.take_endings().is_empty());
        assert!(
            jobs.list()
                .contains("job-1 (bash: sleep then print): completed")
        );
    }

    #[tokio::test]
    async fn stopping_a_job_calls_its_stop_and_endings_are_told_once() {
        let jobs = Arc::new(Jobs::default());
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stopped.clone();
        let id = jobs.start("task", "long", std::future::pending(), move || {
            flag.store(true, std::sync::atomic::Ordering::SeqCst)
        });
        assert_eq!(jobs.stop(&id), "job-1 stopped.");
        assert!(stopped.load(std::sync::atomic::Ordering::SeqCst));
        assert!(jobs.stop(&id).contains("already ended: stopped"));

        jobs.start(
            "bash",
            "quick",
            async { (ToolStatus::Failed, "boom".into()) },
            || {},
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        let endings = jobs.take_endings();
        assert_eq!(endings.len(), 1, "{endings:?}");
        assert!(endings[0].starts_with("job-2 (bash: quick) ended: failed"));
        assert!(jobs.take_endings().is_empty());
        assert!(
            jobs.output(Some("job-9"), Duration::ZERO)
                .await
                .starts_with("unknown_job")
        );
    }

    #[test]
    fn the_background_flag_is_added_to_a_schema() {
        let schema = ToolSchema {
            name: "bash".to_string(),
            description: String::new(),
            parameters: json!({"type": "object", "properties": {"command": {"type": "string"}}}),
        };
        assert!(!offers_background(&schema));
        assert!(offers_background(&with_background(schema, "command")));
    }
}
