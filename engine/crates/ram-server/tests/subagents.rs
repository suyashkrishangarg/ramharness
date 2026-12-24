//! The `task` tool: a parent session hands work to child sessions.
//!
//! A local SSE server plays the model and answers by what each request
//! holds, since the two children run at the same time.

use std::time::Duration;

use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_server::AgentOptions;
use ram_server::ProviderSpec;
use ram_server::SubagentHome;

fn sse(chunks: &[String]) -> String {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn text(content: &str) -> String {
    sse(&[
        serde_json::json!({"choices":[{"delta":{"content":content}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_string(),
    ])
}

fn two_tasks() -> String {
    let call = |index: u32, prompt: &str| {
        serde_json::json!({"index": index, "id": format!("call_{index}"), "type": "function",
            "function": {"name": "task",
                "arguments": serde_json::json!({"description": "look", "prompt": prompt}).to_string()}})
    };
    sse(&[
        serde_json::json!({"choices":[{"delta":{"tool_calls":[call(0, "CHILD-A: find the code"), call(1, "CHILD-B: find the code")]}}]}).to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

/// Answers every request until the test ends; returns the base URL and the
/// request bodies.
fn model_server(respond: fn(&str) -> String) -> (String, std::sync::mpsc::Receiver<String>) {
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(server) => server,
        Err(err) => panic!("tiny_http: {err}"),
    };
    let Some(addr) = server.server_addr().to_ip() else {
        panic!("tiny_http did not bind an IP listener");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let reply = respond(&body);
            let _ = tx.send(body);
            let Ok(header) = tiny_http::Header::from_bytes("Content-Type", "text/event-stream")
            else {
                return;
            };
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply.into_bytes()),
                None,
                None,
            ));
        }
    });
    (format!("http://{addr}/v1"), rx)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_parent_runs_two_subagents_and_reads_their_answers() {
    let (base_url, bodies) = model_server(|body| {
        if body.contains("\"role\":\"tool\"") {
            text("both children answered")
        } else if body.contains("CHILD-A") {
            text("code A is 4417")
        } else if body.contains("CHILD-B") {
            text("code B is 9902")
        } else {
            two_tasks()
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    let root = temp.path().join("sessions");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        subagents: Some(SubagentHome {
            root: root.clone(),
            parent: "parent".to_string(),
        }),
        ..AgentOptions::default()
    };
    let provider = spec.build_for(&workspace, &options).expect("provider");
    let session =
        SessionActor::spawn(SessionConfig::new(&root, provider).with_session_id("parent"))
            .expect("session");
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt("PARENT: get both codes").await?.wait().await
    })
    .await
    .expect("in time")
    .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed);
    assert_eq!(summary.message, "both children answered");
    assert!(root.join("parent-task-1").is_dir());
    assert!(root.join("parent-task-2").is_dir());

    let bodies: Vec<String> = bodies.try_iter().collect();
    // The parent listed the task tool; the children were not told of it.
    let parent_first = bodies
        .iter()
        .find(|b| b.contains("PARENT"))
        .expect("parent request");
    assert!(parent_first.contains("- task: Hand"));
    for child in bodies
        .iter()
        .filter(|b| b.contains("CHILD-A: find") && !b.contains("PARENT"))
    {
        assert!(
            !child.contains("- task: Hand") && !child.contains("\"name\":\"task\""),
            "a child was offered subagents"
        );
    }
    // The parent's last request carries both answers as tool results.
    let last = bodies
        .iter()
        .find(|b| b.contains("\"role\":\"tool\""))
        .expect("final request");
    assert!(last.contains("code A is 4417"), "{last}");
    assert!(last.contains("code B is 9902"), "{last}");
    assert!(last.contains("[subagent session parent-task-"));
}

fn one_call(name: &str, arguments: serde_json::Value) -> String {
    sse(&[
        serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index": 0, "id": format!("call_{name}"),
            "type": "function", "function": {"name": name, "arguments": arguments.to_string()}}]}}]})
        .to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

