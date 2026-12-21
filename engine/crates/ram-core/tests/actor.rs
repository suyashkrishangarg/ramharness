//! C1.3 acceptance tests: replay, cancellation, resync, budgets, one writer.

mod support;

use pretty_assertions::assert_eq;
use ram_core::Budget;
use ram_core::CoreError;
use ram_core::SequentialTurnIds;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TokenUsage;
use ram_core::TurnMessage;
use ram_core::TurnStatus;
use ram_core::history_from_log;
use ram_events::EventEnvelope;
use ram_events::index::SessionIndex;
use ram_events::index::SessionStatus;
use ram_events::kinds;
use ram_events::segment::replay_session;
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use support::Behavior;
use support::FakeProvider;
use support::TurnScript;
use tokio::sync::Notify;

fn normalize(event: &EventEnvelope) -> Value {
    json!({
        "seq": event.seq,
        "kind": event.kind,
        "payload": event.payload,
    })
}

fn golden_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/golden/basic-session.jsonl")
}

/// One prompt produces a replayable transcript, and the whole two-turn session
/// matches the committed golden fixture exactly after volatile envelope fields
/// (`event_uid`, `recorded_at_ms`) are dropped.
#[tokio::test]
async fn golden_session_matches_exactly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = FakeProvider::new(vec![
        TurnScript {
            deltas: vec!["Hello, ".to_string(), "world".to_string()],
            message: "Hello, world".to_string(),
            usage: TokenUsage {
                input_tokens: 3,
                output_tokens: 2,
            },
            behavior: Behavior::Complete,
        },
        TurnScript {
            deltas: vec!["Done.".to_string()],
            message: "Done.".to_string(),
            usage: TokenUsage {
                input_tokens: 2,
                output_tokens: 1,
            },
            behavior: Behavior::Complete,
        },
    ]);
    let config = SessionConfig::new(dir.path(), Arc::new(provider))
        .with_session_id("golden-basic")
        .with_turn_ids(Arc::new(SequentialTurnIds::starting_at(1)));
    let session = SessionActor::spawn(config).expect("spawn");

    let first = session.prompt("hello").await.expect("first prompt");
    let first = first.wait().await.expect("first turn");
    assert_eq!(first.status, TurnStatus::Completed);
    assert_eq!(first.message, "Hello, world");
    assert_eq!(
        first.usage,
        TokenUsage {
            input_tokens: 3,
            output_tokens: 2
        }
    );

    let second = session.prompt("again").await.expect("second prompt");
    let second = second.wait().await.expect("second turn");
    assert_eq!(second.status, TurnStatus::Completed);
    assert_eq!(second.message, "Done.");

    session.shutdown().await.expect("shutdown");

    let replay = replay_session(dir.path().join("golden-basic"), false).expect("replay");
    let actual: Vec<Value> = replay.events.iter().map(normalize).collect();
    let fixture = std::fs::read_to_string(golden_path()).expect("golden fixture");
    let expected: Vec<Value> = fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("golden line"))
        .collect();
    assert_eq!(actual, expected);
}

/// Cancel must drop the provider's child task, record `turn.cancelled` and
/// leave no `turn.completed` behind.
#[tokio::test]
async fn cancel_drops_provider_tasks_and_records_a_cancelled_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dropped = Arc::new(AtomicBool::new(false));
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("never").with_behavior(Behavior::CancelChild {
            dropped: dropped.clone(),
        }),
    ]));
    let config = SessionConfig::new(dir.path(), provider.clone()).with_session_id("cancel-test");
    let session = SessionActor::spawn(config).expect("spawn");
    let started = provider.started();

    let turn = session.prompt("long").await.expect("prompt");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("provider started");

    session.cancel().await.expect("cancel");
    let summary = turn.wait().await.expect("turn summary");
    assert_eq!(summary.status, TurnStatus::Cancelled);
    assert_eq!(summary.message, "cancel");
    assert!(
        dropped.load(Ordering::SeqCst),
        "provider child task survived cancellation"
    );

    session.shutdown().await.expect("shutdown");

    let replay = replay_session(dir.path().join("cancel-test"), false).expect("replay");
    let cancelled = replay
        .events
        .iter()
        .find(|event| event.kind == kinds::TURN_CANCELLED)
        .expect("turn.cancelled");
    assert_eq!(cancelled.payload["reason"], "cancel");
    assert!(
        !replay
            .events
            .iter()
            .any(|event| event.kind == kinds::TURN_COMPLETED),
        "cancelled turn must not record turn.completed"
    );
    let ended = replay.events.last().expect("session.ended");
    assert_eq!(ended.kind, kinds::SESSION_ENDED);
    assert_eq!(ended.payload["status"], "closed");
}

