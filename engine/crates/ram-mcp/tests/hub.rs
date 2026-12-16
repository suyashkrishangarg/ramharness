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
        source: Default::default(),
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
        source: Default::default(),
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
