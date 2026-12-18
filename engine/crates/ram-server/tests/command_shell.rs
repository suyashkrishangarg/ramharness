//! A slash command's `` !`command` `` lines run as the session's shell
//! calls before the prompt, through PreSkillShellCommand hooks, and only in
//! a trusted workspace (ADR 0021 addendum, commands module).

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// Answers each request with every user message it was sent, joined.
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
            let seen: Vec<String> = asked["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|message| message["role"] == "user")
                .map(|message| match &message["content"] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect();
            let reply = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content": seen.join("\n---\n")}}]}),
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
            );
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

fn python() -> Option<String> {
    ["python", "python3"].into_iter().find_map(|name| {
        std::process::Command::new(name)
            .arg("--version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|_| name.to_string())
    })
}

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
async fn run_command(
    base_url: &str,
    root: &std::path::Path,
    workspace: &std::path::Path,
    trust: ram_policy::ProjectTrust,
) -> String {
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url: base_url.to_string(),
        model: "echoer".to_string(),
        key_env: None,
        key_required: false,
    };
    let server = Server::new(
        ServerConfig::new(root, workspace)
            .with_provider(spec)
            .with_trust(trust)
            .with_checkpoints(false),
    )
    .expect("server");
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    let answer = server
        .handle(
            "session/prompt",
            Some(json!({"session_id": "s", "prompt": "/stat now"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    server.shutdown().await;
    answer["message"].as_str().unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn command_shell_lines_run_before_the_prompt_unless_blocked_or_untrusted() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let base_url = model_server();
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(workspace.join(".ramharness/commands")).expect("workspace");
    std::fs::write(
        workspace.join(".ramharness/commands/stat.md"),
        "Report on !`echo INJECTED-77` and !`echo BLOCKED-1`, for $ARGUMENTS.",
    )
    .expect("command");
    let guard = temp.path().join("guard.py");
    std::fs::write(
        &guard,
        "import json, sys\n\
         d = json.load(sys.stdin)\n\
         if 'BLOCKED' in d['tool_input']['command'] and d['command_name'] == 'stat':\n\
         \x20   print('not that one', file=sys.stderr)\n\
         \x20   sys.exit(2)\n",
    )
    .expect("guard");
    let hook = format!("{python} \"{}\"", guard.display());
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {"PreSkillShellCommand": [
            {"matcher": "PowerShell|Bash", "hooks": [{"type": "command", "command": hook}]},
        ]}})
        .to_string(),
    )
    .expect("settings");

    let trusted = run_command(
        &base_url,
        &temp.path().join("root"),
        &workspace,
        ram_policy::ProjectTrust::Trusted,
    )
    .await;
    assert!(
        trusted.contains("[Output of the shell commands in /stat, run before this prompt]"),
        "{trusted}"
    );
    assert!(trusted.contains("$ echo INJECTED-77\n"), "{trusted}");
    assert!(
        trusted.lines().any(|line| line.trim() == "INJECTED-77"),
        "the command ran: {trusted}"
    );
    assert!(
        trusted.contains(
            "$ echo BLOCKED-1\n(not run: a PreSkillShellCommand hook blocked it: not that one)"
        ),
        "{trusted}"
    );
    assert!(trusted.contains("for now."), "arguments filled: {trusted}");

    let untrusted = run_command(
        &base_url,
        &temp.path().join("root2"),
        &workspace,
        ram_policy::ProjectTrust::Untrusted,
    )
    .await;
    assert!(!untrusted.contains("[Output of"), "{untrusted}");
    assert!(
        untrusted.contains("were not run: the workspace is not trusted"),
        "{untrusted}"
    );
}
