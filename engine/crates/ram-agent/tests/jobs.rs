//! Background jobs through the real session actor, dispatcher and shell.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;

use ram_agent::AgentLoop;
use ram_agent::ModelClient;
use ram_agent::ModelReply;
use ram_agent::ModelRequest;
use ram_agent::ModelToolCall;
use ram_agent::Profile;
use ram_agent::ProfileKind;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_sandbox::LocalBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;
use tokio_util::sync::CancellationToken;

struct ScriptedModel {
    replies: Mutex<VecDeque<ModelReply>>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

impl ModelClient for ScriptedModel {
    fn name(&self) -> &str {
        "scripted"
    }

    fn model(&self) -> &str {
        "script"
    }

    fn complete(
        &self,
        request: ModelRequest,
        _stream: StreamTarget,
        _cancel: CancellationToken,
    ) -> ModelFuture {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request);
        let reply = self
            .replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        Box::pin(async move {
            reply.ok_or_else(|| ram_core::CoreError::Provider("script ran out".to_string()))
        })
    }
}

fn call(id: &str, name: &str, arguments: &str) -> ModelToolCall {
    ModelToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
        extra: None,
    }
}

fn text_reply(text: &str) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        ..ModelReply::default()
    }
}

fn tools(calls: Vec<ModelToolCall>) -> ModelReply {
    ModelReply {
        tool_calls: calls,
        ..ModelReply::default()
    }
}

/// Runs one turn with `replies`; returns the requests the model got.
async fn turn(replies: Vec<ModelReply>) -> (Vec<ModelRequest>, String) {
    turn_as(replies, false).await
}

/// `one_off`: as `ramharness run` does it, with full access.
async fn turn_as(replies: Vec<ModelReply>, one_off: bool) -> (Vec<ModelRequest>, String) {
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("workspace: {err}"));
    let sessions = tempfile::tempdir().unwrap_or_else(|err| panic!("sessions: {err}"));
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let mut dispatcher =
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .unwrap_or_else(|err| panic!("dispatcher: {}", err.render()));
    if one_off {
        dispatcher = dispatcher.unconfined(&[]);
    }
    let dispatcher = Arc::new(dispatcher);
    let mut profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    profile.one_turn = one_off;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(replies)),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("jobs"),
    )
    .unwrap_or_else(|err| panic!("spawn: {err}"));
    let summary = session
        .prompt("run it in the background")
        .await
        .unwrap_or_else(|err| panic!("prompt: {err}"))
        .wait()
        .await
        .unwrap_or_else(|err| panic!("turn: {err}"));
    session
        .shutdown()
        .await
        .unwrap_or_else(|err| panic!("shutdown: {err}"));
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    (requests, summary.message)
}

/// The shell tool of this host and a command that sleeps, then prints.
fn slow(millis: u64, word: &str) -> (&'static str, String) {
    let profile = Profile::build(
        ProfileKind::Standard,
        std::path::Path::new("."),
        &ShellInventory::discover(),
    );
    if profile.allows("pwsh") {
        (
            "pwsh",
            format!("Start-Sleep -Milliseconds {millis}; Write-Output {word}"),
        )
    } else {
        (
            "bash",
            format!("sleep {}; echo {word}", millis as f64 / 1000.0),
        )
    }
}

