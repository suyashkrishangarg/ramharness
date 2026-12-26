//! Scheduler acceptance tests.
//!
//! These use a deterministic mock executor so concurrency, ordering and
//! cancellation can be observed without real file or process latency. The
//! real dispatcher and sandbox cancellation are covered by `ram-sandbox` tests
//! and the `edit`/`patch` integration suites.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use pretty_assertions::assert_eq;
use ram_sandbox::CancelToken;
use ram_sandbox::CommandOutcome;
use ram_sandbox::CommandSpec;
use ram_sandbox::LocalBackend;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxError;
use ram_sandbox::SandboxPolicy;
use ram_tools::PlanExecutor;
use ram_tools::Resource;
use ram_tools::ResourceAccess;
use ram_tools::ScheduleOptions;
use ram_tools::ToolAction;
use ram_tools::ToolCall;
use ram_tools::ToolClass;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::ToolMetadata;
use ram_tools::ToolPlan;
use ram_tools::ToolResult;
use ram_tools::dispatch::ShellRequest;
use ram_tools::policy::workspace_policy;
use ram_tools::read::ReadRequest;
use ram_tools::scheduler;
use ram_tools::shell::Shell;
use ram_tools::shell::ShellInventory;
use ram_tools::shell::ShellKind;
use serde_json::json;

struct Recorder {
    running: AtomicUsize,
    peak: AtomicUsize,
    started: AtomicUsize,
    events: Mutex<Vec<String>>,
    delay_ms: u64,
    stagger: bool,
    respect_cancel: bool,
    slow_first: Option<Duration>,
}

impl Recorder {
    fn new(delay_ms: u64) -> Self {
        Self {
            running: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            started: AtomicUsize::new(0),
            events: Mutex::new(Vec::new()),
            delay_ms,
            stagger: false,
            respect_cancel: false,
            slow_first: None,
        }
    }

    fn delay_for(&self, call_id: &str) -> Duration {
        if call_id == "call-0"
            && let Some(slow) = self.slow_first
        {
            return slow;
        }
        if !self.stagger {
            return Duration::from_millis(self.delay_ms);
        }
        let index: u64 = call_id
            .trim_start_matches("call-")
            .parse()
            .unwrap_or_default();
        // Earlier calls take longer, so later calls finish first.
        Duration::from_millis(self.delay_ms * (9 - index.min(8)))
    }

    fn events(&self) -> Vec<String> {
        match self.events.lock() {
            Ok(events) => events.clone(),
            Err(error) => panic!("events lock: {error}"),
        }
    }

    fn record(&self, event: String) {
        match self.events.lock() {
            Ok(mut events) => events.push(event),
            Err(error) => panic!("events lock: {error}"),
        }
    }

    fn position(&self, event: &str) -> usize {
        match self.events().iter().position(|entry| entry == event) {
            Some(position) => position,
            None => panic!("event `{event}` missing from {:?}", self.events()),
        }
    }
}

struct MockExecutor {
    recorder: Arc<Recorder>,
}

