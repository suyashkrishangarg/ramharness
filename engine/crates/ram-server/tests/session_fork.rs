//! `session/fork`: a copy of a chat up to a turn, which goes its own way.

use pretty_assertions::assert_eq;
use ram_server::NullNotifier;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

fn prompts(log: &Value) -> Vec<&str> {
    let events = log["events"].as_array();
    events
        .into_iter()
        .flatten()
        .filter(|event| event["kind"] == "turn.started")
        .filter_map(|event| event["payload"]["prompt"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fork_starts_before_the_turn_it_names_and_leaves_the_original() {
    let temp = tempfile::tempdir().expect("tempdir");
    let server =
        Server::new(ServerConfig::new(temp.path().join("root"), temp.path())).expect("server");
    let call = |method: &'static str, params: Value| {
        let server = &server;
        async move { server.handle(method, Some(params), &NullNotifier).await }
    };
    call("session/start", json!({"session_id": "a"}))
        .await
        .expect("start");
    // The first prompt is long enough to be kept in the blob store.
    let long = "first ".repeat(3000);
    for prompt in [long.trim(), "second", "third"] {
        call(
            "session/prompt",
            json!({"session_id": "a", "prompt": prompt}),
        )
        .await
        .expect("prompt");
    }
    let log = call("session/events", json!({"session_id": "a"}))
        .await
        .expect("events");
    let second = log["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["payload"]["prompt"] == "second")
        .expect("second turn")["seq"]
        .clone();

    let fork = call(
        "session/fork",
        json!({"session_id": "a", "before_seq": second}),
    )
    .await
    .expect("fork");
    assert_eq!(fork["forked_from"], "a");
    assert_eq!(fork["events"], second);
    let id = fork["session_id"].clone();
    let list = call("session/list", json!({})).await.expect("list");
    let listed = |id: &Value| {
        let rows = list["sessions"].as_array().into_iter().flatten();
        rows.filter(|row| row["session_id"] == *id).count()
    };
    assert_eq!(listed(&id), 1, "a copy is listed before it is used");

    let resumed = call("session/resume", json!({"session_id": id}))
        .await
        .expect("resume");
    assert_eq!(resumed["turns"], 1);
    assert_eq!(
        resumed["notice"],
        Value::Null,
        "a clean cut needs no repair"
    );
    call(
        "session/prompt",
        json!({"session_id": id, "prompt": "other"}),
    )
    .await
    .expect("prompt");
    let copy = call("session/events", json!({"session_id": id}))
        .await
        .expect("events");
    assert_eq!(prompts(&copy), [long.trim(), "other"]);
    assert_eq!(
        copy["events"][0]["recorded_at_ms"], log["events"][0]["recorded_at_ms"],
        "a copied event keeps its time"
    );
    let original = call("session/events", json!({"session_id": "a"}))
        .await
        .expect("events");
    assert_eq!(prompts(&original), [long.trim(), "second", "third"]);

    // With no place named, everything so far is copied.
    let whole = call("session/fork", json!({"session_id": "a"}))
        .await
        .expect("fork");
    let resumed = call("session/resume", json!({"session_id": whole["session_id"]}))
        .await
        .expect("resume");
    assert_eq!(resumed["turns"], 3);

    let err = call("session/fork", json!({"session_id": "missing"}))
        .await
        .expect_err("no such session");
    assert_eq!(err.kind(), "session_not_found");
}
