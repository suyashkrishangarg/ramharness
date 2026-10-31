use pretty_assertions::assert_eq;
use ram_protocol::error_codes;
use ram_server::Server;
use ram_server::ServerConfig;
use ram_server::transport::serve_http_ws;
use ram_server::transport::serve_tcp;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;

async fn setup_auth_server(token: &str) -> (tempfile::TempDir, Arc<Server>) {
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let server = Server::new(
        ServerConfig::new(temp.path().join("root"), temp.path()).with_auth_token(token),
    )
    .unwrap_or_else(|error| panic!("server: {error}"));
    (temp, Arc::new(server))
}

#[tokio::test]
async fn tcp_unauthorized_client_is_rejected() {
    let (_temp, server) = setup_auth_server("secret-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    tokio::spawn(async move {
        let _ = serve_tcp(server, listener).await;
    });

    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .unwrap_or_else(|error| panic!("connect: {error}"));

    // Send request without auth
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session/list",
    });
    stream
        .write_all(format!("{req}\n").as_bytes())
        .await
        .unwrap_or_else(|error| panic!("write: {error}"));

    let mut reader = BufReader::new(stream).lines();
    let line = reader
        .next_line()
        .await
        .unwrap_or_else(|error| panic!("read: {error}"))
        .unwrap_or_else(|| panic!("line: missing"));
    let resp: Value = serde_json::from_str(&line).unwrap_or_else(|error| panic!("parse: {error}"));

    assert_eq!(resp["id"], 1);
    assert_eq!(resp["error"]["code"], error_codes::UNAUTHORIZED);
    assert_eq!(resp["error"]["data"]["kind"], "unauthorized");
}

#[tokio::test]
async fn tcp_authorized_client_succeeds() {
    let (_temp, server) = setup_auth_server("secret-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    tokio::spawn(async move {
        let _ = serve_tcp(server, listener).await;
    });

    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .unwrap_or_else(|error| panic!("connect: {error}"));

    // Send request with auth_token in params
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session/list",
        "params": {
            "auth_token": "secret-token"
        }
    });
    stream
        .write_all(format!("{req}\n").as_bytes())
        .await
        .unwrap_or_else(|error| panic!("write: {error}"));

    let mut reader = BufReader::new(stream).lines();
    let line = reader
        .next_line()
        .await
        .unwrap_or_else(|error| panic!("read: {error}"))
        .unwrap_or_else(|| panic!("line: missing"));
    let resp: Value = serde_json::from_str(&line).unwrap_or_else(|error| panic!("parse: {error}"));

    assert_eq!(resp["id"], 1);
    assert!(resp.get("result").is_some());
    assert!(resp.get("error").is_none());
}

#[tokio::test]
async fn http_unauthorized_request_is_rejected_with_401() {
    let (_temp, server) = setup_auth_server("secret-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    tokio::spawn(async move {
        let _ = serve_http_ws(server, listener).await;
    });

    let client = reqwest::Client::new();
    let res = client
        .post(format!("http://{addr}/rpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/list",
        }))
        .send()
        .await
        .unwrap_or_else(|error| panic!("send: {error}"));

    assert_eq!(res.status(), reqwest::StatusCode::UNAUTHORIZED);
    let body: Value = res
        .json()
        .await
        .unwrap_or_else(|error| panic!("json: {error}"));
    assert_eq!(body["error"]["code"], error_codes::UNAUTHORIZED);
}

#[tokio::test]
async fn http_authorized_request_with_bearer_token_succeeds() {
    let (_temp, server) = setup_auth_server("secret-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    tokio::spawn(async move {
        let _ = serve_http_ws(server, listener).await;
    });

    let client = reqwest::Client::new();
    let res = client
        .post(format!("http://{addr}/rpc"))
        .bearer_auth("secret-token")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/list",
        }))
        .send()
        .await
        .unwrap_or_else(|error| panic!("send: {error}"));

    assert_eq!(res.status(), reqwest::StatusCode::OK);
    let body: Value = res
        .json()
        .await
        .unwrap_or_else(|error| panic!("json: {error}"));
    assert_eq!(body["id"], 1);
    assert!(body.get("result").is_some());
}

#[tokio::test]
async fn ping_works_unauthenticated_even_when_auth_is_configured() {
    let (_temp, server) = setup_auth_server("secret-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    tokio::spawn(async move {
        let _ = serve_http_ws(server, listener).await;
    });

    let client = reqwest::Client::new();
    // HTTP GET /ping
    let res = client
        .get(format!("http://{addr}/ping"))
        .send()
        .await
        .unwrap_or_else(|error| panic!("send: {error}"));
    assert_eq!(res.status(), reqwest::StatusCode::OK);
    let body: Value = res
        .json()
        .await
        .unwrap_or_else(|error| panic!("json: {error}"));
    assert_eq!(body["pong"], true);

    // JSON-RPC ping method
    let rpc_res = client
        .post(format!("http://{addr}/rpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "ping",
        }))
        .send()
        .await
        .unwrap_or_else(|error| panic!("send: {error}"));
    assert_eq!(rpc_res.status(), reqwest::StatusCode::OK);
    let rpc_body: Value = rpc_res
        .json()
        .await
        .unwrap_or_else(|error| panic!("json: {error}"));
    assert_eq!(rpc_body["id"], 99);
    assert_eq!(rpc_body["result"]["pong"], true);
}
