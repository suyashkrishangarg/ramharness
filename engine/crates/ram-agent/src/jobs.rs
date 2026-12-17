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
use serde_json::Value;
use serde_json::json;
use tokio::sync::Notify;

use crate::model::ToolSchema;

/// The argument that sends a call to the background.
pub const BACKGROUND_ARG: &str = "run_in_background";
pub const JOB_OUTPUT_TOOL: &str = "job_output";
pub const JOB_STOP_TOOL: &str = "job_stop";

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
    stop: Option<Box<dyn FnOnce() + Send>>,
    /// The output so far, for a job whose backend streams it.
    peek: Option<Box<dyn Fn() -> Option<String> + Send>>,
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
                stop: Some(Box::new(stop)),
                peek,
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

/// Whether a tool's schema offers `run_in_background`.
pub fn offers_background(schema: &ToolSchema) -> bool {
    schema
        .parameters
        .pointer(&format!("/properties/{BACKGROUND_ARG}"))
        .is_some()
}

/// Whether `name` is `job_output` or `job_stop`.
pub fn is_job_tool(name: &str) -> bool {
    name == JOB_OUTPUT_TOOL || name == JOB_STOP_TOOL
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
