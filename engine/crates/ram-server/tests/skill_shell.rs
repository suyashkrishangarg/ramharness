//! A skill's `` !`command` `` lines run as the session's shell calls when
//! the model loads it, through PreSkillShellCommand hooks (`origin: skill`,
//! `invoked_by: model`), and for a workspace skill only in a trusted
//! workspace (ADR 0021 addendum, skills module).

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

/// Loads the `probe` skill on the first request; then answers with the
/// tool results it was sent.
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
            let results: Vec<String> = asked["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|message| message["role"] == "tool")
                .map(|message| message["content"].as_str().unwrap_or_default().to_string())
                .collect();
            let reply = if results.is_empty() {
                let call = json!({"choices":[{"delta":{"tool_calls":[{
                    "index": 0, "id": "call_1", "type": "function",
                    "function": {"name": "skill", "arguments": "{\"name\":\"probe\"}"}
                }]}}]});
                format!(
                    "data: {call}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#
                )
            } else {
                format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({"choices":[{"delta":{"content": results.join("\n---\n")}}]}),
                    r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
                )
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
async fn load_skill(
    base_url: &str,
    root: &std::path::Path,
    workspace: &std::path::Path,
    trust: ram_policy::ProjectTrust,
) -> String {
    let spec = ProviderSpec::Chat {
        name: "compatible",
        base_url: base_url.to_string(),
        model: "loader".to_string(),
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
            Some(json!({"session_id": "s", "prompt": "check the build"})),
            &NullNotifier,
        )
        .await
        .expect("prompt");
    server.shutdown().await;
    answer["message"].as_str().unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::expect_used)] // a test: a failed setup should panic
async fn skill_shell_lines_run_when_the_model_loads_it_unless_blocked_or_untrusted() {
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
        std::env::set_var("RAMHARNESS_NO_BUILTIN_SKILLS", "1");
    }
    let workspace = temp.path().join("work");
    let skill = workspace.join(".ramharness/skills/probe");
    std::fs::create_dir_all(&skill).expect("skill");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: probe\ndescription: Checks the build.\n---\n\
         Status: !`echo SKILL-OUT-42`\nAlso !`echo BLOCKED-9`\n",
    )
    .expect("SKILL.md");
    let guard = temp.path().join("guard.py");
    std::fs::write(
        &guard,
        "import json, sys\n\
         d = json.load(sys.stdin)\n\
         ok = d['origin'] == 'skill' and d['invoked_by'] == 'model' and d['command_name'] == 'probe'\n\
         if not ok or 'BLOCKED' in d['tool_input']['command']:\n\
         \x20   print('blocked by policy' if ok else 'wrong payload: ' + json.dumps(d), file=sys.stderr)\n\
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

    let trusted = load_skill(
        &base_url,
        &temp.path().join("root"),
        &workspace,
        ram_policy::ProjectTrust::Trusted,
    )
    .await;
    assert!(trusted.contains("# Skill: probe"), "{trusted}");
    assert!(
        trusted.contains("[Output of this skill's shell commands, run as it loaded]"),
        "{trusted}"
    );
    assert!(
        trusted.lines().any(|line| line.trim() == "SKILL-OUT-42"),
        "the command ran: {trusted}"
    );
    assert!(
        trusted.contains(
            "$ echo BLOCKED-9\n(not run: a PreSkillShellCommand hook blocked it: blocked by policy)"
        ),
        "{trusted}"
    );

    let untrusted = load_skill(
        &base_url,
        &temp.path().join("root2"),
        &workspace,
        ram_policy::ProjectTrust::Untrusted,
    )
    .await;
    assert!(untrusted.contains("# Skill: probe"), "{untrusted}");
    assert!(!untrusted.contains("[Output of"), "{untrusted}");
    assert!(
        untrusted.contains("were not run: the workspace is not trusted"),
        "{untrusted}"
    );
}