fn last_tool_result(request: &ModelRequest) -> String {
    request
        .messages
        .iter()
        .rev()
        .find(|message| message.tool_call_id.is_some())
        .map(|message| message.content.clone())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_command_returns_at_once_and_its_result_is_read_later() {
    let (shell, command) = slow(800, "job-out-55");
    let start = json!({"command": command, "run_in_background": true}).to_string();
    let (requests, message) = turn(vec![
        tools(vec![call("b1", shell, &start)]),
        tools(vec![call(
            "o1",
            "job_output",
            r#"{"id":"job-1","wait_secs":60}"#,
        )]),
        text_reply("the job printed job-out-55"),
    ])
    .await;
    assert_eq!(message, "the job printed job-out-55");
    // The background flag is offered on the shell tool; the job tools join
    // once the session has a job.
    let offered = &requests[0].tools;
    assert!(offered.iter().any(|tool| {
        tool.name == shell
            && tool
                .parameters
                .pointer("/properties/run_in_background")
                .is_some()
    }));
    assert!(!offered.iter().any(|tool| tool.name == "job_output"));
    assert!(
        requests[1]
            .tools
            .iter()
            .any(|tool| tool.name == "job_output")
    );
    assert!(requests[1].tools.iter().any(|tool| tool.name == "job_stop"));
    let started = last_tool_result(&requests[1]);
    assert!(
        started.starts_with("Started in the background as job-1"),
        "{started}"
    );
    let read = last_tool_result(&requests[2]);
    assert!(
        read.contains("job-1") && read.contains("completed"),
        "{read}"
    );
    assert!(read.contains("job-out-55"), "{read:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn finishing_with_a_running_job_gets_one_reminder() {
    let (shell, command) = slow(20_000, "never-read");
    let start = json!({"command": command, "run_in_background": true}).to_string();
    let (requests, message) = turn(vec![
        tools(vec![call("b1", shell, &start)]),
        text_reply("done"),
        tools(vec![call("s1", "job_stop", r#"{"id":"job-1"}"#)]),
        text_reply("stopped the job"),
    ])
    .await;
    assert_eq!(message, "stopped the job");
    let reminder = requests[2].messages.last().expect("reminder");
    assert!(
        reminder.content.starts_with("[jobs] Still running: job-1."),
        "{}",
        reminder.content
    );
    assert_eq!(
        last_tool_result(&requests[3]).lines().next(),
        Some("job-1 stopped.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_follows_the_reminder_adds_to_the_reply() {
    let (shell, command) = slow(20_000, "never-read");
    let start = json!({"command": command, "run_in_background": true}).to_string();
    let answer = "The queue holds a signed payload: {\"func\": \"consume_file\"}.";
    let (_, message) = turn(vec![
        tools(vec![call("b1", shell, &start)]),
        text_reply(answer),
        tools(vec![call("s1", "job_stop", r#"{"id":"job-1"}"#)]),
        text_reply("The server is stopped."),
    ])
    .await;
    assert_eq!(message, format!("{answer}\n\nThe server is stopped."));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_command_shows_its_output_so_far() {
    // Prints at once, then keeps running: the line must be readable before
    // the command ends.
    let profile = Profile::build(
        ProfileKind::Standard,
        std::path::Path::new("."),
        &ShellInventory::discover(),
    );
    let (shell, command) = if profile.allows("pwsh") {
        (
            "pwsh",
            "Write-Output early-line-77; Start-Sleep -Seconds 60; Write-Output late".to_string(),
        )
    } else {
        (
            "bash",
            "echo early-line-77; sleep 60; echo late".to_string(),
        )
    };
    let start = json!({"command": command, "run_in_background": true}).to_string();
    let (requests, _) = turn(vec![
        tools(vec![call("b1", shell, &start)]),
        tools(vec![call(
            "o1",
            "job_output",
            r#"{"id":"job-1","wait_secs":10}"#,
        )]),
        tools(vec![call("s1", "job_stop", r#"{"id":"job-1"}"#)]),
        text_reply("stopped"),
    ])
    .await;
    let read = last_tool_result(&requests[2]);
    assert!(read.contains("is still running"), "{read}");
    assert!(read.contains("Output so far"), "{read}");
    let so_far = read.split("Output so far").nth(1).unwrap_or_default();
    assert!(so_far.contains("early-line-77"), "{read}");
    assert!(!so_far.contains("\nlate"), "{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitored_command_streams_its_lines_before_each_step() {
    let profile = Profile::build(
        ProfileKind::Standard,
        std::path::Path::new("."),
        &ShellInventory::discover(),
    );
    // The last line waits for a file, not for the clock: a second shell may
    // take seconds to start on a busy machine.
    let (shell, command, pause, go) = if profile.allows("pwsh") {
        (
            "pwsh",
            "Write-Output early-line; foreach ($i in 1..300) { if (Test-Path go.txt) { break }; Start-Sleep -Milliseconds 100 }; Write-Output late-line",
            "Start-Sleep -Milliseconds 1500",
            "Set-Content go.txt go",
        )
    } else {
        (
            "bash",
            "echo early-line; for i in $(seq 300); do [ -f go.txt ] && break; sleep 0.1; done; echo late-line",
            "sleep 1.5",
            "echo go > go.txt",
        )
    };
    let start = json!({"command": command, "monitor": true}).to_string();
    let wait = json!({"command": pause}).to_string();
    let go = json!({"command": go}).to_string();
    let (requests, message) = turn(vec![
        tools(vec![call("m1", shell, &start)]),
        tools(vec![call("w1", shell, &wait)]),
        tools(vec![call("g1", shell, &go)]),
        tools(vec![call(
            "o1",
            "job_output",
            r#"{"id":"job-1","wait_secs":60}"#,
        )]),
        text_reply("watched it"),
    ])
    .await;
    assert_eq!(message, "watched it");
    assert!(requests[0].tools.iter().any(|tool| {
        tool.name == shell && tool.parameters.pointer("/properties/monitor").is_some()
    }));
    let notes = |request: &ModelRequest| -> String {
        request
            .messages
            .iter()
            .filter(|message| message.note && message.content.starts_with("[monitor job-1"))
            // The lines under the header, which quotes the command.
            .flat_map(|message| {
                message
                    .content
                    .lines()
                    .skip(1)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let started = last_tool_result(&requests[1]);
    assert!(started.contains("Monitoring"), "{started}");
    // The first line has arrived while the command still waits.
    let early = notes(&requests[2]);
    assert!(early.contains("early-line"), "{early:?}");
    assert!(!early.contains("late-line"), "{early:?}");
    // The rest comes once, after the job ends.
    let late = notes(&requests[4]);
    assert_eq!(late.matches("early-line").count(), 1, "{late}");
    assert!(late.contains("late-line"), "{late}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_past_its_time_goes_on_in_the_background() {
    let (shell, command) = slow(4000, "finished-88");
    let start = json!({"command": command, "timeout_ms": 1000}).to_string();
    let (requests, _) = turn(vec![
        tools(vec![call("c1", shell, &start)]),
        tools(vec![call(
            "o1",
            "job_output",
            r#"{"id":"job-1","wait_secs":60}"#,
        )]),
        text_reply("done"),
    ])
    .await;
    let first = last_tool_result(&requests[1]);
    assert!(
        first.contains("goes on in the background as job-1"),
        "{first}"
    );
    assert!(!first.contains("\nfinished-88"), "{first}");
    assert!(requests[1].tools.iter().any(|t| t.name == "job_output"));
    let read = last_tool_result(&requests[2]);
    assert!(read.contains("completed after"), "{read}");
    assert!(read.contains("finished-88"), "{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_ends_without_waiting_for_its_background_commands() {
    let (tool, command) = slow(60_000, "late");
    let start = json!({"command": command, "run_in_background": true}).to_string();
    let started = std::time::Instant::now();
    turn(vec![
        tools(vec![call("a", tool, &start)]),
        text_reply("It runs."),
        text_reply("It still runs."),
    ])
    .await;
    assert!(started.elapsed().as_secs() < 40, "{:?}", started.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_asks_is_answered_while_it_runs() {
    let (tool, _) = slow(0, "");
    let command = match tool {
        "pwsh" => {
            "Write-Output 'Name?'; $n = [Console]::In.ReadLine(); Write-Output \"Hello $n\"; $n = [Console]::In.ReadLine(); Write-Output \"Bye $n\""
        }
        _ => "echo 'Name?'; read n; echo \"Hello $n\"; read n; echo \"Bye $n\"",
    };
    let start = json!({"command": command, "interactive": true}).to_string();
    let (requests, _) = turn(vec![
        tools(vec![call("a", tool, &start)]),
        tools(vec![call(
            "b",
            "job_input",
            &json!({"id": "job-1", "text": "Mira"}).to_string(),
        )]),
        tools(vec![call(
            "c",
            "job_input",
            &json!({"id": "job-1", "text": "Noor", "close": true}).to_string(),
        )]),
        tools(vec![call(
            "d",
            "job_output",
            &json!({"id": "job-1", "wait_secs": 20}).to_string(),
        )]),
        tools(vec![call(
            "e",
            "job_input",
            &json!({"id": "job-1", "text": "more"}).to_string(),
        )]),
        text_reply("done"),
    ])
    .await;
    let results: Vec<String> = requests[1..].iter().map(last_tool_result).collect();
    // On a busy computer the shell may still be starting when the job is
    // reported, and the question comes with the first answer.
    let asked = |result: &String| result.contains("Name?");
    assert!(asked(&results[0]) != asked(&results[1]), "{results:#?}");
    assert!(results[1].contains("Hello Mira"), "{results:#?}");
    assert!(results[3].contains("Bye Noor"), "{results:#?}");
    assert!(results[4].contains("already ended"), "{results:#?}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_with_an_ampersand_stays_until_it_is_stopped() {
    let run = |id: &str, command: &str| call(id, "bash", &json!({"command": command}).to_string());
    let started = std::time::Instant::now();
    let (requests, _) = turn(vec![
        tools(vec![run(
            "a",
            "(while true; do date >> beat; sleep 0.1; done) & echo $! > pid; echo up; disown",
        )]),
        tools(vec![run(
            "b",
            "kill -0 $(cat pid) && a=$(wc -l < beat) && sleep 0.5 && [ $(wc -l < beat) -gt $a ] && echo alive",
        )]),
        tools(vec![call("c", "job_stop", r#"{"id":"job-1"}"#)]),
        tools(vec![run("d", "sleep 0.3; kill -0 $(cat pid) 2>/dev/null || echo gone")]),
        text_reply("done"),
    ])
    .await;
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    let first = last_tool_result(&requests[1]);
    assert!(first.starts_with("exit=0"), "{first}");
    assert!(first.contains("\nup\n"), "{first}");
    assert!(first.contains("goes on (PID "), "{first}");
    assert!(first.contains("It is job-1"), "{first}");
    assert!(!first.contains('\u{1e}'), "{first}");
    let second = last_tool_result(&requests[2]);
    assert!(second.contains("alive"), "{second}");
    let last = last_tool_result(&requests[4]);
    assert!(last.contains("gone"), "{last}");
}

/// `ramharness run` ends with the reply. A server the person asked for goes on after it, but only
/// outside the sandbox, whose network nobody else can reach anyway.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_server_outlives_a_one_off_run_with_full_access() {
    let folder = tempfile::tempdir().unwrap_or_else(|err| panic!("folder: {err}"));
    let beat = folder.path().join("beat");
    let command = format!(
        "(while true; do date | tee -a '{}'; sleep 0.1; done) & echo $! > '{}'",
        beat.display(),
        folder.path().join("pid").display()
    );
    let (requests, _) = turn_as(
        vec![
            tools(vec![call(
                "a",
                "bash",
                &json!({ "command": command }).to_string(),
            )]),
            text_reply("it runs"),
            text_reply("on"),
        ],
        true,
    )
    .await;
    let note = format!("{:?}", requests[2].messages.last());
    assert!(note.contains("go on after this session"), "{note}");
    let beats = || std::fs::read_to_string(&beat).map_or(0, |text| text.lines().count());
    let before = beats();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let after = beats();
    let _ = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "kill $(cat '{}')",
            folder.path().join("pid").display()
        ))
        .status();
    assert!(after > before, "{before} {after}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_kill_by_name_does_not_hit_the_shell_that_runs_it() {
    let command = json!({"command": "pkill -f 'no-such-app serve'; echo survived"}).to_string();
    let failed = json!({"command": "sleep 30 & exit 7"}).to_string();
    let (requests, _) = turn(vec![
        tools(vec![call("a", "bash", &command)]),
        tools(vec![call("b", "bash", &failed)]),
        text_reply("done"),
        text_reply("done"),
    ])
    .await;
    let first = last_tool_result(&requests[1]);
    assert!(first.contains("survived"), "{first}");
    let second = last_tool_result(&requests[2]);
    assert!(second.starts_with("exit=7"), "{second}");
    assert!(second.contains("goes on (PID "), "{second}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn what_a_command_beside_others_leaves_is_stopped_and_that_is_said() {
    let leaves = json!({"command": "sleep 30 & echo up"}).to_string();
    let other = json!({"command": "echo two"}).to_string();
    let started = std::time::Instant::now();
    let (requests, _) = turn(vec![
        tools(vec![call("a", "bash", &other), call("b", "bash", &leaves)]),
        text_reply("done"),
    ])
    .await;
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    let result = last_tool_result(&requests[1]);
    assert!(result.contains("were stopped when it ended"), "{result}");
}

/// The same with PowerShell, which has no `&`: `Start-Process` and `Start-Job`.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_program_started_from_powershell_stays_until_it_is_stopped() {
    let shells = ram_tools::shell::ShellInventory::discover();
    let Some(shell) = shells.shell_for("pwsh") else {
        return;
    };
    assert_eq!(shell.kind, ram_tools::shell::ShellKind::PowerShell);
    let run = |id: &str, command: &str| call(id, "pwsh", &json!({"command": command}).to_string());
    let started = std::time::Instant::now();
    let (requests, _) = turn(vec![
        tools(vec![run(
            "a",
            "$p = Start-Process ping.exe -ArgumentList '-n 60 127.0.0.1' -WindowStyle Hidden -PassThru; Set-Content pid $p.Id; 'up'",
        )]),
        tools(vec![run(
            "b",
            "if (Get-Process -Id (Get-Content pid) -ErrorAction SilentlyContinue) { 'alive' }",
        )]),
        tools(vec![call("c", "job_stop", r#"{"id":"job-1"}"#)]),
        text_reply("done"),
    ])
    .await;
    assert!(started.elapsed().as_secs() < 50, "{:?}", started.elapsed());
    let first = last_tool_result(&requests[1]);
    assert!(first.starts_with("exit=0"), "{first}");
    assert!(first.contains("up"), "{first}");
    assert!(first.contains("goes on (PID "), "{first}");
    assert!(first.contains("It is job-1"), "{first}");
    let second = last_tool_result(&requests[2]);
    assert!(second.contains("alive"), "{second}");
}