/// Runs one parent turn against `respond`; returns the final message, the
/// request bodies and the temp folder (workspace `work`, sessions
/// `sessions`).
async fn parent_turn(
    respond: fn(&str) -> String,
    setup: impl FnOnce(&std::path::Path),
) -> (String, Vec<String>, tempfile::TempDir) {
    let (base_url, bodies) = model_server(respond);
    let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("tempdir: {err}"));
    let workspace = temp.path().join("work");
    let root = temp.path().join("sessions");
    std::fs::create_dir_all(&workspace).unwrap_or_else(|err| panic!("workspace: {err}"));
    setup(&workspace);
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        subagents: Some(SubagentHome {
            root: root.clone(),
            parent: "parent".to_string(),
        }),
        ..AgentOptions::default()
    };
    let provider = spec
        .build_for(&workspace, &options)
        .unwrap_or_else(|err| panic!("provider: {err}"));
    let session =
        SessionActor::spawn(SessionConfig::new(&root, provider).with_session_id("parent"))
            .unwrap_or_else(|err| panic!("session: {err}"));
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt("PARENT: delegate").await?.wait().await
    })
    .await
    .unwrap_or_else(|err| panic!("in time: {err}"))
    .unwrap_or_else(|err| panic!("turn: {err}"));
    session
        .shutdown()
        .await
        .unwrap_or_else(|err| panic!("shutdown: {err}"));
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    (summary.message, bodies.try_iter().collect(), temp)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_subagent_is_read_with_job_output() {
    let (message, bodies, _temp) = parent_turn(
        |body| {
            if body.contains("PARENT") {
                if body.contains("code B is 9902") {
                    text("the job said code B is 9902")
                } else if body.contains("\"role\":\"tool\"") {
                    one_call("job_output", serde_json::json!({"id": "job-1", "wait_secs": 30}))
                } else {
                    one_call(
                        "task",
                        serde_json::json!({"prompt": "CHILD-B: find the code", "run_in_background": true}),
                    )
                }
            } else {
                text("code B is 9902")
            }
        },
        |_| {},
    )
    .await;
    assert_eq!(message, "the job said code B is 9902");
    let parent: Vec<&String> = bodies.iter().filter(|b| b.contains("PARENT")).collect();
    assert_eq!(parent.len(), 3);
    assert!(parent[1].contains("Started in the background as job-1"));
    assert!(parent[2].contains("job-1 (task: CHILD-B: find the code) completed"));
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap_or_else(|err| panic!("git: {err}"));
    assert!(status.success(), "git {args:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_subagent_changes_only_its_worktree() {
    let (message, bodies, temp) = parent_turn(
        |body| {
            if body.contains("PARENT") {
                if body.contains("\"role\":\"tool\"") {
                    text("the child worked in a worktree")
                } else {
                    one_call(
                        "task",
                        serde_json::json!({"prompt": "CHILD-W: add made.txt", "isolation": "worktree"}),
                    )
                }
            } else if body.contains("\"role\":\"tool\"") {
                text("added made.txt")
            } else {
                one_call(
                    "apply_patch",
                    serde_json::json!({"patch": "*** Begin Patch\n*** Add File: made.txt\n+made\n*** End Patch"}),
                )
            }
        },
        |workspace| {
            git(workspace, &["init", "-q"]);
            git(workspace, &["config", "user.email", "t@example.com"]);
            git(workspace, &["config", "user.name", "t"]);
            std::fs::write(workspace.join("a.txt"), "a\n").expect("seed");
            git(workspace, &["add", "."]);
            git(workspace, &["commit", "-q", "-m", "seed"]);
        },
    )
    .await;
    assert_eq!(message, "the child worked in a worktree");
    assert!(
        !temp.path().join("work/made.txt").exists(),
        "the child wrote to the parent's workspace"
    );
    let tree = temp.path().join("sessions/worktrees/parent-task-1");
    assert_eq!(
        std::fs::read_to_string(tree.join("made.txt"))
            .expect("made.txt in the worktree")
            .trim(),
        "made"
    );
    let last = bodies
        .iter()
        .rev()
        .find(|b| b.contains("PARENT"))
        .expect("parent request");
    assert!(last.contains("added made.txt"), "{last}");
    assert!(last.contains("worktree kept with changes"), "{last}");
    assert!(last.contains("ramharness/parent-task-1"), "{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_custom_agent_type_gets_its_prompt_and_only_its_tools() {
    let (message, bodies, _temp) = parent_turn(
        |body| {
            if body.contains("FINDER-PROMPT") {
                text("found it in a.txt")
            } else if body.contains("\"role\":\"tool\"") {
                text("done")
            } else {
                one_call(
                    "task",
                    serde_json::json!({"prompt": "CHILD: look", "subagent_type": "finder"}),
                )
            }
        },
        |workspace| {
            let dir = workspace.join(".claude/agents");
            std::fs::create_dir_all(&dir).unwrap_or_else(|err| panic!("dir: {err}"));
            std::fs::write(
                dir.join("finder.md"),
                "---\nname: finder\ndescription: Finds files by name.\ntools: Read, Glob\nmodel: small-model\n---\nFINDER-PROMPT: search, never edit.",
            )
            .unwrap_or_else(|err| panic!("agent: {err}"));
        },
    )
    .await;
    assert_eq!(message, "done");
    let parent = bodies
        .iter()
        .find(|b| b.contains("PARENT") && !b.contains("\"role\":\"tool\""))
        .expect("parent request");
    assert!(parent.contains("subagent_type"), "{parent}");
    assert!(parent.contains("finder: Finds files by name."));
    let child = bodies
        .iter()
        .find(|b| b.contains("FINDER-PROMPT"))
        .expect("child request");
    // The agent's `model:` line: the parent's provider, another model.
    assert!(child.contains("\"model\":\"small-model\""), "{child}");
    assert!(parent.contains("\"model\":\"test-model\""), "{parent}");
    for offered in ["read", "glob"] {
        assert!(
            child.contains(&format!("\"name\":\"{offered}\"")),
            "{offered}"
        );
    }
    for withheld in [
        "bash",
        "pwsh",
        "edit",
        "apply_patch",
        "todo_write",
        "web_fetch",
    ] {
        assert!(
            !child.contains(&format!("\"name\":\"{withheld}\"")),
            "{withheld} was offered"
        );
    }
    let last = bodies
        .iter()
        .find(|b| b.contains("\"role\":\"tool\"") && b.contains("PARENT"))
        .expect("final request");
    assert!(last.contains("found it in a.txt"), "{last}");
}

fn tool_call(name: &str, arguments: serde_json::Value) -> String {
    sse(&[
        serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index": 0, "id": "call_0", "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}}]}}]})
        .to_string(),
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.to_string(),
    ])
}

