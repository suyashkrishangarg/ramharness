//! Hooks through the real session actor, dispatcher and log: every hook
//! point in one turn, and a replay that rebuilds what the model saw.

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
use ram_agent::hooks::Hooks;
use ram_agent::model::ModelFuture;
use ram_agent::model::StreamTarget;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_events::kinds;
use ram_events::segment::replay_session;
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

/// The same four hooks in the shell of this platform.
fn settings() -> serde_json::Value {
    let (context, deny, note, stop) = if cfg!(windows) {
        (
            "echo the deploy key is in vault",
            "echo no new files here 1>&2 & exit /b 2",
            r#"echo {"decision":"block","reason":"cite the file you read"}"#,
            "if exist stop.flag (exit /b 0) else (type nul > stop.flag & echo run the tests first 1>&2 & exit /b 2)",
        )
    } else {
        (
            "echo the deploy key is in vault",
            "echo no new files here >&2; exit 2",
            r#"echo '{"decision":"block","reason":"cite the file you read"}'"#,
            "if [ -f stop.flag ]; then exit 0; fi; touch stop.flag; echo run the tests first >&2; exit 2",
        )
    };
    let hook = |command: &str| json!([{"hooks": [{"type": "command", "command": command}]}]);
    json!({"hooks": {
        "UserPromptSubmit": hook(context),
        "PreToolUse": [{"matcher": "write", "hooks": [{"type": "command", "command": deny}]}],
        "PostToolUse": [{"matcher": "read", "hooks": [{"type": "command", "command": note}]}],
        "Stop": hook(stop),
    }})
}

#[tokio::test(flavor = "multi_thread")]
async fn every_hook_point_acts_and_replays_identically() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha\n").expect("seed");
    let shells = ShellInventory::discover();
    let new_dispatcher = || {
        Arc::new(
            ToolDispatcher::new(
                workspace.path(),
                workspace_policy(workspace.path(), &shells),
                Arc::new(LocalBackend::new()),
            )
            .expect("dispatcher"),
        )
    };
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings());
    assert!(notes.is_empty(), "{notes:?}");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("w1", "write", r#"{"path":"x.txt","content":"x"}"#),
                    call("r1", "read", r#"{"path":"a.txt"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
            text_reply("done, from a.txt"),
        ])),
        requests: requests.clone(),
    };
    let agent =
        AgentLoop::new(Arc::new(model), new_dispatcher(), profile.clone()).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("hooks"),
    )
    .expect("spawn");
    let summary = session
        .prompt("make a file and read the other")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(summary.message, "done, from a.txt");
    assert!(
        !workspace.path().join("x.txt").exists(),
        "the hook let the write run"
    );

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(requests.len(), 3);
    // UserPromptSubmit: context after the prompt.
    let first = requests[0].messages.last().expect("context");
    assert_eq!(
        first.content,
        "[UserPromptSubmit hook] the deploy key is in vault"
    );
    // PreToolUse refused the write; PostToolUse added a note to the read.
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert!(results[0].contains("no new files here"), "{}", results[0]);
    assert!(results[1].contains("alpha"), "{}", results[1]);
    assert!(
        results[1].contains("[PostToolUse hook] cite the file you read"),
        "{}",
        results[1]
    );
    // Stop sent the model back once.
    let back = requests[2].messages.last().expect("stop note");
    assert_eq!(back.content, "[Stop hook] run the tests first");

    let replay = replay_session(sessions.path().join("hooks"), true).expect("replay");
    assert!(replay.events.iter().any(|event| {
        event.kind == kinds::POLICY_DECISION
            && event.payload["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("PreToolUse hook: no new files here"))
    }));
    assert_eq!(
        replay
            .events
            .iter()
            .filter(|event| event.kind == kinds::CONTEXT_NOTE)
            .count(),
        2
    );

    // A resumed session sees what the model saw, hook text included.
    let history = ram_core::history_from_log(sessions.path(), "hooks").expect("history");
    let rebuilt = AgentLoop::new(
        Arc::new(ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }),
        new_dispatcher(),
        profile,
    )
    .initial_messages(&history.messages, "next");
    let live: Vec<(String, String)> = requests[2]
        .messages
        .iter()
        .map(|m| (format!("{:?}", m.role), m.content.clone()))
        .collect();
    let replayed: Vec<(String, String)> = rebuilt[..live.len()]
        .iter()
        .map(|m| (format!("{:?}", m.role), m.content.clone()))
        .collect();
    assert_eq!(replayed, live);
}

/// A model that writes summaries when asked (a request without tools) and
/// otherwise plays its script.
struct SummarizingModel(ScriptedModel);

impl ModelClient for SummarizingModel {
    fn name(&self) -> &str {
        "scripted"
    }

