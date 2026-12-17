//! `mcp/list`, `mcp/login` and `mcp/logout` from a serve client, against the
//! OAuth fixture server of `ram-mcp`'s tests. One test in this file: it sets
//! `RAMHARNESS_USER_HOME` for the process.

use std::io::BufRead;
use std::io::Read;
use std::io::Write;
use std::sync::Mutex;

use ram_server::Notifier;
use ram_server::NotifyFuture;
use ram_server::Server;
use ram_server::ServerConfig;
use serde_json::Value;
use serde_json::json;

struct Fixture(std::process::Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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

/// The client: records notifications and, like a user's browser, follows
/// the address `mcp/authorize` names.
#[derive(Default)]
struct Client {
    seen: Mutex<Vec<Value>>,
}

impl Notifier for Client {
    fn send(&self, value: Value) -> NotifyFuture<'_> {
        if value["method"] == "mcp/authorize"
            && let Some(address) = value["params"]["url"].as_str()
        {
            let address = address.to_string();
            std::thread::spawn(move || {
                let Some(callback) = get(&address) else {
                    panic!("the authorization server did not redirect");
                };
                let _ = get(&callback);
            });
        }
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(value);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_serve_client_lists_signs_in_and_signs_out() {
    let Some(python) = python() else {
        eprintln!("skipped: no python on PATH");
        return;
    };
    let mut child = Fixture(
        std::process::Command::new(python)
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../ram-mcp/tests/fixtures/oauth_server.py"),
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

    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".ramharness")).expect("home");
    std::fs::write(
        home.join(".ramharness/mcp.json"),
        json!({"mcpServers": {
            "secured": {"type": "http", "url": url},
            "local": {"command": "notes-server"}
        }})
        .to_string(),
    )
    .expect("mcp.json");
    // SAFETY: the only test in this binary; nothing else reads the
    // environment concurrently.
    unsafe { std::env::set_var("RAMHARNESS_USER_HOME", &home) };
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let server =
        Server::new(ServerConfig::new(temp.path().join("root"), &workspace)).expect("server");
    let client = Client::default();

    let listed = server
        .handle("mcp/list", None, &client)
        .await
        .expect("list");
    let servers = listed["servers"].as_array().expect("servers");
    let secured = servers
        .iter()
        .find(|server| server["name"] == "secured")
        .expect("secured listed");
    assert_eq!(secured["transport"], "http");
    assert_eq!(secured["signed_in"], false);
    assert!(
        servers
            .iter()
            .any(|server| server["name"] == "local" && server["transport"] == "stdio")
    );

    // A stdio server or an unknown name is refused before any network use.
    for name in ["local", "nope"] {
        let refused = server
            .handle("mcp/login", Some(json!({"name": name})), &client)
            .await
            .expect_err("refused");
        assert_eq!(refused.kind(), "invalid_params", "{name}");
    }

    let signed = server
        .handle("mcp/login", Some(json!({"name": "secured"})), &client)
        .await
        .expect("login");
    assert_eq!(signed, json!({"name": "secured", "status": "signed_in"}));
    let authorize: Vec<Value> = client
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(authorize.len(), 1, "{authorize:?}");
    assert_eq!(authorize[0]["params"]["name"], "secured");
    assert!(
        authorize[0]["params"]["url"]
            .as_str()
            .is_some_and(|address| address.contains("code_challenge=")),
        "{authorize:?}"
    );

    let listed = server
        .handle("mcp/list", None, &client)
        .await
        .expect("list");
    assert!(
        listed["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .any(|server| server["name"] == "secured" && server["signed_in"] == true)
    );

    let out = server
        .handle("mcp/logout", Some(json!({"name": "secured"})), &client)
        .await
        .expect("logout");
    assert_eq!(out, json!({"name": "secured", "signed_out": true}));
    let again = server
        .handle("mcp/logout", Some(json!({"name": "secured"})), &client)
        .await
        .expect("logout");
    assert_eq!(again["signed_out"], false);
}