/// A subscriber that falls behind the broadcast ring resyncs from history and
/// observes every sequence number, including the deltas it missed live.
#[tokio::test]
async fn a_slow_subscriber_resyncs_without_losing_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let deltas: Vec<String> = (0..40).map(|index| format!("d{index:02}")).collect();
    let provider = Arc::new(FakeProvider::new(vec![TurnScript {
        deltas: deltas.clone(),
        message: "many".to_string(),
        usage: TokenUsage {
            input_tokens: 1,
            output_tokens: 1,
        },
        behavior: Behavior::Complete,
    }]));
    let mut config = SessionConfig::new(dir.path(), provider).with_session_id("slow-subscriber");
    config.broadcast_capacity = 4;
    config.history_capacity = 1024;
    let session = SessionActor::spawn(config).expect("spawn");

    // Subscribe before the turn but do not poll until it is over, so the
    // broadcast receiver is guaranteed to lag.
    let mut stream = session.subscribe();
    let turn = session.prompt("many").await.expect("prompt");
    turn.wait().await.expect("turn");

    let mut seqs = Vec::new();
    let mut seen_deltas = 0usize;
    loop {
        let event = stream.next().await.expect("stream event");
        seqs.push(event.seq);
        if event.kind == kinds::ITEM_DELTA {
            seen_deltas += 1;
        }
        if event.kind == kinds::TURN_COMPLETED {
            break;
        }
    }

    let expected: Vec<u64> = (0..u64::try_from(seqs.len()).expect("len")).collect();
    assert_eq!(seqs, expected);
    assert_eq!(seen_deltas, deltas.len());
    session.shutdown().await.expect("shutdown");
}

/// Turn and token budgets reject new turns without disturbing the session.
#[tokio::test]
async fn turn_and_token_budgets_reject_new_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("one").with_usage(2, 1),
        TurnScript::reply("two"),
    ]));
    let mut config = SessionConfig::new(dir.path(), provider).with_session_id("turn-budget");
    config.budgets = Budget {
        max_turns: Some(1),
        ..Budget::default()
    };
    let session = SessionActor::spawn(config).expect("spawn");
    let first = session.prompt("one").await.expect("first prompt");
    first.wait().await.expect("first turn");
    match session.prompt("two").await {
        Err(CoreError::BudgetExhausted("turns")) => {}
        Ok(_) => panic!("turn budget did not reject the second prompt"),
        Err(err) => panic!("unexpected error: {err}"),
    }
    session.shutdown().await.expect("shutdown");

    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("one").with_usage(2, 1),
        TurnScript::reply("two"),
    ]));
    let mut config = SessionConfig::new(dir.path(), provider).with_session_id("token-budget");
    config.budgets = Budget {
        max_tokens: Some(3),
        ..Budget::default()
    };
    let session = SessionActor::spawn(config).expect("spawn");
    let first = session.prompt("one").await.expect("first prompt");
    first.wait().await.expect("first turn");
    match session.prompt("two").await {
        Err(CoreError::BudgetExhausted("tokens")) => {}
        Ok(_) => panic!("token budget did not reject the second prompt"),
        Err(err) => panic!("unexpected error: {err}"),
    }
    session.shutdown().await.expect("shutdown");
}