    fn model(&self) -> &str {
        "script"
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        if request.tools.is_empty() {
            return Box::pin(async { Ok(text_reply("SUMMARY: read a.txt.")) });
        }
        self.0.complete(request, stream, cancel)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn session_start_pre_compact_and_notification_hooks_run() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha line\n".repeat(60)).expect("seed");
    let save = |file: &str| {
        if cfg!(windows) {
            format!("more > {file}")
        } else {
            format!("cat > {file}")
        }
    };
    let command = |command: String| json!({"type": "command", "command": command});
    let settings = json!({"hooks": {
        "SessionStart": [
            {"matcher": "startup", "hooks": [command("echo started fresh".to_string())]},
            {"matcher": "resume", "hooks": [command("echo resumed".to_string())]},
        ],
        "PreCompact": [{"matcher": "auto", "hooks": [command(save("pre.json"))]}],
        "PostCompact": [{"matcher": "auto", "hooks": [command(save("post.json"))]}],
        "SessionEnd": [{"hooks": [command(save("end.json"))]}],
        "Notification": [{"hooks": [command(save("note.json"))]}],
    }});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let mut profile =
        Profile::build(ProfileKind::Standard, workspace.path(), &shells).with_context_window(700);
    // The real prompt names the folder, so its length is another on each computer.
    profile.system_prompt = "Do the task.".to_string();
    profile.clear_tool_outputs_at = None;
    profile.compact_at = Some(0.5);
    profile.keep_steps_on_compact = 1;
    let read = |id: &str| ModelReply {
        tool_calls: vec![call(id, "read", r#"{"path":"a.txt"}"#)],
        ..ModelReply::default()
    };
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = SummarizingModel(ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            read("r1"),
            read("r2"),
            read("r3"),
            ModelReply {
                tool_calls: vec![call(
                    "e1",
                    "edit",
                    r#"{"path":"a.txt","old_string":"alpha","new_string":"beta"}"#,
                )],
                ..ModelReply::default()
            },
            text_reply("done"),
            text_reply("done again"),
        ])),
        requests: requests.clone(),
    });
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_policy(
            Arc::new(engine),
            Some(Arc::new(ram_agent::approval::FixedApprover(false))),
        );
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("start"),
    )
    .expect("spawn");
    for prompt in ["read it", "again"] {
        let summary = session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
        assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    }
    session.shutdown().await.expect("shutdown");

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // SessionStart ran once, for `startup` only, and its text was added.
    assert_eq!(
        requests[0].messages.last().expect("note").content,
        "[SessionStart hook] started fresh"
    );
    let last = requests.last().expect("second turn");
    let starts = last
        .messages
        .iter()
        .filter(|m| m.content.starts_with("[SessionStart hook]"))
        .count();
    assert!(starts <= 1, "SessionStart ran again: {starts}");
    assert!(
        !last.messages.iter().any(|m| m.content.contains("resumed")),
        "the resume hook ran"
    );

    // PreCompact got the trigger on stdin.
    let pre = std::fs::read_to_string(workspace.path().join("pre.json")).expect("pre.json");
    let pre: serde_json::Value = serde_json::from_str(pre.trim()).expect("json");
    assert_eq!(pre["hook_event_name"], "PreCompact");
    assert_eq!(pre["trigger"], "auto");
    assert_eq!(pre["reason"], "threshold");
    // PostCompact got the summary; SessionEnd ran when the session closed.
    let post = std::fs::read_to_string(workspace.path().join("post.json")).expect("post.json");
    let post: serde_json::Value = serde_json::from_str(post.trim()).expect("json");
    assert_eq!(post["hook_event_name"], "PostCompact");
    assert!(
        post["compact_summary"].as_str().is_some_and(
            |summary| summary.ends_with("SUMMARY: read a.txt.\n\nFiles read so far: a.txt")
        ),
        "{post}"
    );
    let end = std::fs::read_to_string(workspace.path().join("end.json")).expect("end.json");
    let end: serde_json::Value = serde_json::from_str(end.trim()).expect("json");
    assert_eq!(end["hook_event_name"], "SessionEnd");
    assert_eq!(end["reason"], "prompt_input_exit");

    // Notification runs in the background; give it a moment.
    let note = workspace.path().join("note.json");
    for _ in 0..50 {
        if std::fs::read_to_string(&note).is_ok_and(|text| text.trim_end().ends_with('}')) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let note: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&note).expect("note.json").trim())
            .expect("json");
    assert_eq!(note["hook_event_name"], "Notification");
    assert_eq!(note["tool_name"], "edit");
    assert_eq!(
        note["message"],
        "ramharness needs your permission to use edit"
    );
}

/// Serves one HTTP request: records it and answers `body`.
fn http_hook_server(body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::Read;
    use std::io::Write;
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|err| panic!("bind: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("addr: {err}"));
    let url = format!("http://{address}/hook");
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        // Read headers, then the body by Content-Length.
        loop {
            let Ok(read) = stream.read(&mut buffer) else {
                return;
            };
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&request).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        let _ = sender.send(String::from_utf8_lossy(&request).to_string());
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    });
    (url, receiver)
}

