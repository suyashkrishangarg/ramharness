//! C1.6 acceptance: a killed session always resumes, never re-runs work and
//! never leaves a process behind.
//!
//! The crash is real. The helper below re-invokes this test binary as a child
//! process (`RAMHARNESS_CHAOS_ROOT` selects the child path), which opens a session,
//! starts a turn, records a `tool.started` for a live sleeper process, syncs
//! the log and blocks. The parent kills it mid-turn — every other trial also
//! appends a torn frame — and then resumes through the normal
//! [`SessionActor`] path, exactly as `ramharness run --resume` does.
//!
//! Each of the 50 trials asserts the same contract:
//!
//! - recovery is unclean, with one interrupted turn and one interrupted tool;
//! - the log gained `turn.interrupted`, `tool.interrupted`, `log.recovered`,
//!   `session.resumed` and exactly one `system.notice`;
//! - nothing was re-executed: one `turn.started`, one `tool.started`, no
//!   `turn.completed`, no `tool.completed`, one side-effect line, and the
//!   provider was not called until the test prompted again;
//! - the recorded sleeper process was reaped;
//! - the next prompt sees the crash notice in its history and completes.

mod support;

use pretty_assertions::assert_eq;
use ram_core::SequentialTurnIds;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnRole;
use ram_core::TurnStatus;
use ram_core::history_from_log;
use ram_events::kinds;
use ram_events::segment::replay_session;
use ram_sandbox::process::ProcessIdentity;
use ram_sandbox::process::process_alive;
use serde_json::Value;
use serde_json::json;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use support::FakeProvider;
use support::TurnScript;

const SESSION: &str = "chaos";

/// Child half of the chaos test. Without `RAMHARNESS_CHAOS_ROOT` this is a no-op
/// test; with it, the process becomes the "engine" the parent kills.
#[test]
fn chaos_child_writes_and_sleeps() {
    let Some(root) = std::env::var_os("RAMHARNESS_CHAOS_ROOT") else {
        return;
    };
    let session = std::env::var("RAMHARNESS_CHAOS_SESSION").expect("child session");
    let ready = std::env::var("RAMHARNESS_CHAOS_READY").expect("child ready path");
    let side_effect =
        std::env::var("RAMHARNESS_CHAOS_SIDE_EFFECT").expect("child side-effect path");

    // One side effect per real execution: a resumed session must not add a
    // second line.
    std::fs::write(&side_effect, "tool executed once\n").expect("side effect");

    let (mut log, _) =
        ram_events::segment::SessionLog::open(&root, &session, "agent").expect("open child log");
    log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
        .expect("session started");
    log.append(
        kinds::TURN_STARTED,
        json!({"turn_id": "chaos-turn", "turn_index": 1, "prompt": "chaos prompt"}),
    )
    .expect("turn started");
    let (identity, _sleeper) = spawn_sleeper();
    log.append(
        kinds::TOOL_STARTED,
        json!({"call_id": "chaos-call", "tool": "bash", "process": identity}),
    )
    .expect("tool started");
    log.sync().expect("sync child log");

    let payload = json!({
        "pid": std::process::id(),
        "process": identity,
    });
    std::fs::write(&ready, payload.to_string()).expect("ready file");

    // Wait to be killed. The sleeper is not in a job object, so it outlives
    // this process and only recovery's durable identity can reap it.
    std::thread::sleep(Duration::from_secs(120));
}

/// Spawns a process that is the direct target (no shell child), so killing the
/// recorded identity really removes the tree.
fn spawn_sleeper() -> (ProcessIdentity, Child) {
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("ping.exe");
        command.args(["-n", "120", "127.0.0.1"]);
        command
    };
    #[cfg(unix)]
    let mut command = {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("sleep");
        command.arg("120");
        command.process_group(0);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = match command.spawn() {
        Ok(child) => child,
        Err(err) => panic!("spawn sleeper: {err}"),
    };

    #[cfg(windows)]
    let identity = match ram_sandbox::process::ProcessGuard::new() {
        Ok(guard) => match guard.identity(&child) {
            Ok(identity) => identity,
            Err(err) => panic!("sleeper identity: {err}"),
        },
        Err(err) => panic!("sleeper job: {err}"),
    };
    #[cfg(unix)]
    let identity = ProcessIdentity {
        pid: child.id(),
        created_at: None,
        group: Some(child.id()),
    };
    (identity, child)
}

fn ensure(condition: bool, message: impl Into<String>) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn count_kind(events: &[ram_events::EventEnvelope], kind: &str) -> usize {
    events.iter().filter(|event| event.kind == kind).count()
}