/// The actor enforces the wall-clock budget and records `turn.failed`.
#[tokio::test]
async fn a_turn_timeout_fails_the_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("slow").with_behavior(Behavior::Sleep(Duration::from_secs(30))),
    ]));
    let mut config = SessionConfig::new(dir.path(), provider).with_session_id("timeout-test");
    config.budgets = Budget {
        max_turn_duration: Some(Duration::from_millis(50)),
        ..Budget::default()
    };
    config.cancel_grace = Duration::from_millis(100);
    let session = SessionActor::spawn(config).expect("spawn");

    let turn = session.prompt("slow").await.expect("prompt");
    let summary = turn.wait().await.expect("turn summary");
    assert_eq!(summary.status, TurnStatus::Failed);
    assert!(
        summary.message.contains("time budget"),
        "unexpected failure message: {}",
        summary.message
    );
    session.shutdown().await.expect("shutdown");

    let replay = replay_session(dir.path().join("timeout-test"), false).expect("replay");
    let failed = replay
        .events
        .iter()
        .find(|event| event.kind == kinds::TURN_FAILED)
        .expect("turn.failed");
    assert_eq!(failed.payload["reason"], "timeout");
    assert_eq!(
        replay.events.last().expect("ended").payload["status"],
        "closed"
    );
}

/// A second prompt while a turn is running is rejected with `TurnBusy`.
#[tokio::test]
async fn a_running_turn_rejects_a_second_prompt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release = Arc::new(Notify::new());
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("held").with_behavior(Behavior::Block {
            release: release.clone(),
        }),
        TurnScript::reply("after"),
    ]));
    let config = SessionConfig::new(dir.path(), provider.clone()).with_session_id("busy-test");
    let session = SessionActor::spawn(config).expect("spawn");
    let started = provider.started();

    let turn = session.prompt("hold").await.expect("prompt");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("provider started");

    match session.prompt("second").await {
        Err(CoreError::TurnBusy) => {}
        Ok(_) => panic!("second prompt was accepted while a turn was running"),
        Err(err) => panic!("unexpected error: {err}"),
    }

    release.notify_one();
    let summary = turn.wait().await.expect("turn summary");
    assert_eq!(summary.status, TurnStatus::Completed);
    session.shutdown().await.expect("shutdown");
}

/// Dropping the session handle cancels the turn, drops the provider task and
/// leaves an `interrupted` terminal marker in the log.
#[tokio::test]
async fn dropping_the_handle_cancels_the_turn_and_marks_the_session_interrupted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dropped = Arc::new(AtomicBool::new(false));
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("never").with_behavior(Behavior::CancelChild {
            dropped: dropped.clone(),
        }),
    ]));
    let mut config = SessionConfig::new(dir.path(), provider.clone()).with_session_id("drop-test");
    config.cancel_grace = Duration::from_millis(100);
    let session = SessionActor::spawn(config).expect("spawn");
    let started = provider.started();

    let turn = session.prompt("long").await.expect("prompt");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("provider started");

    drop(turn);
    drop(session);

    assert!(
        dropped.load(Ordering::SeqCst),
        "provider child task survived session drop"
    );
    let replay = replay_session(dir.path().join("drop-test"), false).expect("replay");
    let cancelled = replay
        .events
        .iter()
        .find(|event| event.kind == kinds::TURN_CANCELLED)
        .expect("turn.cancelled");
    assert_eq!(cancelled.payload["reason"], "shutdown");
    assert_eq!(
        replay.events.last().expect("session.ended").payload["status"],
        "interrupted"
    );
}

/// Two live actors cannot write the same session; after shutdown the session
/// can be reopened.
#[tokio::test]
async fn one_writer_per_session_is_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(Vec::new()));
    let config = SessionConfig::new(dir.path(), provider).with_session_id("single-writer");

    let first = SessionActor::spawn(config.clone()).expect("first spawn");
    match SessionActor::spawn(config.clone()) {
        Err(CoreError::SessionAlreadyOpen(id)) => assert_eq!(id, "single-writer"),
        Ok(_) => panic!("a second actor opened the same session"),
        Err(err) => panic!("unexpected error: {err}"),
    }

    first.shutdown().await.expect("shutdown");
    let reopened = SessionActor::spawn(config).expect("reopen after shutdown");
    reopened.shutdown().await.expect("second shutdown");
}

