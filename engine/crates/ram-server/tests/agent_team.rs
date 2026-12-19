//! Agent teams (ADR 0046), end to end with a scripted model:
//!
//! - the lead creates a task and starts teammate `alice`;
//! - alice claims the task, messages the lead, and completes the task;
//! - a TeammateIdle hook keeps alice working once;
//! - the lead's turn waits until alice is idle, then ends with what it
//!   heard.

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

fn calls(calls: &[(&str, Value)]) -> String {
    let list: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(index, (name, arguments))| {
            json!({
                "index": index, "id": format!("call_{index}_{name}"), "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()}
            })
        })
        .collect();
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"delta":{"tool_calls": list}}]}),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

fn text(reply: &str) -> String {
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"delta":{"content": reply}}]}),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
    )
}

/// Plays the lead and alice, by what each conversation holds.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip listener");
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            let messages = asked["messages"].as_array().cloned().unwrap_or_default();
            let content = |message: &Value| match &message["content"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let all: String = messages.iter().map(content).collect::<Vec<_>>().join("\n");
            let results = messages
                .iter()
                .filter(|message| message["role"] == "tool")
                .count();
            let reply = if all.contains("You are alice, a teammate") {
                if all.contains("CHECK-AGAIN") {
                    text("ANSWER-7 checked")
                } else {
                    match results {
                        0 => calls(&[(
                            "task_update",
                            json!({"id": 1, "owner": "me", "status": "in_progress"}),
                        )]),
                        1 => calls(&[
                            (
                                "send_message",
                                json!({"to": "lead", "message": "PARTIAL-42"}),
                            ),
                            ("task_update", json!({"id": 1, "status": "completed"})),
                        ]),
                        _ => text("ANSWER-7 first try"),
                    }
                }
            } else if all.contains("ANSWER-7") {
                let heard: Vec<String> = messages
                    .iter()
                    .filter(|message| message["role"] == "user")
                    .map(content)
                    .collect();
                text(&format!("LEAD SUMMARY: {}", heard.join(" | ")))
            } else {
                match results {
                    0 => calls(&[(
                        "task_create",
                        json!({"subject": "count", "description": "count the things"}),
                    )]),
                    1 => calls(&[(
                        "spawn_teammate",
                        json!({"name": "alice", "prompt": "WORKER: claim task 1 and do it."}),
                    )]),
                    _ => text("waiting for alice"),
                }
            };
            let header =
                tiny_http::Header::from_bytes("Content-Type", "text/event-stream").expect("header");
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply.into_bytes()),
                None,
                None,
            ));
        }
    });
    format!("http://{addr}/v1")
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn a_lead_and_a_teammate_share_tasks_and_messages() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
        std::env::set_var("RAMHARNESS_AGENT_TEAMS", "1");
    }
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("workspace");
    // Blocks the first time (exit 2), then lets alice go idle.
    let python = if cfg!(windows) { "python" } else { "python3" };
    std::fs::write(
        workspace.join("idle.py"),
        "import json,os,sys\n\
e=json.load(sys.stdin)\n\
open('idle.txt','a').write(e['teammate_name']+' '+e['team_name']+'\\n')\n\
n=len(open('idle.txt').read().splitlines())\n\
sys.stderr.write('CHECK-AGAIN' if n==1 else '')\n\
sys.exit(2 if n==1 else 0)\n",
    )
    .expect("hook");
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {"TeammateIdle": [
            {"hooks": [{"type": "command", "command": python, "args": ["idle.py"]}]},
        ]}})
        .to_string(),
    )
    .expect("settings");
    let root = temp.path().join("root");
    let server = Server::new(
        ServerConfig::new(&root, &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url: model_server(),
                model: "scripted".to_string(),
                key_env: None,
                key_required: false,
            })
            .with_trust(ram_policy::ProjectTrust::Trusted)
            .with_checkpoints(false),
    )
    .expect("server");
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "leadsess"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        server.handle(
            "session/prompt",
            Some(json!({"session_id": "leadsess", "prompt": "run the team"})),
            &NullNotifier,
        ),
    )
    .await
    .expect("in time")
    .expect("prompt");
    let message = answer["message"].as_str().unwrap_or_default();
    assert_eq!(answer["status"], "completed", "{answer}");
    // The lead heard alice's message and her final reply, after the hook.
    assert!(message.starts_with("LEAD SUMMARY:"), "{message}");
    assert!(
        message.contains("[message from alice] PARTIAL-42"),
        "{message}"
    );
    assert!(
        message.contains("[message from alice] [idle; its final reply] ANSWER-7 checked"),
        "{message}"
    );
    assert!(
        !message.contains("first try"),
        "the hook kept her working: {message}"
    );

    let team = root.join("teams").join("session-leadsess");
    let tasks: Value =
        serde_json::from_str(&std::fs::read_to_string(team.join("tasks.json")).expect("tasks"))
            .expect("json");
    assert_eq!(tasks["tasks"][0]["status"], "completed", "{tasks}");
    assert_eq!(tasks["tasks"][0]["owner"], "alice", "{tasks}");
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(team.join("config.json")).expect("config"))
            .expect("json");
    assert_eq!(config["members"][0]["agent_type"], "team-lead");
    assert_eq!(config["members"][1]["name"], "alice");
    assert_eq!(config["members"][1]["agent_id"], "leadsess-team-alice");
    assert!(
        root.join("leadsess-team-alice").is_dir(),
        "alice has her own log"
    );
    let idle = std::fs::read_to_string(workspace.join("idle.txt")).expect("idle");
    assert_eq!(
        idle.lines().collect::<Vec<_>>(),
        ["alice session-leadsess", "alice session-leadsess"]
    );

    // A client lists the team and writes to alice directly.
    let roster = server
        .handle(
            "team/list",
            Some(json!({"session_id": "leadsess"})),
            &NullNotifier,
        )
        .await
        .expect("team/list");
    assert_eq!(roster["team"], "session-leadsess", "{roster}");
    assert_eq!(roster["members"][0]["name"], "alice", "{roster}");
    assert_eq!(
        roster["members"][0]["session_id"], "leadsess-team-alice",
        "{roster}"
    );
    let unknown = server
        .handle(
            "team/message",
            Some(json!({"session_id": "leadsess", "to": "carol", "message": "hi"})),
            &NullNotifier,
        )
        .await;
    assert!(unknown.is_err(), "no teammate carol");
    let sent = server
        .handle(
            "team/message",
            Some(json!({"session_id": "leadsess", "to": "alice", "message": "PING-USER"})),
            &NullNotifier,
        )
        .await
        .expect("team/message");
    assert_eq!(sent["sent"], "sent to alice");
    // Idle alice starts a turn with the user's message.
    let mut heard = false;
    for _ in 0..100 {
        let events = server
            .handle(
                "session/events",
                Some(json!({"session_id": "leadsess-team-alice"})),
                &NullNotifier,
            )
            .await
            .expect("events");
        heard = events["events"].as_array().is_some_and(|events| {
            events.iter().any(|event| {
                event["kind"] == "turn.started"
                    && event["payload"]["prompt"] == "[message from user] PING-USER"
            })
        });
        if heard {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(heard, "alice took the user's message as her next prompt");
}