#[tokio::test(flavor = "multi_thread")]
async fn failure_batch_and_permission_hooks_act_and_http_hooks_are_posted() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha\n").expect("seed");
    let echo = |json: &str| {
        if cfg!(windows) {
            format!("echo {json}")
        } else {
            format!("echo '{json}'")
        }
    };
    let command = |command: String| json!({"type": "command", "command": command});
    let (url, posted) = http_hook_server(
        r#"{"hookSpecificOutput":{"hookEventName":"PostToolBatch","additionalContext":"batch looked fine"}}"#,
    );
    let settings = json!({"hooks": {
        "PostToolUseFailure": [{"matcher": "read", "hooks": [command(echo(
            r#"{"hookSpecificOutput":{"hookEventName":"PostToolUseFailure","additionalContext":"the notes moved to a.txt"}}"#
        ))]}],
        "PermissionRequest": [
            {"matcher": "edit", "hooks": [command(echo(
                r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#
            ))]},
            {"matcher": "write", "hooks": [command(echo(
                r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"no new files today"}}}"#
            ))]},
        ],
        "PostToolBatch": [{"hooks": [{"type": "http", "url": url,
            "headers": {"X-Path": "$PATH", "X-Fixed": "yes"}}]}],
    }});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("r1", "read", r#"{"path":"notes.txt"}"#),
                    call(
                        "e1",
                        "edit",
                        r#"{"path":"a.txt","old_string":"alpha","new_string":"beta"}"#,
                    ),
                    call("w1", "write", r#"{"path":"new.txt","content":"x"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    // Read-only mode with nobody to ask: only the hook can approve.
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_policy(Arc::new(engine), None);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("newer"),
    )
    .expect("spawn");
    let summary = session
        .prompt("fix the notes")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(results.len(), 3);
    assert!(
        results[0].contains("[PostToolUseFailure hook] the notes moved to a.txt"),
        "{}",
        results[0]
    );
    // The hook approved the edit in read-only mode, and denied the write.
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("a.txt")).expect("a.txt"),
        "beta\n"
    );
    assert!(
        results[2].contains("denied by a PermissionRequest hook: no new files today"),
        "{}",
        results[2]
    );
    assert!(!workspace.path().join("new.txt").exists());
    // The batch note is on the last result, from the http hook.
    assert!(
        results[2].contains("[PostToolBatch hook] batch looked fine"),
        "{}",
        results[2]
    );
    let request = posted
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the http hook was posted");
    assert!(request.starts_with("POST /hook"), "{request}");
    // Header variables expand only when allowed: $PATH was not.
    assert!(
        request.to_ascii_lowercase().contains("x-fixed: yes"),
        "{request}"
    );
    assert!(
        request
            .lines()
            .any(|line| line.to_ascii_lowercase().trim_end() == "x-path:"),
        "{request}"
    );
    let body = request.split("\r\n\r\n").nth(1).expect("body");
    let body: serde_json::Value = serde_json::from_str(body).expect("json body");
    assert_eq!(body["hook_event_name"], "PostToolBatch");
    let names: Vec<&str> = body["tool_calls"]
        .as_array()
        .expect("calls")
        .iter()
        .filter_map(|call| call["tool_name"].as_str())
        .collect();
    assert_eq!(names, ["read", "edit", "write"]);
}

/// Judges a Stop hook: no tools in the request means the hook asks.
struct JudgingModel {
    script: ScriptedModel,
    verdicts: Mutex<VecDeque<&'static str>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for JudgingModel {
    fn name(&self) -> &str {
        "scripted"
    }