/// A second prompt in the same session sees the first prompt and reply, because
/// the actor owns the conversation and hands it to the provider.
#[tokio::test]
async fn history_carries_prior_turns_into_the_next_prompt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![
        TurnScript::reply("first reply"),
        TurnScript::reply("second reply"),
    ]));
    let requests = provider.requests();
    let config = SessionConfig::new(dir.path(), provider).with_session_id("history");
    let session = SessionActor::spawn(config).expect("spawn");

    session
        .prompt("first prompt")
        .await
        .expect("first prompt")
        .wait()
        .await
        .expect("first turn");
    session
        .prompt("second prompt")
        .await
        .expect("second prompt")
        .wait()
        .await
        .expect("second turn");
    session.shutdown().await.expect("shutdown");

    let recorded = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(recorded.len(), 2);
    assert!(recorded[0].history.is_empty());
    assert_eq!(
        recorded[1].history,
        vec![
            TurnMessage::user("first prompt"),
            TurnMessage::assistant("first reply"),
        ]
    );
}

/// Reopening an existing session continues the sequence, records
/// `session.resumed` instead of `session.started`, and seeds the provider with
/// the conversation the log holds.
#[tokio::test]
async fn resuming_a_session_continues_the_log_and_replays_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let first_provider = Arc::new(FakeProvider::new(vec![TurnScript::reply("first reply")]));
    let first = SessionActor::spawn(
        SessionConfig::new(dir.path(), first_provider).with_session_id("resume-me"),
    )
    .expect("first spawn");
    first
        .prompt("first prompt")
        .await
        .expect("first prompt")
        .wait()
        .await
        .expect("first turn");
    first.shutdown().await.expect("shutdown");

    let before = replay_session(dir.path().join("resume-me"), false).expect("first replay");
    let before_last_seq = before.events.last().expect("last event").seq;
    let before_events = u64::try_from(before.events.len()).expect("event count");

    let history = history_from_log(dir.path(), "resume-me").expect("history");
    assert_eq!(history.turns, 1);
    assert_eq!(history.messages.len(), 2);

    let second_provider = Arc::new(FakeProvider::new(vec![TurnScript::reply("second reply")]));
    let requests = second_provider.requests();
    let second = SessionActor::spawn(
        SessionConfig::new(dir.path(), second_provider)
            .with_session_id("resume-me")
            .with_history(history.messages.clone()),
    )
    .expect("resume");
    second
        .prompt("second prompt")
        .await
        .expect("second prompt")
        .wait()
        .await
        .expect("second turn");
    second.shutdown().await.expect("shutdown");

    let recorded = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(recorded[0].history, history.messages);

    let replay = replay_session(dir.path().join("resume-me"), false).expect("replay");
    let open: Vec<&EventEnvelope> = replay
        .events
        .iter()
        .filter(|event| {
            event.kind == kinds::SESSION_STARTED || event.kind == kinds::SESSION_RESUMED
        })
        .collect();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].kind, kinds::SESSION_STARTED);
    assert_eq!(open[1].kind, kinds::SESSION_RESUMED);
    assert_eq!(open[1].payload["last_seq"], before_last_seq);
    assert_eq!(open[1].payload["events"], before_events);

    let seqs: Vec<u64> = replay.events.iter().map(|event| event.seq).collect();
    let mut expected = seqs.clone();
    expected.sort_unstable();
    expected.dedup();
    assert_eq!(seqs, expected, "resume must not reuse a sequence number");

    // Turn numbering continues across the resume: the second turn of the
    // session is index 2 even though the new actor started with no turns.
    let turn_indexes: Vec<u64> = replay
        .events_of_kind(kinds::TURN_STARTED)
        .filter_map(|event| event.payload["turn_index"].as_u64())
        .collect();
    assert_eq!(turn_indexes, vec![1, 2]);
}

/// The actor is the writer of the session index too, so `ramharness sessions` sees
/// sessions it created without scanning every segment.
#[tokio::test]
async fn the_actor_projects_sessions_into_the_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![TurnScript::reply("indexed reply")]));
    let session =
        SessionActor::spawn(SessionConfig::new(dir.path(), provider).with_session_id("indexed"))
            .expect("spawn");
    session
        .prompt("index me")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    let index = SessionIndex::open(dir.path()).await.expect("index");
    let row = index
        .get("indexed")
        .await
        .expect("get")
        .expect("session row");
    assert_eq!(row.status, SessionStatus::Closed);
    assert!(row.event_count >= 5, "{row:?}");
    assert!(row.last_seq.is_some());
    assert_eq!(row.agent_id, ram_events::DEFAULT_AGENT_ID);
    index.close().await;
}

