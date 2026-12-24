//! OAuth against a local server with its own authorization server: a call
//! without tokens says to sign in; `login` discovers, registers, runs PKCE
//! through a scripted "browser" and saves tokens; the hub then connects,
//! refreshes the short-lived token and calls the tool.
#![allow(clippy::expect_used)]

use std::io::BufRead;
use std::io::Read;
use std::io::Write;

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

/// GETs an `http://127.0.0.1` URL and returns its `Location` header.
fn get(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let mut stream = std::net::TcpStream::connect(host).ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    response
        .lines()
        .find_map(|line| line.strip_prefix("Location: ").map(str::to_string))
}

/// What a user's browser does: opens the authorization page, which
/// redirects at once to the loopback callback.
fn browse(authorize: &str) {
    let authorize = authorize.to_string();
    std::thread::spawn(move || {
        let callback = get(&authorize).expect("the authorization server redirects");
        let _ = get(&callback);
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn login_then_the_hub_uses_and_refreshes_the_token() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let mut child = Fixture(
        std::process::Command::new(python)
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/oauth_server.py"),
            )
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("start server"),
    );
    let mut line = String::new();
    std::io::BufReader::new(child.0.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("port line");
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .expect("PORT line")
        .to_string();
    let url = format!("http://127.0.0.1:{port}/mcp");
    let workspace = tempfile::tempdir().expect("workspace");
    let tokens = tempfile::tempdir().expect("tokens");
    let server = ServerConfig {
        name: "secured".to_string(),
        command: String::new(),
        args: Vec::new(),
        env: Default::default(),
        url: Some(url.clone()),
        headers: Default::default(),
        source: Default::default(),
        timeout: None,
        auth_dir: Some(tokens.path().to_path_buf()),
    };

    // Before signing in, the server's tools are missing and the call says why.
    let hub = McpHub::new(vec![server.clone()], workspace.path());
    assert!(hub.schemas().await.is_empty());
    let refused = hub.call("mcp__secured__whoami", json!({})).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|text| text.contains("ramharness mcp login secured")),
        "{refused:?}"
    );

    let outcome = ram_mcp::auth::login(&url, tokens.path(), &browse)
        .await
        .expect("login");
    let ram_mcp::auth::LoginOutcome::SignedIn(path) = outcome else {
        panic!("expected a sign-in, got {outcome:?}");
    };
    let saved = std::fs::read_to_string(&path).expect("token file");
    assert!(saved.contains(&url), "{saved}");
    // On Windows the token is sealed with DPAPI: not in the file as text.
    assert_eq!(saved.contains("tok-1"), !ram_mcp::protect::SEALS, "{saved}");
    let store = ram_mcp::auth::FileStore::new(tokens.path(), &url);
    let loaded = rmcp_load(&store).await;
    assert!(loaded.contains("tok-1"), "{loaded}");
    // A file from before sealing still loads, and is sealed on the way.
    let legacy = json!({"url": url, "credentials": serde_json::from_str::<serde_json::Value>(&loaded).expect("json")});
    std::fs::write(&path, legacy.to_string()).expect("legacy file");
    assert_eq!(rmcp_load(&store).await, loaded);
    let migrated = std::fs::read_to_string(&path).expect("token file");
    assert_eq!(
        migrated.contains("tok-1"),
        !ram_mcp::protect::SEALS,
        "{migrated}"
    );

    // The saved token expires in five seconds, inside the refresh margin:
    // the hub refreshes it and calls with the new one.
    let hub = McpHub::new(vec![server], workspace.path());
    let names: Vec<String> = hub.schemas().await.into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec!["mcp__secured__whoami".to_string()]);
    let seen = hub.call("mcp__secured__whoami", json!({})).await;
    assert_eq!(seen, Ok("Bearer tok-2".to_string()));

    assert!(ram_mcp::auth::logout(&url, tokens.path()).expect("logout"));
}

/// Stops the fixture server even when the test fails; a server left running
/// holds the test's output pipe open and cargo waits forever.
struct Fixture(std::process::Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The stored credentials as JSON text, through the store's own reader.
async fn rmcp_load(store: &ram_mcp::auth::FileStore) -> String {
    use rmcp::transport::CredentialStore;
    let credentials = store.load().await.expect("load").expect("saved");
    serde_json::to_string(&credentials).expect("json")
}