impl PlanExecutor for MockExecutor {
    fn execute(&self, plan: ToolPlan, cancel: &CancelToken) -> ToolResult {
        let running = self.recorder.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.recorder.peak.fetch_max(running, Ordering::SeqCst);
        self.recorder.started.fetch_add(1, Ordering::SeqCst);
        self.recorder.record(format!("start:{}", plan.call_id));

        let deadline = Instant::now() + self.recorder.delay_for(&plan.call_id);
        let mut stopped = false;
        while Instant::now() < deadline {
            if self.recorder.respect_cancel && cancel.is_cancelled() {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        self.recorder.record(format!("end:{}", plan.call_id));
        self.recorder.running.fetch_sub(1, Ordering::SeqCst);

        if stopped {
            ToolResult::cancelled(plan.call_id, plan.tool)
        } else {
            ToolResult::success(plan.call_id, plan.tool, "ok", ToolMetadata::default())
        }
    }
}

/// Builds a recorder that tests may configure before wrapping it.
fn recorder(delay_ms: u64) -> Arc<Recorder> {
    Arc::new(Recorder::new(delay_ms))
}

fn executor(recorder: &Arc<Recorder>) -> MockExecutor {
    MockExecutor {
        recorder: Arc::clone(recorder),
    }
}

/// The mock never inspects the action; only the resources matter to scheduling.
fn plan(index: usize, resources: Vec<Resource>) -> ToolPlan {
    let path = PathBuf::from(format!("/work/file-{index}.txt"));
    ToolPlan {
        call_id: format!("call-{index}"),
        tool: "read".to_string(),
        class: ToolClass::ReadOnly,
        resources,
        action: ToolAction::Read(ReadRequest {
            path,
            offset: 1,
            limit: 10,
            outline: false,
        }),
    }
}

fn read_plan(index: usize) -> ToolPlan {
    plan(
        index,
        vec![Resource::path(
            PathBuf::from(format!("/work/file-{index}.txt")),
            ResourceAccess::Read,
        )],
    )
}

fn write_plan(index: usize, path: &str) -> ToolPlan {
    let mut plan = plan(index, vec![Resource::path(path, ResourceAccess::Write)]);
    plan.class = ToolClass::Write;
    plan
}

fn options(max_parallel: usize) -> ScheduleOptions {
    ScheduleOptions { max_parallel }
}

fn assert_cancelled(outcome: &ram_tools::ScheduleOutcome) {
    for result in &outcome.results {
        assert!(!result.ok, "{} unexpectedly succeeded", result.call_id);
        let failure = match result.failure.as_ref() {
            Some(failure) => failure,
            None => panic!("{} has no failure", result.call_id),
        };
        assert_eq!(failure.code, ToolErrorCode::Cancelled);
    }
}

#[test]
fn eight_parallel_reads_run_concurrently_and_keep_call_order() {
    let recorder = recorder(60);
    let executor = executor(&recorder);
    let plans = (0..8).map(read_plan).collect();
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 8);
    assert_eq!(recorder.started.load(Ordering::SeqCst), 8);
    assert_eq!(outcome.cancelled, 0);
    assert_eq!(outcome.results.len(), 8);
    for (index, result) in outcome.results.iter().enumerate() {
        assert_eq!(result.call_id, format!("call-{index}"));
        assert!(result.ok, "{} failed", result.call_id);
    }
}

#[test]
fn results_return_in_call_order_when_later_calls_finish_first() {
    // 40 ms between calls: 10 ms was within a busy macOS runner's jitter.
    let mut recorder = recorder(40);
    Arc::get_mut(&mut recorder)
        .expect("unique recorder")
        .stagger = true;
    let executor = executor(&recorder);

    let plans = (0..8).map(read_plan).collect();
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    for (index, result) in outcome.results.iter().enumerate() {
        assert_eq!(result.call_id, format!("call-{index}"));
    }
    let events = recorder.events();
    // Which of two neighbours ends first is up to a busy computer.
    let end = |event: &str| {
        events
            .iter()
            .position(|seen| seen == event)
            .expect("an end event")
    };
    assert!(
        end("end:call-7") < end("end:call-0"),
        "the latest call should finish before the earliest: {events:?}"
    );
}

#[test]
fn conflicting_writes_never_overlap() {
    let recorder = recorder(40);
    let executor = executor(&recorder);
    let plans = vec![
        write_plan(0, "/work/shared.txt"),
        write_plan(1, "/work/shared.txt"),
    ];
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 1);
    assert_eq!(
        recorder.events(),
        vec!["start:call-0", "end:call-0", "start:call-1", "end:call-1"]
    );
}

#[test]
fn an_overlapping_read_waits_but_an_independent_read_runs_eagerly() {
    let mut recorder = recorder(20);
    Arc::get_mut(&mut recorder)
        .expect("unique recorder")
        .slow_first = Some(Duration::from_millis(200));
    let executor = executor(&recorder);

    let plans = vec![
        write_plan(0, "/work/slow.txt"),
        plan(
            1,
            vec![Resource::path(
                PathBuf::from("/work/slow.txt"),
                ResourceAccess::Read,
            )],
        ),
        read_plan(2),
    ];
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 2);
    let start_independent = recorder.position("start:call-2");
    let end_write = recorder.position("end:call-0");
    let start_overlap = recorder.position("start:call-1");
    assert!(
        start_independent < end_write,
        "the independent read did not start eagerly: {:?}",
        recorder.events()
    );
    assert!(
        start_overlap > end_write,
        "the overlapping read ran before the write finished: {:?}",
        recorder.events()
    );
}

#[test]
fn the_parallel_limit_is_respected() {
    let recorder = recorder(30);
    let executor = executor(&recorder);
    let plans = (0..8).map(read_plan).collect();
    let outcome = scheduler::run(&executor, plans, options(3), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 3);
    assert_eq!(recorder.started.load(Ordering::SeqCst), 8);
}

#[test]
fn cancel_stops_every_in_flight_call() {
    let mut recorder = recorder(5_000);
    Arc::get_mut(&mut recorder)
        .expect("unique recorder")
        .respect_cancel = true;
    let executor = executor(&recorder);
    let token = CancelToken::new();
    let canceller = {
        let token = token.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            token.cancel();
        })
    };

    let plans = (0..8).map(read_plan).collect();
    let started = Instant::now();
    let outcome = scheduler::run(&executor, plans, options(8), &token);
    canceller.join().expect("canceller");

    assert!(
        started.elapsed() < Duration::from_secs(3),
        "cancellation waited for the mock delay"
    );
    assert_eq!(recorder.started.load(Ordering::SeqCst), 8);
    assert_eq!(outcome.cancelled, 8);
    assert_cancelled(&outcome);
}

