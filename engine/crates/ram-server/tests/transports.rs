use eventsource_stream::Eventsource;
use futures::SinkExt;
use futures::StreamExt;
use pretty_assertions::assert_eq;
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
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

async fn test_server() -> (tempfile::TempDir, Arc<Server>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let server =
        Server::new(ServerConfig::new(temp.path().join("root"), temp.path())).expect("server");
    (temp, Arc::new(server))
}

#[tokio::test]
async fn tcp_transport_serves_json_rpc_requests_and_responses() {
    let (_temp, server) = test_server().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");

    tokio::spawn(async move {
        let _ = serve_tcp(server, listener).await;
    });

    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");

    // Ping request
    let req = json!({
        "jsonrpc": "2.0",
        "id": 42,
        "method": "ping"
    });
    stream
        .write_all(format!("{}\n", req).as_bytes())
        .await
        .expect("write");

    let mut reader = BufReader::new(stream).lines();
    let line = reader.next_line().await.expect("read").expect("line");
    let resp: Value = serde_json::from_str(&line).expect("parse");

    assert_eq!(resp["id"], 42);
    assert_eq!(resp["result"]["pong"], true);
    assert_eq!(resp["result"]["protocol"], ram_protocol::PROTOCOL_NAME);
}

#[tokio::test]
async fn http_rpc_and_sse_streaming() {
    let (_temp, server) = test_server().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");

    let s = server.clone();
    tokio::spawn(async move {
        let _ = serve_http_ws(s, listener).await;
    });

    let client = reqwest::Client::new();

    // 1. Health check: GET /ping
    let ping_res = client
        .get(format!("http://{}/ping", addr))
        .send()
        .await
        .expect("ping");
    assert_eq!(ping_res.status(), reqwest::StatusCode::OK);
    let ping_body: Value = ping_res.json().await.expect("json");
    assert_eq!(ping_body["pong"], true);

    // 2. Start session via POST /rpc
    let start_res = client
        .post(format!("http://{}/rpc", addr))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/start",
            "params": { "session_id": "sse-test-session" }
        }))
        .send()
        .await
        .expect("start");
    assert_eq!(start_res.status(), reqwest::StatusCode::OK);
    let start_body: Value = start_res.json().await.expect("json");
    assert_eq!(start_body["result"]["session_id"], "sse-test-session");

    // 3. Connect to SSE stream: GET /events?session_id=sse-test-session
    let events_res = client
        .get(format!(
            "http://{}/events?session_id=sse-test-session",
            addr
        ))
        .send()
        .await
        .expect("events");
    assert_eq!(events_res.status(), reqwest::StatusCode::OK);

    let mut stream = events_res.bytes_stream().eventsource();

    // 4. Trigger an approval request on the session
    let approval_res = client
        .post(format!("http://{}/rpc", addr))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "approval/request",
            "params": {
                "session_id": "sse-test-session",
                "tool": "file_read",
                "summary": "Read config",
                "arguments": { "path": "test.txt" }
            }
        }))
        .send()
        .await
        .expect("approval request");
    assert_eq!(approval_res.status(), reqwest::StatusCode::OK);

    // 5. Read notification from SSE stream
    let event = stream.next().await.expect("event").expect("item");
    assert_eq!(event.event, "notification");
    let notif_data: Value = serde_json::from_str(&event.data).expect("json");
    assert_eq!(notif_data["method"], "approval/request");
    assert_eq!(notif_data["params"]["tool"], "file_read");
}

#[tokio::test]
async fn websocket_transport_serves_json_rpc() {
    let (_temp, server) = test_server().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");

    tokio::spawn(async move {
        let _ = serve_http_ws(server, listener).await;
    });

    let url = format!("ws://{}/ws", addr);
    let (mut ws_stream, _) = connect_async(&url).await.expect("ws connect");

    // Send ping over websocket
    let req = json!({
        "jsonrpc": "2.0",
        "id": 88,
        "method": "ping"
    });
    ws_stream
        .send(Message::Text(serde_json::to_string(&req).unwrap().into()))
        .await
        .expect("send");

    let msg = ws_stream.next().await.expect("msg").expect("ok");
    if let Message::Text(text) = msg {
        let resp: Value = serde_json::from_str(&text).expect("parse");
        assert_eq!(resp["id"], 88);
        assert_eq!(resp["result"]["pong"], true);
    } else {
        panic!("expected text frame");
    }
}