/// One crash-and-resume trial.
async fn trial(index: usize) -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| format!("trial {index}: tempdir: {err}"))?;
    let root = temp.path().to_path_buf();
    let session_dir = root.join(SESSION);
    std::fs::create_dir_all(&session_dir)
        .map_err(|err| format!("trial {index}: session dir: {err}"))?;
    let ready_path = root.join("ready.json");
    let side_effect_path = root.join("side-effect.log");

    let exe =
        std::env::current_exe().map_err(|err| format!("trial {index}: current exe: {err}"))?;
    let mut child = Command::new(exe)
        .args(["--exact", "chaos_child_writes_and_sleeps", "--nocapture"])
        .env("RAMHARNESS_CHAOS_ROOT", &root)
        .env("RAMHARNESS_CHAOS_SESSION", SESSION)
        .env("RAMHARNESS_CHAOS_READY", &ready_path)
        .env("RAMHARNESS_CHAOS_SIDE_EFFECT", &side_effect_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("trial {index}: spawn child: {err}"))?;

    let deadline = Instant::now() + Duration::from_secs(30);
    let ready: Value = loop {
        if let Ok(text) = std::fs::read_to_string(&ready_path)
            && let Ok(value) = serde_json::from_str::<Value>(&text)
        {
            break value;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(format!(
                    "trial {index}: child exited before becoming ready: {status}"
                ));
            }
            Ok(None) => {}
            Err(err) => return Err(format!("trial {index}: wait for child: {err}")),
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("trial {index}: child did not become ready"));
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    child
        .kill()
        .map_err(|err| format!("trial {index}: kill child: {err}"))?;
    child
        .wait()
        .map_err(|err| format!("trial {index}: reap child: {err}"))?;

    // Half the trials leave a torn final frame behind, as a power loss would.
    let torn = index % 2 == 1;
    if torn {
        use std::io::Write;
        let segment = session_dir.join("seg-000001.raml");
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&segment)
            .map_err(|err| format!("trial {index}: open segment: {err}"))?;
        file.write_all(b"{\"schema_version\":{\"major\":1")
            .map_err(|err| format!("trial {index}: write torn frame: {err}"))?;
        file.sync_all()
            .map_err(|err| format!("trial {index}: sync torn frame: {err}"))?;
    }

    let identity: ProcessIdentity = serde_json::from_value(
        ready
            .get("process")
            .cloned()
            .ok_or_else(|| format!("trial {index}: ready payload has no process"))?,
    )
    .map_err(|err| format!("trial {index}: process identity: {err}"))?;

    // The CLI seeds history before the actor opens the log, so the model sees
    // the dangling turn and the synthesized notice on the first resumed turn.
    let history =
        history_from_log(&root, SESSION).map_err(|err| format!("trial {index}: history: {err}"))?;
    assert_eq!(history.turns, 1);
    assert_eq!(history.messages.len(), 2);
    assert_eq!(history.messages[0].role, TurnRole::User);
    assert_eq!(history.messages[1].role, TurnRole::System);
    ensure(
        history.messages[1].text.contains("nothing was re-run"),
        format!("trial {index}: synthesized notice is not explicit"),
    )?;

    let provider = FakeProvider::new(vec![TurnScript::reply("resumed")]);
    let requests = provider.requests();
    let config = SessionConfig::new(&root, Arc::new(provider))
        .with_session_id(SESSION)
        .with_turn_ids(Arc::new(SequentialTurnIds::starting_at(2)))
        .with_history(history.messages);
    let session = SessionActor::spawn(config)
        .map_err(|err| format!("trial {index}: resume session: {err}"))?;

    let recovery = session.recovery();
    ensure(
        recovery.was_unclean(),
        format!("trial {index}: recovery reported a clean start"),
    )?;
    assert_eq!(recovery.interrupted_turns.len(), 1);
    assert_eq!(recovery.interrupted_tools.len(), 1);
    assert_eq!(recovery.torn_tail, torn);
    if torn {
        ensure(
            recovery.truncated_bytes > 0,
            format!("trial {index}: torn tail was not measured"),
        )?;
    }

    // Recovery must not call the provider: resuming is bookkeeping, not a turn.
    {
        let requests = requests
            .lock()
            .map_err(|_| format!("trial {index}: request lock poisoned"))?;
        ensure(
            requests.is_empty(),
            format!("trial {index}: recovery started a provider turn"),
        )?;
    }

    // The recorded sleeper is not in a job, so only the durable identity can
    // remove it. It must be gone before the session is usable again.
    ensure(
        !process_alive(&identity),
        format!(
            "trial {index}: orphan process {} survived recovery",
            identity.pid
        ),
    )?;

    let replay = replay_session(&session_dir, false)
        .map_err(|err| format!("trial {index}: replay: {err}"))?;
    let events = &replay.events;
    assert_eq!(count_kind(events, kinds::SESSION_STARTED), 1);
    assert_eq!(count_kind(events, kinds::TURN_STARTED), 1);
    assert_eq!(count_kind(events, kinds::TOOL_STARTED), 1);
    assert_eq!(count_kind(events, kinds::TURN_COMPLETED), 0);
    assert_eq!(count_kind(events, kinds::TOOL_COMPLETED), 0);
    assert_eq!(count_kind(events, kinds::TURN_INTERRUPTED), 1);
    assert_eq!(count_kind(events, kinds::TOOL_INTERRUPTED), 1);
    assert_eq!(count_kind(events, kinds::LOG_RECOVERED), 1);
    assert_eq!(count_kind(events, kinds::SESSION_RESUMED), 1);
    assert_eq!(count_kind(events, kinds::SYSTEM_NOTICE), 1);

    let turn_interrupted = events
        .iter()
        .find(|event| event.kind == kinds::TURN_INTERRUPTED)
        .ok_or_else(|| format!("trial {index}: no turn.interrupted"))?;
    assert_eq!(turn_interrupted.payload["started_seq"], json!(1));
    assert_eq!(turn_interrupted.payload["reason"], json!("crash"));

    let tool_interrupted = events
        .iter()
        .find(|event| event.kind == kinds::TOOL_INTERRUPTED)
        .ok_or_else(|| format!("trial {index}: no tool.interrupted"))?;
    assert_eq!(tool_interrupted.payload["started_seq"], json!(2));
    assert_eq!(tool_interrupted.payload["call_id"], json!("chaos-call"));

    let resumed = events
        .iter()
        .find(|event| event.kind == kinds::SESSION_RESUMED)
        .ok_or_else(|| format!("trial {index}: no session.resumed"))?;
    assert_eq!(resumed.payload["recovery"]["unclean"], json!(true));
    assert_eq!(
        resumed.payload["recovery"]["interrupted_turns"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        resumed.payload["recovery"]["interrupted_tools"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(resumed.payload["recovery"]["reaped_processes"], json!(1));

    let notice = events
        .iter()
        .find(|event| event.kind == kinds::SYSTEM_NOTICE)
        .ok_or_else(|| format!("trial {index}: no system.notice"))?;
    assert_eq!(notice.payload["code"], json!("crash_recovery"));
    ensure(
        notice.payload["message"]
            .as_str()
            .is_some_and(|message| message.contains("nothing was re-run")),
        format!("trial {index}: notice does not say nothing was re-run"),
    )?;

    // Idle after resume: a new prompt completes, with the notice in view.
    let turn = session
        .prompt("continue")
        .await
        .map_err(|err| format!("trial {index}: resumed prompt: {err}"))?;
    let summary = turn
        .wait()
        .await
        .map_err(|err| format!("trial {index}: resumed turn: {err}"))?;
    assert_eq!(summary.status, TurnStatus::Completed);

    {
        let requests = requests
            .lock()
            .map_err(|_| format!("trial {index}: request lock poisoned"))?;
        let request = requests
            .first()
            .ok_or_else(|| format!("trial {index}: provider saw no request"))?;
        let last = request
            .history
            .last()
            .ok_or_else(|| format!("trial {index}: empty provider history"))?;
        assert_eq!(last.role, TurnRole::System);
        ensure(
            last.text.contains("nothing was re-run"),
            format!("trial {index}: provider history lacks the crash notice"),
        )?;
        assert_eq!(
            request
                .history
                .iter()
                .filter(|message| message.role == TurnRole::User)
                .count(),
            1
        );
    }

    session
        .shutdown()
        .await
        .map_err(|err| format!("trial {index}: shutdown: {err}"))?;

    // The side effect happened exactly once: recovery replayed nothing.
    let side_effects = std::fs::read_to_string(&side_effect_path)
        .map_err(|err| format!("trial {index}: read side effect: {err}"))?;
    assert_eq!(side_effects.lines().count(), 1);

    Ok(())
}

/// 50/50 is the acceptance bar: every kill resumes, and no trial duplicates a
/// tool side effect or leaves an orphan.
#[tokio::test]
async fn fifty_killed_sessions_resume_without_reexecution() {
    let trials = 50;
    let mut failures = Vec::new();
    for index in 0..trials {
        if let Err(error) = trial(index).await {
            failures.push(error);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {trials} trials failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