#[test]
fn a_pre_cancelled_batch_never_calls_the_executor() {
    let recorder = recorder(10);
    let executor = executor(&recorder);
    let token = CancelToken::new();
    token.cancel();

    let plans = (0..8).map(read_plan).collect();
    let outcome = scheduler::run(&executor, plans, options(8), &token);

    assert_eq!(recorder.started.load(Ordering::SeqCst), 0);
    assert_eq!(outcome.peak_parallelism, 0);
    assert_eq!(outcome.cancelled, 8);
    assert_cancelled(&outcome);
}

#[test]
fn a_plan_with_no_resources_serializes() {
    let recorder = recorder(30);
    let executor = executor(&recorder);
    let plans = vec![plan(0, Vec::new()), plan(1, Vec::new())];
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 1);
    assert!(outcome.results.iter().all(|result| result.ok));
}

#[test]
fn a_later_edit_does_not_overtake_a_waiting_command() {
    let recorder = recorder(20);
    let executor = executor(&recorder);
    let command = plan(
        2,
        vec![Resource::shell(
            "workspace",
            PathBuf::from("/work"),
            ResourceAccess::Execute,
        )],
    );
    let plans = vec![
        write_plan(0, "/work/a.txt"),
        write_plan(1, "/work/b.txt"),
        command,
        write_plan(3, "/work/c.txt"),
    ];
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    assert_eq!(outcome.peak_parallelism, 2);
    let events = recorder.events();
    let at = |event: &str| events.iter().position(|seen| seen == event).expect(event);
    assert!(at("end:call-0") < at("start:call-2") && at("end:call-1") < at("start:call-2"));
    assert!(at("end:call-2") < at("start:call-3"));
}

#[test]
fn case_aliases_serialize_where_the_filesystem_does() {
    let recorder = recorder(40);
    let executor = executor(&recorder);
    let plans = vec![
        write_plan(0, "/work/Case.txt"),
        write_plan(1, "/work/case.txt"),
    ];
    let outcome = scheduler::run(&executor, plans, options(8), &CancelToken::new());

    let expected = if cfg!(windows) { 1 } else { 2 };
    assert_eq!(outcome.peak_parallelism, expected);
}

#[test]
fn thirty_two_plans_finish_without_deadlock() {
    let recorder = recorder(5);
    let executor = executor(&recorder);
    let plans: Vec<ToolPlan> = (0..32)
        .map(|index| {
            let group = (index / 4) % 8;
            if index % 4 == 0 {
                // A directory write conflicts with every member read.
                write_plan(index, &format!("/work/group-{group}"))
            } else {
                plan(
                    index,
                    vec![Resource::path(
                        PathBuf::from(format!("/work/group-{group}/file-{index}.txt")),
                        ResourceAccess::Read,
                    )],
                )
            }
        })
        .collect();

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let executor = &executor;
        scope.spawn(move || {
            let outcome = scheduler::run(executor, plans, options(8), &CancelToken::new());
            let _ = sender.send(outcome);
        });
        let outcome = match receiver.recv_timeout(Duration::from_secs(20)) {
            Ok(outcome) => outcome,
            Err(error) => panic!("scheduler did not finish under load: {error}"),
        };
        assert_eq!(outcome.results.len(), 32);
        assert!(outcome.peak_parallelism <= 8);
        assert_eq!(outcome.cancelled, 0);
        for (index, result) in outcome.results.iter().enumerate() {
            assert_eq!(result.call_id, format!("call-{index}"));
            assert!(result.ok, "{} failed", result.call_id);
        }
    });
}

fn dispatcher(temp: &tempfile::TempDir) -> ToolDispatcher {
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(temp.path(), &shells);
    policy.allow_unconfined = true;
    match ToolDispatcher::new(temp.path(), policy, Arc::new(LocalBackend::new())) {
        Ok(dispatcher) => dispatcher,
        Err(error) => panic!("dispatcher: {error:?}"),
    }
}

fn try_symlink(target: &Path, link: &Path) -> bool {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

#[test]
fn a_symlink_and_its_target_share_one_resource() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("target.txt"), "hello\n").expect("write");
    let target = temp.path().join("target.txt");
    let link = temp.path().join("link.txt");
    if !try_symlink(&target, &link) {
        // Creating a symlink needs developer mode or elevation on Windows.
        return;
    }
    let tools = dispatcher(&temp);
    let edit = tools
        .prepare(&ToolCall::new(
            "call-0",
            "edit",
            json!({ "path": "link.txt", "old_string": "hello", "new_string": "world" }),
        ))
        .expect("prepare edit");
    let read = tools
        .prepare(&ToolCall::new(
            "call-1",
            "read",
            json!({ "path": "target.txt" }),
        ))
        .expect("prepare read");

    let conflict = scheduler::conflicts(&edit.resources, &read.resources).expect("conflict");
    assert_eq!(conflict.reason, "overlapping paths");
    assert_eq!(
        edit.resources[0].path_ref().expect("edit path"),
        read.resources[0].path_ref().expect("read path"),
        "the link was not resolved to its target"
    );
}