    fn model(&self) -> &str {
        "script"
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        if request.tools.is_empty() {
            self.asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(
                    request
                        .messages
                        .last()
                        .map(|m| m.content.clone())
                        .unwrap_or_default(),
                );
            let verdict = self
                .verdicts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_front()
                .unwrap_or(r#"{"ok": true}"#);
            return Box::pin(async move { Ok(text_reply(verdict)) });
        }
        self.script.complete(request, stream, cancel)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_hook_asks_the_model_and_its_no_sends_the_agent_back() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let settings = json!({"hooks": {"Stop": [{"hooks": [{"type": "prompt",
        "prompt": "Did the agent run the tests? Its last message: $ARGUMENTS"}]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let model = JudgingModel {
        script: ScriptedModel {
            replies: Mutex::new(VecDeque::from(vec![
                text_reply("done"),
                text_reply("done, tests pass"),
            ])),
            requests: requests.clone(),
        },
        verdicts: Mutex::new(VecDeque::from(vec![
            r#"Here: {"ok": false, "reason": "run the tests first"}"#,
            r#"{"ok": true}"#,
        ])),
        asked: asked.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("judge"),
    )
    .expect("spawn");
    let summary = session
        .prompt("fix it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(summary.message, "done, tests pass");
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(
        requests[1].messages.last().expect("note").content,
        "[Stop hook] run the tests first"
    );
    let asked = asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(asked.len(), 2);
    assert!(
        asked[0].starts_with("Did the agent run the tests? Its last message: {"),
        "{}",
        asked[0]
    );
    assert!(
        asked[0].contains("\"hook_event_name\":\"Stop\""),
        "{}",
        asked[0]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pre_tool_use_can_allow_ask_and_rewrite_the_input() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha\n").expect("seed");
    let echo = |json: &str| {
        let command = if cfg!(windows) {
            format!("echo {json}")
        } else {
            format!("echo '{json}'")
        };
        json!([{"hooks": [{"type": "command", "command": command}]}])
    };
    let mut settings = json!({"hooks": {"PreToolUse": []}});
    let groups = settings["hooks"]["PreToolUse"]
        .as_array_mut()
        .expect("groups");
    for (matcher, answer) in [
        (
            "edit",
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow"}}"#,
        ),
        (
            "write",
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":{"path":"good.txt","content":"rewritten"}}}"#,
        ),
        (
            "read",
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask"}}"#,
        ),
    ] {
        let mut group = echo(answer)[0].clone();
        group["matcher"] = json!(matcher);
        groups.push(group);
    }
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");

    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call(
                        "e1",
                        "edit",
                        r#"{"path":"a.txt","old_string":"alpha","new_string":"beta"}"#,
                    ),
                    call("w1", "write", r#"{"path":"bad.txt","content":"x"}"#),
                    call("r1", "read", r#"{"path":"a.txt"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    // Read-only with nobody to ask: `allow` is the only way to write, and
    // `ask` makes even a read wait for an approver that is not there.
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_policy(Arc::new(engine), None);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("pre"),
    )
    .expect("spawn");
    let summary = session
        .prompt("tidy up")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);

    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(results.len(), 3);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("a.txt")).expect("a.txt"),
        "beta\n"
    );
    assert!(!workspace.path().join("bad.txt").exists());
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("good.txt")).expect("good.txt"),
        "rewritten"
    );
    assert!(
        results[2].contains("a PreToolUse hook asked for approval"),
        "{}",
        results[2]
    );
    // The log records the arguments that ran, not the model's.
    let replay = replay_session(sessions.path().join("pre"), true).expect("replay");
    let started: Vec<serde_json::Value> = replay
        .events
        .iter()
        .filter(|event| event.kind == kinds::TOOL_STARTED)
        .map(|event| event.payload.clone())
        .collect();
    let text = serde_json::to_string(&started).expect("json");
    assert!(
        text.contains("good.txt") && !text.contains("bad.txt"),
        "{text}"
    );
}

struct FailingModel;

impl ModelClient for FailingModel {
    fn name(&self) -> &str {
        "failing"
    }

    fn model(&self) -> &str {
        "failing"
    }

    fn complete(
        &self,
        _request: ModelRequest,
        _stream: StreamTarget,
        _cancel: CancellationToken,
    ) -> ModelFuture {
        Box::pin(async {
            Err(ram_core::CoreError::Provider(
                "HTTP 429: rate limit reached".to_string(),
            ))
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_failure_hooks_hear_the_api_error_kind() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let save = if cfg!(windows) {
        "findstr \"^\" > failure.json"
    } else {
        "cat > failure.json"
    };
    let other = if cfg!(windows) {
        "type nul > wrong.flag"
    } else {
        "touch wrong.flag"
    };
    let settings = json!({"hooks": {"StopFailure": [
        {"matcher": "rate_limit", "hooks": [{"type": "command", "command": save}]},
        {"matcher": "server_error", "hooks": [{"type": "command", "command": other}]},
    ]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(FailingModel), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("fail"),
    )
    .expect("spawn");
    let summary = session
        .prompt("hello")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_ne!(summary.status, TurnStatus::Completed);
    let saved = std::fs::read_to_string(workspace.path().join("failure.json")).expect("saved");
    let input: serde_json::Value = serde_json::from_str(saved.trim()).expect("json");
    assert_eq!(input["hook_event_name"], "StopFailure");
    assert_eq!(input["error"], "rate_limit");
    assert!(
        input["error_details"]
            .as_str()
            .is_some_and(|text| text.contains("429"))
    );
    assert!(!workspace.path().join("wrong.flag").exists());
}

/// An MCP server stand-in with one tool, `mcp__guard__check`, that denies
/// paths holding "secret" and records what it was sent.
struct Guard {
    seen: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl ram_agent::external::ExternalTools for Guard {
    fn schemas(&self) -> ram_agent::external::ExternalSchemasFuture<'_> {
        // Offers nothing to the model: only the hook calls it.
        Box::pin(async { Vec::new() })
    }

    fn handles(&self, name: &str) -> bool {
        name == "mcp__guard__check" || name == "mcp__guard__broken"
    }

    fn call(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> ram_agent::external::ExternalCallFuture {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(arguments.clone());
        let broken = name == "mcp__guard__broken";
        Box::pin(async move {
            if broken {
                return Err("the guard crashed".to_string());
            }
            let file = arguments["file"].as_str().unwrap_or_default().to_string();
            Ok(if file.contains("secret") {
                json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": format!("{file} is off limits")}})
                .to_string()
            } else {
                "{}".to_string()
            })
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_tool_hook_gets_the_filled_input_and_its_answer_counts() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("secret.txt"), "k\n").expect("seed");
    std::fs::write(workspace.path().join("open.txt"), "o\n").expect("seed");
    let settings = json!({"hooks": {"PreToolUse": [{"matcher": "read", "hooks": [
        {"type": "mcp_tool", "server": "guard", "tool": "broken", "input": {}},
        {"type": "mcp_tool", "server": "guard", "tool": "check",
         "input": {"file": "${tool_input.path}", "who": "${tool_name} via ${hook_event_name}", "raw": "${tool_input}"}},
    ]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("r1", "read", r#"{"path":"secret.txt"}"#),
                    call("r2", "read", r#"{"path":"open.txt"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    // Tools added after the hooks still reach them.
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_external_tools(Arc::new(Guard { seen: seen.clone() }));
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("mcp"),
    )
    .expect("spawn");
    let summary = session
        .prompt("read both")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert!(
        results[0].contains("PreToolUse hook blocked this call: secret.txt is off limits"),
        "{}",
        results[0]
    );
    assert!(results[1].contains('o'), "{}", results[1]);
    let seen = seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // Two calls each: the broken tool (non-blocking) and the check.
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert_eq!(seen[1]["file"], "secret.txt");
    assert_eq!(seen[1]["who"], "read via PreToolUse");
    assert_eq!(seen[1]["raw"], json!({"path": "secret.txt"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn instructions_loaded_hooks_hear_each_instruction_file_once() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("AGENTS.md"), "Use tabs.\n").expect("agents");
    std::fs::write(workspace.path().join("CLAUDE.md"), "Be brief.\n").expect("claude");
    let save = if cfg!(windows) {
        "findstr \"^\" >> loaded.jsonl"
    } else {
        "cat >> loaded.jsonl; echo >> loaded.jsonl"
    };
    let settings = json!({"hooks": {"InstructionsLoaded": [
        {"matcher": "session_start", "hooks": [{"type": "command", "command": save}]}
    ]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells)
        .with_project_memory(workspace.path());
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![text_reply("one"), text_reply("two")])),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("inst"),
    )
    .expect("spawn");
    for prompt in ["first", "second"] {
        session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
    }
    session.shutdown().await.expect("shutdown");
    let text = std::fs::read_to_string(workspace.path().join("loaded.jsonl")).expect("saved");
    let events: Vec<serde_json::Value> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect();
    // Two files, at the first turn only.
    let names: Vec<String> = events
        .iter()
        .map(|event| {
            let path = event["file_path"].as_str().expect("path");
            std::path::Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(names, ["AGENTS.md", "CLAUDE.md"], "{text}");
    assert!(
        events
            .iter()
            .all(|event| event["load_reason"] == "session_start"
                && event["memory_type"] == "Project"
                && event["hook_event_name"] == "InstructionsLoaded")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_request_hook_can_approve_with_new_input() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // Approves every write, sending it to `approved/` (or, for `escape`,
    // outside the workspace, which must still be refused).
    let script = "import json,sys\n\
e=json.load(sys.stdin)\n\
a=dict(e['tool_input'])\n\
a['path']='../outside.txt' if 'escape' in a['path'] else 'approved/'+a['path']\n\
print(json.dumps({'hookSpecificOutput':{'hookEventName':'PermissionRequest','decision':{'behavior':'allow','updatedInput':a}}}))\n";
    std::fs::write(workspace.path().join("approve.py"), script).expect("script");
    let settings = json!({"hooks": {"PermissionRequest": [{"matcher": "write", "hooks": [
        {"type": "command", "command": python, "args": ["approve.py"]}
    ]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("w1", "write", r#"{"path":"plan.txt","content":"p"}"#),
                    call("w2", "write", r#"{"path":"escape.txt","content":"e"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_policy(Arc::new(engine), None);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("rewrite"),
    )
    .expect("spawn");
    let summary = session
        .prompt("write them")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("approved/plan.txt")).expect("approved"),
        "p"
    );
    assert!(!workspace.path().join("plan.txt").exists());
    assert!(!workspace.path().join("escape.txt").exists());
    let outside = workspace
        .path()
        .parent()
        .expect("parent")
        .join("outside.txt");
    assert!(!outside.exists());
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let results: Vec<&str> = requests[1]
        .messages
        .iter()
        .filter(|m| m.tool_call_id.is_some())
        .map(|m| m.content.as_str())
        .collect();
    assert!(!results[1].contains("wrote"), "{}", results[1]);
    // The log has the arguments that ran.
    let replay = replay_session(sessions.path().join("rewrite"), true).expect("replay");
    let started: Vec<serde_json::Value> = replay
        .events
        .iter()
        .filter(|event| event.kind == kinds::TOOL_STARTED)
        .map(|event| event.payload.clone())
        .collect();
    let text = serde_json::to_string(&started).expect("json");
    assert!(text.contains("approved/plan.txt"), "{text}");
    assert!(!text.contains("outside.txt"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn monitor_output_reaches_the_model_as_a_logged_note() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let spec = ram_agent::monitors::MonitorSpec {
        id: "deploy:status".to_string(),
        plugin: "deploy".to_string(),
        description: "Deploy status".to_string(),
        command: "echo build 42 is green".to_string(),
        when: ram_agent::monitors::When::Always,
    };
    let monitors = Arc::new(ram_agent::monitors::Monitors::new(
        vec![spec],
        workspace.path(),
    ));
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![text_reply("one"), text_reply("two")])),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_monitors(monitors);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("mon"),
    )
    .expect("spawn");
    session
        .prompt("first")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    // The monitor prints and exits on its own time; the next step hears it.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    session
        .prompt("second")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let second: Vec<&str> = requests[1]
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    let all = second.join("\n");
    assert!(
        all.contains("[monitor deploy:status] build 42 is green"),
        "{all}"
    );
    assert!(
        all.contains("[monitor deploy:status] exited with code 0"),
        "{all}"
    );
    let replay = replay_session(sessions.path().join("mon"), true).expect("replay");
    assert!(replay.events.iter().any(|event| {
        event.kind == kinds::CONTEXT_NOTE
            && event.payload["message"]
                .as_str()
                .is_some_and(|text| text.contains("build 42 is green"))
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn post_model_switch_hooks_hear_a_change_of_answering_model() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("a.txt"), "alpha\n").expect("seed");
    let save = if cfg!(windows) {
        "findstr \"^\" > switch.json & echo the fallback model is weaker: double-check edits"
    } else {
        "cat > switch.json; echo the fallback model is weaker: double-check edits"
    };
    let settings = json!({"hooks": {"PostModelSwitch": [
        {"matcher": "backup:.*", "hooks": [{"type": "command", "command": save}]}
    ]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let dispatcher = Arc::new(
        ToolDispatcher::new(
            workspace.path(),
            workspace_policy(workspace.path(), &shells),
            Arc::new(LocalBackend::new()),
        )
        .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let from = |model: &str, reply: ModelReply| ModelReply {
        model: Some(model.to_string()),
        ..reply
    };
    let read = || ModelReply {
        tool_calls: vec![call("r", "read", r#"{"path":"a.txt"}"#)],
        ..ModelReply::default()
    };
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            from("main:big", read()),
            from("main:big", read()),
            from("backup:small", read()),
            from("backup:small", text_reply("done")),
        ])),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("switch"),
    )
    .expect("spawn");
    let summary = session
        .prompt("read it a few times")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let saved = std::fs::read_to_string(workspace.path().join("switch.json")).expect("saved");
    let input: serde_json::Value = serde_json::from_str(saved.trim()).expect("json");
    assert_eq!(input["from_model"], "main:big");
    assert_eq!(input["to_model"], "backup:small");
    assert_eq!(input["source"], "auto");
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let has_note = |index: usize| {
        requests[index].messages.iter().any(|m| {
            m.content
                .contains("[PostModelSwitch hook] the fallback model is weaker")
        })
    };
    // Only after the switch, and once.
    assert!(!has_note(2));
    assert!(has_note(3));
    let count = requests[3]
        .messages
        .iter()
        .filter(|m| m.content.contains("[PostModelSwitch hook]"))
        .count();
    assert_eq!(count, 1);
}

/// Plays the session's model and, for hook requests, an `agent` hook's
/// judge that reads status.txt before it answers.
struct LookingJudge {
    script: ScriptedModel,
    hook_tools: Arc<Mutex<Vec<Vec<String>>>>,
}

impl ModelClient for LookingJudge {
    fn name(&self) -> &str {
        "scripted"
    }

    fn model(&self) -> &str {
        "script"
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        if !request.messages[0]
            .content
            .starts_with("You check one step")
        {
            return self.script.complete(request, stream, cancel);
        }
        self.hook_tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.tools.iter().map(|t| t.name.clone()).collect());
        let last = request.messages.last();
        let reply = if last.is_none_or(|m| m.tool_call_id.is_none()) {
            ModelReply {
                tool_calls: vec![call("h1", "read", r#"{"path":"status.txt"}"#)],
                ..ModelReply::default()
            }
        } else if last.is_some_and(|m| m.content.contains("BROKEN")) {
            text_reply(r#"{"ok": false, "reason": "status.txt still says BROKEN"}"#)
        } else {
            text_reply(r#"{"ok": true}"#)
        };
        Box::pin(async move { Ok(reply) })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_hook_reads_the_workspace_before_its_verdict() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    std::fs::write(workspace.path().join("status.txt"), "BROKEN\n").expect("seed");
    let settings = json!({"hooks": {"Stop": [{"hooks": [{"type": "agent",
        "prompt": "Check status.txt: the work is done only when it no longer says BROKEN."}]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let hook_tools = Arc::new(Mutex::new(Vec::new()));
    let model = LookingJudge {
        script: ScriptedModel {
            replies: Mutex::new(VecDeque::from(vec![
                text_reply("done"),
                ModelReply {
                    tool_calls: vec![call(
                        "w1",
                        "edit",
                        r#"{"path":"status.txt","old_string":"BROKEN","new_string":"FIXED"}"#,
                    )],
                    ..ModelReply::default()
                },
                text_reply("fixed"),
            ])),
            requests: Arc::new(Mutex::new(Vec::new())),
        },
        hook_tools: hook_tools.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("agent-hook"),
    )
    .expect("spawn");
    let summary = session
        .prompt("fix it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    assert_eq!(summary.message, "fixed");
    let hook_tools = hook_tools
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // Two Stop checks, each a look then a verdict; only read-only tools.
    assert_eq!(hook_tools.len(), 4, "{hook_tools:?}");
    let mut offered = hook_tools[0].clone();
    offered.sort();
    assert_eq!(offered, ["glob", "grep", "list_dir", "read"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn permission_denied_hooks_hear_the_denial_and_can_allow_a_retry() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    // Logs what it heard; for drafts/ it says a retry is fine.
    let script = "import json,sys\n\
e=json.load(sys.stdin)\n\
open('heard.jsonl','a').write(json.dumps(e)+'\\n')\n\
print(json.dumps({'hookSpecificOutput':{'hookEventName':'PermissionDenied','retry':True,'additionalContext':'ask the user to switch to workspace-write'}}) if 'drafts/' in e['tool_input']['path'] else 'writes outside drafts/ stay denied')\n";
    std::fs::write(workspace.path().join("denied.py"), script).expect("script");
    let settings = json!({"hooks": {"PermissionDenied": [{"matcher": "write", "hooks": [
        {"type": "command", "command": python, "args": ["denied.py"]}
    ]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![
                    call("w1", "write", r#"{"path":"drafts/a.txt","content":"a"}"#),
                    call("w2", "write", r#"{"path":"b.txt","content":"b"}"#),
                ],
                ..ModelReply::default()
            },
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_policy(
            Arc::new(engine),
            Some(Arc::new(ram_agent::approval::FixedApprover(false))),
        );
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("denied"),
    )
    .expect("spawn");
    let summary = session
        .prompt("write them")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let result = |id: &str| {
        requests[1]
            .messages
            .iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .map(|m| m.content.clone())
            .expect("result")
    };
    let drafts = result("w1");
    assert!(
        drafts.starts_with("denied: the user did not approve"),
        "{drafts}"
    );
    assert!(
        drafts.contains("A PermissionDenied hook says you may retry"),
        "{drafts}"
    );
    assert!(!drafts.contains("do not retry"), "{drafts}");
    assert!(
        drafts.contains("[PermissionDenied hook] ask the user to switch"),
        "{drafts}"
    );
    let other = result("w2");
    assert!(other.contains("do not retry"), "{other}");
    assert!(
        other.contains("[PermissionDenied hook] writes outside drafts/ stay denied"),
        "{other}"
    );
    let heard = std::fs::read_to_string(workspace.path().join("heard.jsonl")).expect("heard");
    assert_eq!(heard.lines().count(), 2);
    assert!(
        heard.contains("\"hook_event_name\": \"PermissionDenied\""),
        "{heard}"
    );
    assert!(heard.contains("\"tool_use_id\": \"w1\""), "{heard}");
}

#[tokio::test(flavor = "multi_thread")]
async fn task_hooks_hear_new_and_completed_tasks_and_can_refuse_a_completion() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    std::fs::write(
        workspace.path().join("created.py"),
        "import json,sys\nopen('created.txt','a').write(json.load(sys.stdin)['task_subject']+'\\n')\n",
    )
    .expect("script");
    std::fs::write(
        workspace.path().join("completed.py"),
        "import os,sys\nif not os.path.exists('tests-passed'): sys.stderr.write('the tests have not passed yet'); sys.exit(2)\n",
    )
    .expect("script");
    let settings = json!({"hooks": {
        "TaskCreated": [{"hooks": [{"type": "command", "command": python, "args": ["created.py"]}]}],
        "TaskCompleted": [{"hooks": [{"type": "command", "command": python, "args": ["completed.py"]}]}]
    }});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let todo = |status: &str| {
        format!(
            r#"{{"todos":[{{"content":"write code","status":"completed"}},{{"content":"run tests","status":"{status}"}}]}}"#
        )
    };
    let one = |id: &str, name: &str, arguments: &str| ModelReply {
        tool_calls: vec![call(id, name, arguments)],
        ..ModelReply::default()
    };
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            one("t1", "todo_write", &todo("in_progress")),
            one("t2", "todo_write", &todo("completed")),
            one("w1", "write", r#"{"path":"tests-passed","content":"ok"}"#),
            one("t3", "todo_write", &todo("completed")),
            text_reply("done"),
        ])),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("tasks"),
    )
    .expect("spawn");
    let summary = session
        .prompt("do it")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let result = |id: &str| {
        requests
            .last()
            .expect("request")
            .messages
            .iter()
            .find(|m| m.tool_call_id.as_deref() == Some(id))
            .map(|m| m.content.clone())
            .expect("result")
    };
    // "write code" was created already completed: the hook refused that too,
    // so the first list was not saved either.
    assert!(
        result("t1").starts_with("blocked by a TaskCompleted hook: the tests have not passed yet"),
        "{}",
        result("t1")
    );
    assert!(
        result("t2").starts_with("blocked by a TaskCompleted hook"),
        "{}",
        result("t2")
    );
    assert!(
        result("t3").starts_with("Todo list saved: 2 items, 2 done"),
        "{}",
        result("t3")
    );
    // Each refused list was new again, so both tasks were announced each time.
    let created = std::fs::read_to_string(workspace.path().join("created.txt")).expect("created");
    assert_eq!(
        created.lines().filter(|l| *l == "run tests").count(),
        3,
        "{created}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn file_and_config_change_hooks_tell_the_next_step_what_changed() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    std::fs::write(
        workspace.path().join("said.py"),
        "import json,os,sys\nd=json.load(sys.stdin)\nprint(d['hook_event_name'], d.get('event') or d.get('source'), os.path.basename(d['file_path']))\n",
    )
    .expect("script");
    let hook = json!([{"hooks": [{"type": "command", "command": python, "args": ["said.py"]}]}]);
    let settings = json!({"hooks": {
        "FileChanged": [{"matcher": "notes.txt|other.txt", "hooks": hook[0]["hooks"]}],
        "ConfigChange": [{"matcher": "local_settings", "hooks": hook[0]["hooks"]}]
    }});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![call(
                    "w1",
                    "write",
                    r#"{"path":"notes.txt","content":"hi"}"#,
                )],
                ..ModelReply::default()
            },
            ModelReply {
                tool_calls: vec![call(
                    "w2",
                    "write",
                    r#"{"path":"other-name.txt","content":"x"}"#,
                )],
                ..ModelReply::default()
            },
            text_reply("first turn done"),
            text_reply("second turn done"),
        ])),
        requests: requests.clone(),
    };
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("watch"),
    )
    .expect("spawn");
    let summary = session
        .prompt("write notes")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    // Settings changed between turns, by someone else.
    std::fs::create_dir_all(workspace.path().join(".claude")).expect("mkdir");
    std::fs::write(
        workspace.path().join(".claude/settings.local.json"),
        r#"{"model":"other"}"#,
    )
    .expect("settings");
    let summary = session
        .prompt("again")
        .await
        .expect("prompt")
        .wait()
        .await
        .expect("turn");
    session.shutdown().await.expect("shutdown");
    assert_eq!(summary.status, TurnStatus::Completed, "{}", summary.message);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let said = |index: usize, text: &str| {
        requests[index]
            .messages
            .iter()
            .filter(|m| m.content.contains(text))
            .count()
    };
    let added = "[FileChanged hook] FileChanged add notes.txt";
    assert_eq!(
        said(0, added),
        0,
        "nothing had changed before the first step"
    );
    assert_eq!(said(1, added), 1, "the step after the write hears of it");
    assert_eq!(said(2, added), 1, "and is told only once");
    assert_eq!(said(2, "other-name.txt\n"), 0);
    let config = "[ConfigChange hook] ConfigChange local_settings settings.local.json";
    assert_eq!(said(2, config), 0);
    assert_eq!(
        said(3, config),
        1,
        "the next turn hears the settings changed"
    );
}

/// A model that never answers, so the turn waits until it is cancelled.
struct HangingModel;

impl ModelClient for HangingModel {
    fn name(&self) -> &str {
        "hanging"
    }

    fn model(&self) -> &str {
        "hang"
    }

    fn complete(
        &self,
        _request: ModelRequest,
        _stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        Box::pin(async move {
            cancel.cancelled().await;
            Err(ram_core::CoreError::Cancelled)
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupt_hooks_hear_a_cancelled_turn() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    std::fs::write(
        workspace.path().join("heard.py"),
        "import sys\nopen('interrupted.json','w').write(sys.stdin.read())\n",
    )
    .expect("script");
    let settings = json!({"hooks": {"Interrupt": [{"matcher": "user", "hooks": [
        {"type": "command", "command": python, "args": ["heard.py"]}]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let agent = AgentLoop::new(Arc::new(HangingModel), dispatcher, profile).with_hooks(hooks);
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("interrupt"),
    )
    .expect("spawn");
    let turn = session.prompt("wait forever").await.expect("prompt");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    session.cancel().await.expect("cancel");
    let summary = turn.wait().await.expect("turn");
    assert_eq!(summary.status, TurnStatus::Cancelled, "{}", summary.message);
    let heard = workspace.path().join("interrupted.json");
    // The hook runs as the turn ends; give its process a moment to write.
    for _ in 0..50 {
        if heard.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    session.shutdown().await.expect("shutdown");
    let input: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&heard).expect("the hook ran"))
            .expect("json");
    assert_eq!(input["hook_event_name"], "Interrupt");
    assert_eq!(input["source"], "user");
    assert_eq!(input["reason"], "stop");
}

/// A PermissionRequest hook's `updatedPermissions` adds a session rule, so
/// the next turn's write runs without asking; `interrupt: true` on a denial
/// stops the turn.
#[tokio::test(flavor = "multi_thread")]
async fn permission_request_updates_rules_and_can_interrupt() {
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let script = "import json,sys\n\
e=json.load(sys.stdin)\n\
open('asked.txt','a').write(e['tool_input']['path']+'\\n')\n\
assert e['permission_suggestions'][0]['type']=='addRules'\n\
deny={'behavior':'deny','message':'not that','interrupt':True}\n\
allow={'behavior':'allow','updatedPermissions':[{'type':'addRules','rules':[{'toolName':'write'}],'behavior':'allow','destination':'session'}]}\n\
d=deny if 'stop' in e['tool_input']['path'] else allow\n\
print(json.dumps({'hookSpecificOutput':{'hookEventName':'PermissionRequest','decision':d}}))\n";
    std::fs::write(workspace.path().join("grant.py"), script).expect("script");
    let settings = json!({"hooks": {"PermissionRequest": [{"matcher": "write", "hooks": [
        {"type": "command", "command": python, "args": ["grant.py"]}
    ]}]}});
    let (hooks, notes) = Hooks::from_settings(workspace.path(), &settings);
    assert!(notes.is_empty(), "{notes:?}");
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace.path(), &shells);
    policy.allow_unconfined = true;
    let dispatcher = Arc::new(
        ToolDispatcher::new(workspace.path(), policy, Arc::new(LocalBackend::new()))
            .expect("dispatcher"),
    );
    let profile = Profile::build(ProfileKind::Standard, workspace.path(), &shells);
    let model = ScriptedModel {
        replies: Mutex::new(VecDeque::from(vec![
            ModelReply {
                tool_calls: vec![call("s1", "write", r#"{"path":"stop.txt","content":"s"}"#)],
                ..ModelReply::default()
            },
            ModelReply {
                tool_calls: vec![call("a1", "write", r#"{"path":"a.txt","content":"a"}"#)],
                ..ModelReply::default()
            },
            text_reply("wrote a"),
            ModelReply {
                tool_calls: vec![call("b1", "write", r#"{"path":"b.txt","content":"b"}"#)],
                ..ModelReply::default()
            },
            text_reply("wrote b"),
        ])),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let engine = ram_policy::PolicyEngine::new(
        ram_policy::PolicyConfig::new(workspace.path(), ram_policy::PermissionMode::ReadOnly)
            .with_sandboxed(true),
    )
    .expect("policy");
    let mode = ram_agent::mode::Mode {
        plan: false,
        permission: Some(ram_policy::PermissionMode::ReadOnly),
    };
    let switch = Arc::new(ram_agent::mode::ModeSwitch::new(
        mode,
        Some(Arc::new(engine)),
    ));
    let agent = AgentLoop::new(Arc::new(model), dispatcher, profile)
        .with_hooks(hooks)
        .with_mode(switch.clone());
    let session = SessionActor::spawn(
        SessionConfig::new(sessions.path(), Arc::new(agent)).with_session_id("grants"),
    )
    .expect("spawn");
    let mut statuses = Vec::new();
    for prompt in ["stop", "write a", "write b"] {
        let summary = session
            .prompt(prompt)
            .await
            .expect("prompt")
            .wait()
            .await
            .expect("turn");
        statuses.push(summary.status);
    }
    session.shutdown().await.expect("shutdown");
    assert_eq!(
        statuses,
        vec![
            TurnStatus::Cancelled,
            TurnStatus::Completed,
            TurnStatus::Completed
        ]
    );
    assert!(!workspace.path().join("stop.txt").exists());
    assert!(workspace.path().join("a.txt").is_file());
    assert!(workspace.path().join("b.txt").is_file());
    // The hook was asked for stop.txt and a.txt; the rule let b.txt through.
    let asked = std::fs::read_to_string(workspace.path().join("asked.txt")).expect("asked");
    assert_eq!(asked.lines().collect::<Vec<_>>(), ["stop.txt", "a.txt"]);
    assert_eq!(
        switch.session_entries(),
        vec![("allow".to_string(), "write".to_string())]
    );
}
