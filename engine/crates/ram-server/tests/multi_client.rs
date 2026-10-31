use pretty_assertions::assert_eq;
use ram_protocol::error_codes;
use ram_server::Server;
use ram_server::ServerConfig;
use ram_server::transport::serve_tcp;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;

async fn setup_test_server() -> (tempfile::TempDir, Arc<Server>, std::net::SocketAddr) {
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let server = Arc::new(
        Server::new(ServerConfig::new(temp.path().join("root"), temp.path()))
            .unwrap_or_else(|error| panic!("server: {error}")),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind: {error}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("addr: {error}"));

    let s = server.clone();
    tokio::spawn(async move {
        let _ = serve_tcp(s, listener).await;
    });

    (temp, server, addr)
}

#[tokio::test]
async fn two_clients_attach_to_one_session_and_receive_broadcasts() {
    let (_temp, server, addr) = setup_test_server().await;

    // Start a session
    let start_res = server
        .handle(
            "session/start",
            Some(json!({ "session_id": "multi-session" })),
            &ram_server::NullNotifier,
        )
        .await
        .unwrap_or_else(|error| panic!("start: {error}"));
    assert_eq!(start_res["session_id"], "multi-session");

    // Client 1 connects and attaches
    let mut c1_stream = tokio::net::TcpStream::connect(addr)
        .await
        .unwrap_or_else(|error| panic!("c1 connect: {error}"));
    c1_stream
        .write_all(
            format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "session/attach",
                    "params": { "session_id": "multi-session", "client_id": "client-1" }
                })
            )
            .as_bytes(),
        )
        .await
        .unwrap_or_else(|error| panic!("c1 attach write: {error}"));

    let mut c1_reader = BufReader::new(c1_stream).lines();
    let c1_attach_resp: Value = serde_json::from_str(
        &c1_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c1_attach_resp["result"]["attached"], true);

    // Client 2 connects and attaches
    let mut c2_stream = tokio::net::TcpStream::connect(addr)
        .await
        .unwrap_or_else(|error| panic!("c2 connect: {error}"));
    c2_stream
        .write_all(
            format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "session/attach",
                    "params": { "session_id": "multi-session", "client_id": "client-2" }
                })
            )
            .as_bytes(),
        )
        .await
        .unwrap_or_else(|error| panic!("c2 attach write: {error}"));

    let mut c2_reader = BufReader::new(c2_stream).lines();
    let c2_attach_resp: Value = serde_json::from_str(
        &c2_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c2_attach_resp["result"]["attached"], true);

    // Now submit an approval request through server
    let approval_res = server
        .handle(
            "approval/request",
            Some(json!({
                "session_id": "multi-session",
                "tool": "file_write",
                "summary": "Write main.rs",
                "arguments": { "path": "main.rs" }
            })),
            &ram_server::NullNotifier,
        )
        .await
        .unwrap_or_else(|error| panic!("approval_request: {error}"));
    let approval_id = approval_res["approval_id"]
        .as_u64()
        .unwrap_or_else(|| panic!("approval_id: missing"));

    // Verify BOTH Client 1 and Client 2 receive the broadcast notification
    let c1_notification: Value = serde_json::from_str(
        &c1_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c1_notification["method"], "approval/request");
    assert_eq!(c1_notification["params"]["approval_id"], approval_id);
    assert_eq!(c1_notification["params"]["tool"], "file_write");

    let c2_notification: Value = serde_json::from_str(
        &c2_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c2_notification["method"], "approval/request");
    assert_eq!(c2_notification["params"]["approval_id"], approval_id);
    assert_eq!(c2_notification["params"]["tool"], "file_write");

    // Client 1 resolves the approval
    let resolve_res_1 = server
        .handle(
            "approval/resolve",
            Some(json!({
                "approval_id": approval_id,
                "decision": "approve"
            })),
            &ram_server::NullNotifier,
        )
        .await
        .unwrap_or_else(|error| panic!("resolve 1: {error}"));
    assert_eq!(resolve_res_1["resolved"], true);
    assert_eq!(resolve_res_1["outcome"]["status"], "approved");

    // Both clients receive resolution notification
    let c1_res_notif: Value = serde_json::from_str(
        &c1_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c1_res_notif["method"], "approval/resolved");
    assert_eq!(c1_res_notif["params"]["approval_id"], approval_id);

    let c2_res_notif: Value = serde_json::from_str(
        &c2_reader
            .next_line()
            .await
            .unwrap_or_else(|error| panic!("read: {error}"))
            .unwrap_or_else(|| panic!("line: missing")),
    )
    .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(c2_res_notif["method"], "approval/resolved");
    assert_eq!(c2_res_notif["params"]["approval_id"], approval_id);

    // Client 2 attempts to resolve the SAME approval (first-writer-wins)
    let resolve_res_2 = server
        .handle(
            "approval/resolve",
            Some(json!({
                "approval_id": approval_id,
                "decision": "deny"
            })),
            &ram_server::NullNotifier,
        )
        .await;

    // Must fail with AlreadyResolved error code (-32007)
    match resolve_res_2 {
        Err(err) => {
            assert_eq!(err.code(), error_codes::ALREADY_RESOLVED);
            assert_eq!(err.kind(), "already_resolved");
        }
        Ok(_) => panic!("expected AlreadyResolved error on second resolution"),
    }
}
