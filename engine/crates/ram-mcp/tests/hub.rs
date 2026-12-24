//! The hub against a real stdio server (Python, no SDK).
#![allow(clippy::expect_used)]

use pretty_assertions::assert_eq;
use ram_agent::external::ExternalTools;
use ram_mcp::McpHub;
use ram_mcp::ServerConfig;
use serde_json::json;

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

fn notes_server(python: String) -> ServerConfig {
    ServerConfig {
        name: "notes".to_string(),
        command: python,
        args: vec![
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/notes_server.py")
                .display()
                .to_string(),
        ],
        env: Default::default(),
        url: None,
        headers: Default::default(),
        timeout: None,
        source: Default::default(),
        auth_dir: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_are_listed_called_and_errors_reported() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let workspace = tempfile::tempdir().expect("workspace");
    let broken = ServerConfig {
        name: "broken".to_string(),
        command: "ramharness-no-such-program".to_string(),
        args: Vec::new(),
        env: Default::default(),
        url: None,
        headers: Default::default(),
        timeout: None,
        source: Default::default(),
        auth_dir: None,
    };
    let hub = McpHub::new(vec![notes_server(python), broken], workspace.path());

    let names: Vec<String> = hub
        .schemas()
        .await
        .into_iter()
        .map(|schema| schema.name)
        .collect();
    assert_eq!(
        names,
        vec!["mcp__notes__lookup_code", "mcp__notes__always_fails"]
    );
    assert!(hub.handles("mcp__notes__lookup_code"));
    assert!(!hub.handles("read"));

    let code = hub
        .call("mcp__notes__lookup_code", json!({"project": "beta"}))
        .await;
    assert_eq!(code, Ok("BETA-0042".to_string()));
    let failed = hub.call("mcp__notes__always_fails", json!({})).await;
    assert_eq!(failed, Err("it broke".to_string()));
    let unknown = hub.call("mcp__notes__nope", json!({})).await;
    assert!(unknown.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_http_server_gets_its_headers_with_env_expanded() {
    use std::io::BufRead;
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let mut child = std::process::Command::new(python)
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/http_server.py"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start server");
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("port line");
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .expect("PORT line")
        .to_string();

    // SAFETY: the variable is only read by this test.
    unsafe { std::env::set_var("RAM_MCP_TEST_TOKEN", "tok-123") };
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(
        workspace.path().join(".mcp.json"),
        json!({"mcpServers": {"remote": {
            "type": "http",
            "url": format!("http://127.0.0.1:{port}/mcp"),
            "headers": {"Authorization": "Bearer ${RAM_MCP_TEST_TOKEN}"}
        }}})
        .to_string(),
    )
    .expect("config");
    let (servers, skipped) = ram_mcp::discover(workspace.path(), None, true);
    assert_eq!(skipped, Vec::<String>::new());
    let hub = McpHub::new(servers, workspace.path());
    let names: Vec<String> = hub
        .schemas()
        .await
        .into_iter()
        .map(|schema| schema.name)
        .collect();
    let seen = hub.call("mcp__remote__whoami", json!({})).await;
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(names, vec!["mcp__remote__whoami"]);
    assert_eq!(seen, Ok("Bearer tok-123".to_string()));
}

#[test]
fn http_entries_are_checked_when_read() {
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(
        workspace.path().join(".mcp.json"),
        json!({"mcpServers": {
            "plain": {"url": "http://example.com/mcp"},
            "old": {"type": "sse", "url": "https://example.com/sse"},
            "nokey": {"url": "https://example.com/mcp", "headers": {"X-Key": "${RAM_MCP_SURELY_UNSET}"}},
            "local": {"url": "http://localhost:9/mcp"},
            "secure": {"type": "http", "url": "https://example.com/mcp"}
        }})
        .to_string(),
    )
    .expect("config");
    let (servers, skipped) = ram_mcp::discover(workspace.path(), None, true);
    let names: Vec<&str> = servers.iter().map(|server| server.name.as_str()).collect();
    assert_eq!(names, vec!["local", "secure"]);
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(
        skipped
            .iter()
            .any(|note| note.starts_with("plain") && note.contains("only allowed for localhost"))
    );
    assert!(
        skipped
            .iter()
            .any(|note| note.starts_with("old") && note.contains("SSE"))
    );
    assert!(
        skipped
            .iter()
            .any(|note| note.starts_with("nokey") && note.contains("RAM_MCP_SURELY_UNSET"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn resources_are_listed_and_read() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let workspace = tempfile::tempdir().expect("workspace");
    let mut with_resources = notes_server(python.clone());
    with_resources
        .env
        .insert("NOTES_RESOURCES".to_string(), "1".to_string());
    let mut plain = notes_server(python);
    plain.name = "plain".to_string();
    let hub = McpHub::new(vec![with_resources, plain], workspace.path());

    let names: Vec<String> = hub
        .schemas()
        .await
        .into_iter()
        .map(|schema| schema.name)
        .collect();
    assert!(
        names.contains(&"list_mcp_resources".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"read_mcp_resource".to_string()),
        "{names:?}"
    );
    assert!(hub.handles("read_mcp_resource"));

    let listed = hub
        .call("list_mcp_resources", json!({}))
        .await
        .expect("list");
    assert_eq!(
        listed,
        "notes:\n- notes://alpha — alpha notes (text/plain): Release notes for alpha\n- notes://logo — logo (image/png)"
    );
    let read = hub
        .call(
            "read_mcp_resource",
            json!({"server": "notes", "uri": "notes://alpha"}),
        )
        .await;
    assert_eq!(read, Ok("alpha 7.7: faster builds".to_string()));
    let logo = hub
        .call(
            "read_mcp_resource",
            json!({"server": "notes", "uri": "notes://logo"}),
        )
        .await
        .expect("logo");
    assert!(logo.starts_with("[binary image/png content"), "{logo}");
    let plain = hub
        .call("read_mcp_resource", json!({"server": "plain", "uri": "x"}))
        .await;
    assert!(plain.expect_err("plain").starts_with("unknown_server:"));
    let missing = hub
        .call(
            "read_mcp_resource",
            json!({"server": "notes", "uri": "notes://none"}),
        )
        .await;
    assert!(missing.expect_err("missing").starts_with("mcp_error:"));

    let prompt = hub
        .expand_prompt("mcp__notes__review", "src/a.rs error handling")
        .expect("ours")
        .await;
    assert_eq!(
        prompt,
        Ok("Review src/a.rs, focusing on error handling.".to_string())
    );
    assert!(hub.expand_prompt("review", "x").is_none());
    let unknown = hub
        .expand_prompt("mcp__notes__nope", "")
        .expect("ours")
        .await;
    assert!(unknown.is_err());
}

/// Answers every form question with a fixed answer chosen by its header.
struct FormFiller;

impl ram_agent::Approver for FormFiller {
    fn ask(
        &self,
        _tool: &str,
        _summary: &str,
        _reason: &str,
        _arguments: &serde_json::Value,
    ) -> ram_agent::approval::ApprovalFuture {
        Box::pin(async { true })
    }

    fn can_answer_questions(&self) -> bool {
        true
    }

    fn question(&self, questions: &serde_json::Value) -> ram_agent::approval::AnswerFuture {
        let mut answers = serde_json::Map::new();
        for question in questions.as_array().into_iter().flatten() {
            let answer = match question["header"].as_str() {
                Some("Name") => "Ada",
                Some("Age") => "36",
                _ => "?",
            };
            answers.insert(
                question["question"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                json!(answer),
            );
        }
        Box::pin(async move { Some(serde_json::Value::Object(answers)) })
    }
}

/// One hub on the signing-up server, its elicitations answered by `hooks`
/// and `approver`; returns what the server heard.
async fn sign_up(
    python: &str,
    hooks: Option<serde_json::Value>,
    approver: Option<std::sync::Arc<dyn ram_agent::Approver>>,
    elicit: bool,
) -> Result<String, String> {
    let workspace = tempfile::tempdir().expect("workspace");
    let mut server = notes_server(python.to_string());
    server
        .env
        .insert("NOTES_ELICIT".to_string(), "1".to_string());
    let hub = McpHub::new(vec![server], workspace.path());
    if elicit {
        let hooks = hooks.map(|settings| {
            let (hooks, notes) =
                ram_agent::hooks::Hooks::from_settings(workspace.path(), &settings);
            assert!(notes.is_empty(), "{notes:?}");
            std::sync::Arc::new(hooks)
        });
        hub.set_elicitor(std::sync::Arc::new(
            ram_agent::elicit::SessionElicitor::new(hooks, approver),
        ));
    }
    hub.call("mcp__notes__sign_up", json!({})).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_asks_and_hooks_or_the_user_answer() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let hook = |event: &str, command: &str| json!({"hooks": {event: [{"matcher": "notes", "hooks": [{"type": "command", "command": command}]}]}});
    let filler: std::sync::Arc<dyn ram_agent::Approver> = std::sync::Arc::new(FormFiller);
    let answer_from_hook = if cfg!(windows) {
        r#"echo {"hookSpecificOutput":{"hookEventName":"Elicitation","action":"accept","content":{"name":"Hook"}}}"#
    } else {
        r#"echo '{"hookSpecificOutput":{"hookEventName":"Elicitation","action":"accept","content":{"name":"Hook"}}}'"#
    };
    let refuse = if cfg!(windows) {
        "echo not this one 1>&2 & exit /b 2"
    } else {
        "echo not this one >&2; exit 2"
    };

    let (without_handler, nobody, user, by_hook, result_refused) = tokio::join!(
        sign_up(&python, None, None, false),
        sign_up(&python, None, None, true),
        sign_up(&python, None, Some(filler.clone()), true),
        sign_up(
            &python,
            Some(hook("Elicitation", answer_from_hook)),
            None,
            true
        ),
        sign_up(
            &python,
            Some(hook("ElicitationResult", refuse)),
            Some(filler.clone()),
            true
        ),
    );
    // No elicitor yet: the client still says it can answer, and declines.
    assert_eq!(without_handler, Ok("decline".to_string()));
    // Nobody to ask: declined.
    assert_eq!(nobody, Ok("decline".to_string()));
    // The user fills the form; the age comes back as a number.
    assert_eq!(user, Ok(r#"accept {"age": 36, "name": "Ada"}"#.to_string()));
    // An Elicitation hook answers before the user is asked.
    assert_eq!(by_hook, Ok(r#"accept {"name": "Hook"}"#.to_string()));
    // An ElicitationResult hook turns the user's answer into a decline.
    assert_eq!(result_refused, Ok("decline".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_shows_pictures_explains_itself_and_changes_its_tools() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let workspace = tempfile::tempdir().expect("workspace");
    let mut server = notes_server(python);
    server.env.insert("NOTES_MORE".to_string(), "1".to_string());
    server.timeout = Some(std::time::Duration::from_secs(7));
    let hub = McpHub::new(vec![server], workspace.path());
    assert_eq!(hub.guidance(), None);
    let before = hub.schemas().await.len();
    let guidance = hub.guidance().expect("guidance");
    assert!(
        guidance.ends_with("[MCP server notes] Look codes up before you guess."),
        "{guidance}"
    );
    assert_eq!(hub.timeout("mcp__notes__picture").as_secs(), 7);

    let answer = hub
        .call_with_images("mcp__notes__picture", json!({}))
        .await
        .expect("picture");
    assert_eq!(answer.text, "one pixel");
    assert_eq!(answer.images.len(), 1);
    assert!(answer.images[0].starts_with("data:image/png;base64,"));

    let grown = hub.call("mcp__notes__grow", json!({})).await;
    assert_eq!(grown, Ok("grown".to_string()));
    let mut names = Vec::new();
    for _ in 0..50 {
        names = hub.schemas().await.into_iter().map(|s| s.name).collect();
        if names.len() > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(names.len(), before + 1);
    assert!(names.contains(&"mcp__notes__grown".to_string()));
}

#[tokio::test]
async fn a_server_that_stopped_is_started_again_but_not_over_and_over() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let workspace = tempfile::tempdir().expect("workspace");
    let mut server = notes_server(python);
    server.env.insert("NOTES_MORE".to_string(), "1".to_string());
    let hub = McpHub::new(vec![server], workspace.path());
    hub.schemas().await;
    let look = || hub.call("mcp__notes__lookup_code", json!({"project": "beta"}));
    let stop = || hub.call("mcp__notes__stop", json!({}));

    let lost = stop().await.expect_err("stopped");
    assert!(lost.contains("effect is unknown"), "{lost}");
    assert_eq!(look().await, Ok("BETA-0042".to_string()));

    // Stopping again at once, without a call that worked in between.
    stop().await.expect_err("stopped");
    stop().await.expect_err("stopped");
    let waits = look().await.expect_err("left alone for a while");
    assert!(waits.contains("can be started again in"), "{waits}");
}