#[test]
fn a_pre_cancelled_plan_returns_cancelled_without_running() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("a.txt"), "hello\n").expect("write");
    let tools = dispatcher(&temp);
    let plan = tools
        .prepare(&ToolCall::new("call-0", "read", json!({ "path": "a.txt" })))
        .expect("prepare");
    let token = CancelToken::new();
    token.cancel();

    let result = tools.execute_cancellable(plan, &token);

    assert!(!result.ok);
    assert_eq!(
        result.failure.expect("failure").code,
        ToolErrorCode::Cancelled
    );
}

#[cfg(windows)]
#[test]
fn cancelling_a_real_shell_call_maps_to_cancelled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    if tools.shells().pwsh.is_none() {
        return;
    }
    let plan = tools
        .prepare(&ToolCall::new(
            "call-0",
            "pwsh",
            json!({ "command": "Start-Sleep -Seconds 20", "timeout_ms": 30000 }),
        ))
        .expect("prepare");
    let token = CancelToken::new();
    let canceller = {
        let token = token.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            token.cancel();
        })
    };

    let started = Instant::now();
    let result = tools.execute_cancellable(plan, &token);
    canceller.join().expect("canceller");

    assert!(
        started.elapsed() < Duration::from_secs(8),
        "the shell call waited for its timeout"
    );
    assert!(!result.ok);
    assert_eq!(
        result.failure.expect("failure").code,
        ToolErrorCode::Cancelled
    );
}

/// A backend that reports a kill and marks the shared token, as a real backend
/// does when it stops an in-flight process.
#[derive(Debug)]
struct CancellingBackend;

impl SandboxBackend for CancellingBackend {
    fn name(&self) -> &str {
        "mock"
    }

    fn available(&self) -> bool {
        true
    }

    fn execute(
        &self,
        _spec: &CommandSpec,
        _policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError> {
        Ok(CommandOutcome::cancelled("mock"))
    }

    fn execute_cancellable(
        &self,
        _spec: &CommandSpec,
        _policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        cancel.cancel();
        Ok(CommandOutcome::cancelled("mock"))
    }
}

#[test]
fn a_killed_shell_with_a_cancelled_token_is_reported_as_cancelled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(temp.path(), &shells);
    policy.allow_unconfined = true;
    let tools =
        ToolDispatcher::new(temp.path(), policy, Arc::new(CancellingBackend)).expect("dispatcher");
    let plan = ToolPlan {
        call_id: "call-0".to_string(),
        tool: "pwsh".to_string(),
        class: ToolClass::Exec,
        resources: vec![Resource::shell(
            "workspace",
            temp.path(),
            ResourceAccess::Execute,
        )],
        action: ToolAction::Shell(ShellRequest {
            tool: "pwsh".to_string(),
            shell: Shell {
                kind: ShellKind::PowerShell,
                program: PathBuf::from("pwsh"),
            },
            script: "Start-Sleep -Seconds 20".to_string(),
            cwd: temp.path().to_path_buf(),
            timeout: Duration::from_secs(20),
            stay: false,
        }),
    };
    let token = CancelToken::new();

    let result = tools.execute_cancellable(plan, &token);

    assert!(!result.ok);
    assert_eq!(
        result.failure.expect("failure").code,
        ToolErrorCode::Cancelled
    );
}

#[test]
fn read_only_shell_commands_overlap_but_writing_ones_do_not() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let Some(shell) = ["pwsh", "bash"]
        .into_iter()
        .find(|name| tools.shells().shell_for(name).is_some())
    else {
        return; // no shell on this host
    };
    let prepare = |id: &str, command: &str| {
        tools
            .prepare(&ToolCall::new(id, shell, json!({ "command": command })))
            .expect("prepare shell")
    };
    let status = prepare("call-0", "git status --short");
    let listing = prepare("call-1", "ls src");
    let read = tools
        .prepare(&ToolCall::new("call-2", "read", json!({ "path": "a.txt" })))
        .expect("prepare read");
    let tests = prepare("call-3", "python test.py");
    assert_eq!(status.class, ToolClass::Exec, "policy still sees a command");
    assert!(scheduler::conflicts(&status.resources, &listing.resources).is_none());
    assert!(scheduler::conflicts(&status.resources, &read.resources).is_none());
    assert!(scheduler::conflicts(&tests.resources, &listing.resources).is_some());
    assert!(scheduler::conflicts(&tests.resources, &read.resources).is_some());
}
