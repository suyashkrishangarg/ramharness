//! `enter_worktree` and `exit_worktree` (ADR 0047), end to end with a
//! scripted model:
//!
//! - turn 1 enters a worktree and writes a file in the same turn: the file
//!   lands in the worktree, not in the workspace;
//! - `exit_worktree` is offered only inside the worktree;
//! - turn 2 tries to remove the changed worktree, is refused, removes it
//!   with `discard_changes`, and finishes back in the workspace.

use std::process::Command;
use std::sync::Arc;
use std::sync::Mutex;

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

/// One model request: the step it answered and the tools it was offered.
type Seen = Arc<Mutex<Vec<(String, Vec<String>)>>>;

/// Answers by the latest prompt-like message and the tool results since.
#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn model_server(seen: Seen) -> String {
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
            let tools: Vec<String> = asked["tools"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_string))
                .collect();
            let content = |message: &Value| match &message["content"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let markers = ["MOVE-IN", "LEAVE-NOW", "The session moved"];
            let at = messages
                .iter()
                .rposition(|message| {
                    message["role"] == "user"
                        && markers
                            .iter()
                            .any(|marker| content(message).contains(marker))
                })
                .unwrap_or(0);
            let prompt = content(&messages[at.min(messages.len().saturating_sub(1))]);
            let results: Vec<String> = messages[at..]
                .iter()
                .filter(|message| message["role"] == "tool")
                .map(content)
                .collect();
            let all: String = messages.iter().map(content).collect::<Vec<_>>().join("\n");
            let (step, reply) = if prompt.contains("MOVE-IN") {
                (
                    "enter",
                    calls(&[
                        ("enter_worktree", json!({"name": "feat"})),
                        (
                            "write",
                            json!({"path": "early.txt", "content": "too soon\n"}),
                        ),
                    ]),
                )
            } else if prompt.contains("LEAVE-NOW") {
                if results.is_empty() {
                    (
                        "remove",
                        calls(&[("exit_worktree", json!({"action": "remove"}))]),
                    )
                } else {
                    (
                        "discard",
                        calls(&[(
                            "exit_worktree",
                            json!({"action": "remove", "discard_changes": true}),
                        )]),
                    )
                }
            } else if all.contains("LEAVE-NOW") {
                ("back", text("DONE-2"))
            } else if results.is_empty() {
                (
                    "write",
                    calls(&[(
                        "write",
                        json!({"path": "wt.txt", "content": "in the worktree\n"}),
                    )]),
                )
            } else {
                ("done", text("DONE-1"))
            };
            seen.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((
                    format!(
                        "{step} saw-move={} not-run={} {prompt} || {}",
                        all.contains("Created the worktree"),
                        all.contains("Not run: `enter_worktree`"),
                        results.join(" || ")
                    ),
                    tools,
                ));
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

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn a_session_moves_into_a_worktree_and_back() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    git(&workspace, &["init", "-q"]);
    git(&workspace, &["config", "user.email", "t@example.com"]);
    git(&workspace, &["config", "user.name", "t"]);
    std::fs::write(workspace.join("a.txt"), "a\n").expect("seed");
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-q", "-m", "seed"]);

    let seen: Seen = Arc::default();
    let root = temp.path().join("root");
    let server = Server::new(
        ServerConfig::new(&root, &workspace)
            .with_provider(ProviderSpec::Chat {
                name: "compatible",
                base_url: model_server(seen.clone()),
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
            Some(json!({"session_id": "wtsess"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let prompt = |text: &str| {
        server.handle(
            "session/prompt",
            Some(json!({"session_id": "wtsess", "prompt": text})),
            &NullNotifier,
        )
    };

    let first = tokio::time::timeout(std::time::Duration::from_secs(120), prompt("MOVE-IN"))
        .await
        .expect("in time")
        .expect("prompt");
    assert_eq!(first["status"], "completed", "{first}");
    assert_eq!(first["message"], "DONE-1", "{first}");
    let tree = root.join("worktrees").join("feat");
    assert_eq!(
        std::fs::read_to_string(tree.join("wt.txt")).ok().as_deref(),
        Some("in the worktree\n"),
        "the write after the move went to the worktree"
    );
    assert!(
        !workspace.join("wt.txt").exists(),
        "the workspace is untouched"
    );
    assert!(root.join("wtsess").join("worktree.json").is_file());
    assert_eq!(
        git(
            &workspace,
            &[
                "branch",
                "--list",
                "--format=%(refname:short)",
                "ramharness/feat"
            ]
        ),
        "ramharness/feat"
    );

    let second = tokio::time::timeout(std::time::Duration::from_secs(120), prompt("LEAVE-NOW"))
        .await
        .expect("in time")
        .expect("prompt");
    assert_eq!(second["status"], "completed", "{second}");
    assert_eq!(second["message"], "DONE-2", "{second}");
    assert!(!tree.exists(), "the worktree is removed");
    assert_eq!(
        git(
            &workspace,
            &[
                "branch",
                "--list",
                "--format=%(refname:short)",
                "ramharness/feat"
            ]
        ),
        ""
    );
    assert!(!root.join("wtsess").join("worktree.json").exists());

    let seen = seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let steps: Vec<&str> = seen
        .iter()
        .map(|(step, _)| step.split(' ').next().unwrap_or_default())
        .collect();
    // No model call between a move and the fresh agent's first step.
    assert_eq!(
        steps,
        ["enter", "write", "done", "remove", "discard", "back"],
        "{seen:?}"
    );
    // The write sent with the move did not run, and the fresh agent saw
    // both that and the move's own result.
    assert!(!workspace.join("early.txt").exists());
    assert!(!tree.join("early.txt").exists());
    assert!(
        seen[1].0.contains("saw-move=true not-run=true"),
        "{:?}",
        seen[1].0
    );
    let offered = |index: usize, name: &str| seen[index].1.iter().any(|tool| tool == name);
    assert!(offered(0, "enter_worktree") && !offered(0, "exit_worktree"));
    assert!(offered(1, "exit_worktree"), "offered inside the worktree");
    assert!(!offered(5, "exit_worktree"), "not offered once back");
    // The fresh agent heard that the folder and branch are gone.
    assert!(
        seen[5].0.contains("and its branch were removed"),
        "{:?}",
        seen[5].0
    );
    // The refused removal named the change.
    assert!(
        seen[4].0.contains("the worktree has changes") && seen[4].0.contains("wt.txt"),
        "{:?}",
        seen[4].0
    );
}
