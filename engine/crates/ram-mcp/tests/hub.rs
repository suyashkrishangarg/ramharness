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