#[tokio::test(flavor = "multi_thread")]
async fn send_message_continues_a_finished_subagent_with_its_history() {
    let (base_url, bodies) = model_server(|body| {
        let parent = body.contains("PARENT");
        if !parent && body.contains("FOLLOWUP") {
            // The continued child: it remembers only if its history came back.
            text(if body.contains("CHILD-C") {
                "remembered 5150"
            } else {
                "no memory"
            })
        } else if !parent {
            text("noted")
        } else if body.contains("remembered 5150") || body.contains("no memory") {
            text("done")
        } else if body.contains("\"role\":\"tool\"") {
            tool_call(
                "send_message",
                serde_json::json!({"to": "parent-task-1", "message": "FOLLOWUP: which code?"}),
            )
        } else {
            tool_call(
                "task",
                serde_json::json!({"description": "hold", "prompt": "CHILD-C: the code is 5150"}),
            )
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    let root = temp.path().join("sessions");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        subagents: Some(SubagentHome {
            root: root.clone(),
            parent: "parent".to_string(),
        }),
        ..AgentOptions::default()
    };
    let provider = spec.build_for(&workspace, &options).expect("provider");
    let session =
        SessionActor::spawn(SessionConfig::new(&root, provider).with_session_id("parent"))
            .expect("session");
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session
            .prompt("PARENT: hand over a code, then ask")
            .await?
            .wait()
            .await
    })
    .await
    .expect("in time")
    .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(summary.message, "done");
    let bodies: Vec<String> = bodies.try_iter().collect();
    let last = bodies.last().expect("requests");
    assert!(last.contains("remembered 5150"), "{last}");
    assert!(last.contains("[subagent session parent-task-1]"), "{last}");
    // The follow-up went to the same child, not a new one.
    assert!(!root.join("parent-task-2").exists());
    let log = ram_core::history_from_log(&root, "parent-task-1").expect("child log");
    assert_eq!(
        log.messages
            .iter()
            .filter(|m| format!("{m:?}").contains("FOLLOWUP"))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn send_message_refuses_a_session_that_is_not_its_child() {
    let (base_url, bodies) = model_server(|body| {
        if body.contains("\"role\":\"tool\"") {
            text("done")
        } else {
            tool_call(
                "send_message",
                serde_json::json!({"to": "other-task-1", "message": "hi"}),
            )
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    let root = temp.path().join("sessions");
    std::fs::create_dir_all(root.join("other-task-1")).expect("someone else's session");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url,
        model: "test-model".to_string(),
        key_env: None,
        key_required: false,
    };
    let options = AgentOptions {
        profile: "standard".to_string(),
        subagents: Some(SubagentHome {
            root: root.clone(),
            parent: "parent".to_string(),
        }),
        ..AgentOptions::default()
    };
    let provider = spec.build_for(&workspace, &options).expect("provider");
    let session =
        SessionActor::spawn(SessionConfig::new(&root, provider).with_session_id("parent"))
            .expect("session");
    let summary = tokio::time::timeout(Duration::from_secs(60), async {
        session.prompt("PARENT: poke").await?.wait().await
    })
    .await
    .expect("in time")
    .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed);
    let last = bodies.try_iter().last().expect("requests");
    assert!(
        last.contains("no subagent \\\"other-task-1\\\" of this session"),
        "{last}"
    );
}