/// A shared handle is the shape the server registry needs: shutdown goes
/// through `&self`, works twice, and later prompts fail with a stable error.
#[tokio::test]
async fn a_shared_handle_shuts_down_through_an_arc_and_rejects_later_prompts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(FakeProvider::new(vec![TurnScript::reply("done")]));
    let session = Arc::new(
        SessionActor::spawn(SessionConfig::new(dir.path(), provider).with_session_id("shared"))
            .expect("spawn"),
    );
    session
        .prompt("hello")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");

    let shared = Arc::clone(&session);
    shared.shutdown().await.expect("shutdown through arc");
    session
        .shutdown()
        .await
        .expect("second shutdown is a no-op");

    match session.prompt("after").await {
        Err(CoreError::SessionClosed(id)) => assert_eq!(id, "shared"),
        Ok(_) => panic!("a closed session accepted a prompt"),
        Err(err) => panic!("unexpected error: {err}"),
    }
    drop(session);

    let replay = replay_session(dir.path().join("shared"), false).expect("replay");
    assert_eq!(
        replay.events.last().expect("session.ended").payload["status"],
        "closed"
    );
}

/// A summary drops old prompts and notes add user messages, so a resume
/// numbers turns from the log's count, not from the messages.
#[tokio::test]
async fn a_resume_numbers_turns_from_the_log_not_the_messages() {
    let dir = tempfile::tempdir().expect("tempdir");
    let first = SessionActor::spawn(
        SessionConfig::new(
            dir.path(),
            Arc::new(FakeProvider::new(vec![TurnScript::reply("one")])),
        )
        .with_session_id("numbered"),
    )
    .expect("first spawn");
    first
        .prompt("first")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    first.shutdown().await.expect("shutdown");

    let mut history = history_from_log(dir.path(), "numbered").expect("history");
    assert_eq!(history.turns, 1);
    // As if a summary replaced the prompt and two notes followed.
    history.messages.clear();
    for text in ["[file @a]", "[file @b]"] {
        history.messages.push(TurnMessage {
            note: true,
            ..TurnMessage::user(text)
        });
    }
    let second = SessionActor::spawn(
        SessionConfig::new(
            dir.path(),
            Arc::new(FakeProvider::new(vec![TurnScript::reply("two")])),
        )
        .with_session_id("numbered")
        .with_log_history(history),
    )
    .expect("resume");
    second
        .prompt("second")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    second.shutdown().await.expect("shutdown");

    let replay = replay_session(dir.path().join("numbered"), false).expect("replay");
    let turn_indexes: Vec<u64> = replay
        .events_of_kind(kinds::TURN_STARTED)
        .filter_map(|event| event.payload["turn_index"].as_u64())
        .collect();
    assert_eq!(turn_indexes, vec![1, 2]);
}

/// The log moves a large payload to its blob store; a listener still gets the
/// payload, not a reference it cannot follow.
#[tokio::test]
async fn a_large_payload_reaches_listeners_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let long = "x".repeat(ram_events::DEFAULT_BLOB_THRESHOLD_BYTES * 2);
    let provider = FakeProvider::new(vec![TurnScript {
        deltas: vec!["ok".to_string()],
        message: "ok".to_string(),
        usage: TokenUsage::default(),
        behavior: Behavior::Complete,
    }]);
    let config = SessionConfig::new(dir.path(), Arc::new(provider)).with_session_id("large");
    let session = SessionActor::spawn(config).expect("spawn");
    let mut events = session.subscribe();
    let turn = session.prompt(long.as_str()).await.expect("prompt");
    turn.wait().await.expect("turn");

    let prompt = loop {
        let event = events.next().await.expect("event");
        if event.kind == kinds::TURN_STARTED {
            break event.payload["prompt"].as_str().map(str::len);
        }
    };
    assert_eq!(prompt, Some(long.len()));
}
