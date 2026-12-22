//! Line-delimited JSON transports.
//!
//! Every transport moves the same thing: one JSON-RPC object per line. Stdio is
//! the default for scripts and editors; a Unix domain socket (a named pipe on
//! Windows) is the daemon transport. Requests on one connection are handled
//! concurrently, so `session/cancel` can arrive while `session/prompt` is still
//! streaming; responses carry the request id and may interleave with
//! notifications.
//!
//! Reading is blocking on Windows sockets (the platform API has no stable async
//! Unix socket yet), so the reader runs on a blocking thread and hands lines to
//! the async side. Writes are serialized per connection.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use futures::SinkExt;
use futures::Stream;
use futures::StreamExt;
use ram_protocol::error_codes;
use ram_protocol::jsonrpc::JSONRPC_VERSION;
use ram_protocol::jsonrpc::JsonRpcRequest;
use ram_protocol::jsonrpc::JsonRpcResponse;
use ram_protocol::jsonrpc::RequestId;
use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncRead;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::error::ServerError;
use crate::server::Notifier;
use crate::server::NotifyFuture;
use crate::server::Server;

/// A notifier over one async write half.
///
/// A single writer task owns the half and serializes whole lines, so two
/// concurrent requests can never interleave halves of a JSON object. Each
/// `send` waits for the task to flush, which means a response is on the wire
/// before the request returns.
pub struct LineWriter {
    tx: mpsc::UnboundedSender<WriteJob>,
    /// The connection's client id: what it registers under when it attaches
    /// to a session, so its own prompt's events are not sent to it twice.
    id: String,
}

/// Numbers connections that have no id of their own (stdio, UDS).
static NEXT_CONNECTION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

type WriteJob = (String, tokio::sync::oneshot::Sender<Result<(), String>>);

impl LineWriter {
    pub fn new<W>(writer: W) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let n = NEXT_CONNECTION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self::with_id(writer, format!("conn-{n}"))
    }

    /// A writer whose connection is known as `id`.
    pub fn with_id<W>(mut writer: W, id: impl Into<String>) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<WriteJob>();
        tokio::spawn(async move {
            while let Some((line, ack)) = rx.recv().await {
                let result = async {
                    writer
                        .write_all(line.as_bytes())
                        .await
                        .map_err(|err| err.to_string())?;
                    writer
                        .write_all(b"\n")
                        .await
                        .map_err(|err| err.to_string())?;
                    writer.flush().await.map_err(|err| err.to_string())
                }
                .await;
                let failed = result.is_err();
                let _ = ack.send(result);
                if failed {
                    break;
                }
            }
        });
        Self { tx, id: id.into() }
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

impl Notifier for LineWriter {
    fn client_id(&self) -> Option<&str> {
        Some(&self.id)
    }

    fn send(&self, value: Value) -> NotifyFuture<'_> {
        Box::pin(async move {
            let line = serde_json::to_string(&value)?;
            let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
            self.tx
                .send((line, ack_tx))
                .map_err(|_| ServerError::Transport("the connection writer stopped".to_string()))?;
            match ack_rx.await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(reason)) => Err(ServerError::Transport(reason)),
                Err(_) => Err(ServerError::Transport(
                    "the connection writer stopped".to_string(),
                )),
            }
        })
    }
}

/// Serves the control plane on stdin/stdout until stdin closes.
pub async fn serve_stdio(server: Arc<Server>) -> Result<(), ServerError> {
    let notifier: Arc<dyn Notifier> = Arc::new(LineWriter::new(tokio::io::stdout()));
    let lines = request_lines(tokio::io::stdin());
    run_requests(server, lines, notifier, true).await
}

/// Serves the control plane on a Unix domain socket until the process exits.
pub async fn serve_uds(server: Arc<Server>, path: impl AsRef<Path>) -> Result<(), ServerError> {
    let path = path.as_ref().to_path_buf();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    prepare_socket_path(&path).await?;
    platform::serve(server, path).await
}

/// Serves the control plane over a TCP socket address using line-delimited JSON-RPC 2.0.
pub async fn serve_tcp_addr(server: Arc<Server>, addr: SocketAddr) -> Result<(), ServerError> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    serve_tcp(server, listener).await
}

/// Serves the control plane over a TCP listener using line-delimited JSON-RPC 2.0.
pub async fn serve_tcp(
    server: Arc<Server>,
    listener: tokio::net::TcpListener,
) -> Result<(), ServerError> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let server = server.clone();
        tokio::spawn(async move {
            if let Err(err) = serve_tcp_connection(server, stream, peer).await {
                eprintln!("ramharness: tcp connection from {peer} ended: {err}");
            }
        });
    }
}

async fn serve_tcp_connection(
    server: Arc<Server>,
    stream: tokio::net::TcpStream,
    peer: SocketAddr,
) -> Result<(), ServerError> {
    let (reader, writer) = stream.into_split();
    let client_id = format!("tcp-{peer}");
    let line_writer = Arc::new(LineWriter::with_id(writer, client_id.clone()));
    let writer_notify = line_writer.clone();
    let (broadcast_tx, mut broadcast_rx) = mpsc::unbounded_channel::<Value>();

    let fwd = tokio::spawn(async move {
        while let Some(msg) = broadcast_rx.recv().await {
            if writer_notify.send(msg).await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(reader).lines();
    let (lines_tx, mut lines_rx) = mpsc::unbounded_channel::<String>();
    let reader_task = tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut tasks = JoinSet::new();
    let mut authenticated = server.config().auth_token.is_none();
    let mut attached_sessions = Vec::new();

    while let Some(line) = lines_rx.recv().await {
        if line.trim().is_empty() {
            continue;
        }

        let parsed: Result<JsonRpcRequest, _> = serde_json::from_str(&line);
        let mut clean_line = line.clone();
        if let Ok(mut req) = parsed {
            // Check auth if required
            if !authenticated {
                let token = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("auth_token").or_else(|| p.get("token")))
                    .and_then(Value::as_str);
                if server.validate_auth(token).is_ok() || req.method == "ping" {
                    if req.method != "ping" {
                        authenticated = true;
                    }
                } else {
                    let err_resp = JsonRpcResponse::error(
                        req.id.clone(),
                        ServerError::Unauthorized(
                            "missing or invalid authorization token".to_string(),
                        )
                        .to_error_object(),
                    );
                    let _ = line_writer.send(serde_json::to_value(err_resp)?).await;
                    continue;
                }
            }

            if let Some(params) = req.params.as_mut().and_then(Value::as_object_mut)
                && params.remove("auth_token").is_some()
            {
                clean_line = serde_json::to_string(&req).unwrap_or_else(|_| line.clone());
            }

            if req.method == "session/attach"
                && let Some(sid) = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("session_id"))
                    .and_then(Value::as_str)
            {
                server
                    .broadcaster()
                    .register(sid, &client_id, broadcast_tx.clone());
                attached_sessions.push(sid.to_string());
            }
        }

        let server = server.clone();
        let notifier = line_writer.clone();
        tasks.spawn(async move {
            if let Some(response) = dispatch(&server, &clean_line, notifier.as_ref()).await
                && let Err(err) = notifier.send(response).await
            {
                eprintln!("ramharness: could not write tcp response: {err}");
            }
        });
    }

    for sid in attached_sessions {
        server.broadcaster().detach(&sid, &client_id);
    }
    fwd.abort();
    reader_task.abort();
    while let Some(joined) = tasks.join_next().await {
        let _ = joined;
    }
    Ok(())
}

/// Serves the control plane over a TCP socket address using HTTP, SSE, and WebSockets.
pub async fn serve_http_ws_addr(server: Arc<Server>, addr: SocketAddr) -> Result<(), ServerError> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    serve_http_ws(server, listener).await
}

/// Serves the control plane over HTTP, SSE, and WebSockets.
pub async fn serve_http_ws(
    server: Arc<Server>,
    listener: tokio::net::TcpListener,
) -> Result<(), ServerError> {
    let app = Router::new()
        .route("/ping", get(http_ping))
        .route("/rpc", post(http_rpc))
        .route("/", post(http_rpc))
        .route("/events", get(http_events))
        .route("/ws", get(http_ws))
        .with_state(server);

    axum::serve(listener, app)
        .await
        .map_err(|err| ServerError::Transport(err.to_string()))
}

async fn http_ping() -> impl IntoResponse {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (
        StatusCode::OK,
        axum::Json(json!({
            "pong": true,
            "protocol": ram_protocol::PROTOCOL_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "timestamp_ms": now_ms,
        })),
    )
}

fn extract_token(headers: &HeaderMap, query_token: Option<&str>) -> Option<String> {
    if let Some(auth) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && let Some(token) = auth.strip_prefix("Bearer ")
    {
        return Some(token.trim().to_string());
    }
    query_token.map(str::to_string)
}

#[derive(Debug, serde::Deserialize)]
struct RpcQuery {
    token: Option<String>,
}

async fn http_rpc(
    State(server): State<Arc<Server>>,
    Query(query): Query<RpcQuery>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let token = extract_token(&headers, query.token.as_deref());
    let parsed: Result<JsonRpcRequest, _> = serde_json::from_str(&body);

    // Ping is always allowed unauthenticated
    let is_ping = parsed.as_ref().map(|r| r.method == "ping").unwrap_or(false);
    if !is_ping && server.validate_auth(token.as_deref()).is_err() {
        let err = ServerError::Unauthorized("missing or invalid authorization token".to_string());
        let req_id = parsed.map(|r| r.id).unwrap_or(RequestId::Number(0));
        let error_val = JsonRpcResponse::error(req_id, err.to_error_object());
        return (StatusCode::UNAUTHORIZED, axum::Json(error_val)).into_response();
    }

    if let Some(response) = dispatch(&server, &body, &crate::server::NullNotifier).await {
        (StatusCode::OK, axum::Json(response)).into_response()
    } else {
        StatusCode::NO_CONTENT.into_response()
    }
}

#[derive(Debug, serde::Deserialize)]
struct EventsQuery {
    session_id: String,
    token: Option<String>,
}

async fn http_events(
    State(server): State<Arc<Server>>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
) -> Response {
    let token = extract_token(&headers, query.token.as_deref());
    if let Err(err) = server.validate_auth(token.as_deref()) {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "error": err.to_string() })),
        )
            .into_response();
    }

    let client_id = format!("sse-{}", uuid::Uuid::new_v4());
    let rx = server.broadcaster().attach(&query.session_id, &client_id);
    let sid = query.session_id;
    let cid = client_id;
    let broadcaster = server.broadcaster().clone();

    let stream = tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(move |val| {
        let text = serde_json::to_string(&val).unwrap_or_default();
        Ok::<Event, Infallible>(Event::default().event("notification").data(text))
    });

    struct Guard<S: Stream> {
        stream: S,
        session_id: String,
        client_id: String,
        broadcaster: Arc<crate::hub::BroadcastHub>,
    }
    impl<S: Stream + Unpin> Stream for Guard<S> {
        type Item = S::Item;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::pin::Pin::new(&mut self.stream).poll_next(cx)
        }
    }
    impl<S: Stream> Drop for Guard<S> {
        fn drop(&mut self) {
            self.broadcaster.detach(&self.session_id, &self.client_id);
        }
    }

    let guarded = Guard {
        stream,
        session_id: sid,
        client_id: cid,
        broadcaster,
    };

    Sse::new(guarded)
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[derive(Debug, serde::Deserialize)]
struct WsQuery {
    token: Option<String>,
}

async fn http_ws(
    State(server): State<Arc<Server>>,
    Query(query): Query<WsQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let token = extract_token(&headers, query.token.as_deref());
    if let Err(err) = server.validate_auth(token.as_deref()) {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "error": err.to_string() })),
        )
            .into_response();
    }

    ws.on_upgrade(move |socket| handle_websocket(server, socket))
}

async fn handle_websocket(server: Arc<Server>, socket: WebSocket) {
    let (mut ws_sink, mut ws_stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();

    let forwarder = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&msg)
                && ws_sink.send(Message::Text(text.into())).await.is_err()
            {
                break;
            }
        }
    });

    let client_id = format!("ws-{}", uuid::Uuid::new_v4());
    let mut attached_sessions = Vec::new();

    struct WsNotifier {
        tx: mpsc::UnboundedSender<Value>,
    }
    impl Notifier for WsNotifier {
        fn send(&self, value: Value) -> NotifyFuture<'_> {
            let res = self
                .tx
                .send(value)
                .map_err(|_| ServerError::Transport("ws connection stopped".to_string()));
            Box::pin(async move { res })
        }
    }

    let notifier: Arc<dyn Notifier> = Arc::new(WsNotifier { tx: tx.clone() });

    while let Some(Ok(msg)) = ws_stream.next().await {
        if let Message::Text(text) = msg {
            let parsed: Result<JsonRpcRequest, _> = serde_json::from_str(&text);
            if let Ok(ref req) = parsed
                && req.method == "session/attach"
                && let Some(sid) = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("session_id"))
                    .and_then(Value::as_str)
            {
                server.broadcaster().register(sid, &client_id, tx.clone());
                attached_sessions.push(sid.to_string());
            }

            if let Some(response) = dispatch(&server, &text, notifier.as_ref()).await {
                let _ = notifier.send(response).await;
            }
        } else if let Message::Close(_) = msg {
            break;
        }
    }

    for sid in attached_sessions {
        server.broadcaster().detach(&sid, &client_id);
    }
    forwarder.abort();
}

/// Reads request lines from `reader` and handles them until EOF.
pub async fn connection_loop<R>(
    server: Arc<Server>,
    reader: R,
    notifier: Arc<dyn Notifier>,
) -> Result<(), ServerError>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    run_requests(server, request_lines(reader), notifier, false).await
}

fn request_lines<R>(reader: R) -> mpsc::UnboundedReceiver<String>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let (lines_tx, lines_rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });
    lines_rx
}

/// `only_client`: nobody else can connect to `server`, so once `lines` ends
/// nobody is left to approve anything.
async fn run_requests(
    server: Arc<Server>,
    mut lines: mpsc::UnboundedReceiver<String>,
    notifier: Arc<dyn Notifier>,
    only_client: bool,
) -> Result<(), ServerError> {
    let mut tasks = JoinSet::new();
    // Broadcasts (approval requests, `ask_user` questions, other clients'
    // events) for the sessions this connection attached to, as on TCP.
    let client_id = notifier.client_id().unwrap_or("stdio").to_string();
    let client_id = client_id.as_str();
    let (broadcast_tx, mut broadcast_rx) = mpsc::unbounded_channel::<Value>();
    let forward = {
        let notifier = notifier.clone();
        tokio::spawn(async move {
            while let Some(message) = broadcast_rx.recv().await {
                if notifier.send(message).await.is_err() {
                    break;
                }
            }
        })
    };
    let mut attached = Vec::new();
    while let Some(line) = lines.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(session_id) = attach_target(&line) {
            server
                .broadcaster()
                .register(&session_id, client_id, broadcast_tx.clone());
            attached.push(session_id);
        }
        let server = server.clone();
        let notifier = notifier.clone();
        tasks.spawn(async move {
            if let Some(response) = dispatch(&server, &line, notifier.as_ref()).await
                && let Err(err) = notifier.send(response).await
            {
                eprintln!("ramharness: could not write a response: {err}");
            }
        });
    }
    // Requests already sent still finish. Without this, one that waits for an
    // approval kept the engine alive for days after its app was gone.
    if only_client {
        server.approvals().close();
    }
    while let Some(joined) = tasks.join_next().await {
        if let Err(err) = joined {
            eprintln!("ramharness: a request task failed: {err}");
        }
    }
    for session_id in attached {
        server.broadcaster().detach(&session_id, client_id);
    }
    forward.abort();
    server.shutdown().await;
    Ok(())
}

/// The session a `session/attach` line names, if the line is one.
fn attach_target(line: &str) -> Option<String> {
    let request: Value = serde_json::from_str(line).ok()?;
    if request.get("method")?.as_str()? != "session/attach" {
        return None;
    }
    Some(
        request
            .get("params")?
            .get("session_id")?
            .as_str()?
            .to_string(),
    )
}

/// Handles one line and returns the response value, if the request needs one.
pub async fn dispatch(server: &Server, line: &str, notifier: &dyn Notifier) -> Option<Value> {
    let request: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(request) => request,
        Err(err) => {
            return Some(error_value(
                None,
                error_codes::PARSE_ERROR,
                format!("invalid JSON: {err}"),
            ));
        }
    };
    if let Err(err) = request.validate() {
        return Some(error_value(
            Some(request.id),
            error_codes::INVALID_REQUEST,
            err.to_string(),
        ));
    }
    match server
        .handle(&request.method, request.params, notifier)
        .await
    {
        Ok(result) => serde_json::to_value(JsonRpcResponse::result(request.id, result)).ok(),
        Err(err) => {
            serde_json::to_value(JsonRpcResponse::error(request.id, err.to_error_object())).ok()
        }
    }
}

fn error_value(id: Option<RequestId>, code: i32, message: String) -> Value {
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "id": id,
        "error": {
            "code": code,
            "message": message,
        },
    })
}

async fn prepare_socket_path(path: &Path) -> Result<(), ServerError> {
    if !path.exists() {
        return Ok(());
    }
    if platform::try_connect(path).await {
        return Err(ServerError::Transport(format!(
            "socket {} is already in use",
            path.display()
        )));
    }
    std::fs::remove_file(path).map_err(|err| {
        ServerError::Transport(format!(
            "cannot remove stale socket {}: {err}",
            path.display()
        ))
    })?;
    Ok(())
}

#[cfg(unix)]
mod platform {
    use super::*;

    pub async fn serve(server: Arc<Server>, path: PathBuf) -> Result<(), ServerError> {
        let listener = tokio::net::UnixListener::bind(&path)?;
        loop {
            let (stream, _) = listener.accept().await?;
            let server = server.clone();
            tokio::spawn(async move {
                let (reader, writer) = stream.into_split();
                let notifier: Arc<dyn Notifier> = Arc::new(LineWriter::new(writer));
                if let Err(err) = connection_loop(server, reader, notifier).await {
                    eprintln!("ramharness: uds connection ended: {err}");
                }
            });
        }
    }

    pub async fn try_connect(path: &Path) -> bool {
        tokio::net::UnixStream::connect(path).await.is_ok()
    }
}

#[cfg(windows)]
mod platform {
    use std::io::BufRead;
    use std::io::BufWriter;
    use std::io::Write;

    use super::*;

    pub async fn serve(server: Arc<Server>, path: PathBuf) -> Result<(), ServerError> {
        let listener = tokio::task::spawn_blocking(move || uds_windows::UnixListener::bind(path))
            .await
            .map_err(join_error)??;
        let listener = Arc::new(listener);
        loop {
            let accepting = listener.clone();
            let (stream, _) = tokio::task::spawn_blocking(move || accepting.accept())
                .await
                .map_err(join_error)??;
            let server = server.clone();
            tokio::spawn(async move {
                if let Err(err) = serve_blocking_stream(server, stream).await {
                    eprintln!("ramharness: uds connection ended: {err}");
                }
            });
        }
    }

    pub async fn try_connect(path: &Path) -> bool {
        let path = path.to_path_buf();
        match tokio::task::spawn_blocking(move || uds_windows::UnixStream::connect(path)).await {
            Ok(result) => result.is_ok(),
            Err(_) => false,
        }
    }

    async fn serve_blocking_stream(
        server: Arc<Server>,
        stream: uds_windows::UnixStream,
    ) -> Result<(), ServerError> {
        let writer = stream.try_clone()?;
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        std::thread::Builder::new()
            .name("ram-uds-writer".to_string())
            .spawn(move || {
                let mut writer = BufWriter::new(writer);
                while let Some(line) = out_rx.blocking_recv() {
                    if writer
                        .write_all(line.as_bytes())
                        .and_then(|()| writer.write_all(b"\n"))
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(ServerError::Io)?;

        let (lines_tx, lines_rx) = mpsc::unbounded_channel::<String>();
        tokio::task::spawn_blocking(move || {
            let reader = std::io::BufReader::new(stream);
            for line in reader.lines() {
                match line {
                    Ok(line) => {
                        if lines_tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let notifier: Arc<dyn Notifier> = Arc::new(ChannelWriter { tx: out_tx });
        run_requests(server, lines_rx, notifier, false).await
    }

    struct ChannelWriter {
        tx: mpsc::UnboundedSender<String>,
    }

    impl Notifier for ChannelWriter {
        fn send(&self, value: Value) -> NotifyFuture<'_> {
            Box::pin(async move {
                let line = serde_json::to_string(&value)?;
                self.tx
                    .send(line)
                    .map_err(|_| ServerError::Transport("the uds writer stopped".to_string()))?;
                Ok(())
            })
        }
    }

    fn join_error(err: tokio::task::JoinError) -> ServerError {
        ServerError::Transport(format!("blocking socket task failed: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::NullNotifier;
    use crate::server::ServerConfig;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    async fn test_server() -> (tempfile::TempDir, Arc<Server>) {
        let temp = tempfile::tempdir().expect("tempdir");
        let server =
            Server::new(ServerConfig::new(temp.path().join("root"), temp.path())).expect("server");
        (temp, Arc::new(server))
    }

    #[tokio::test]
    async fn a_malformed_line_is_a_parse_error_with_a_null_id() {
        let (_temp, server) = test_server().await;
        let response = dispatch(&server, "{not json", &NullNotifier)
            .await
            .expect("response");
        assert_eq!(response["id"], Value::Null);
        assert_eq!(response["error"]["code"], error_codes::PARSE_ERROR);
    }

    #[tokio::test]
    async fn an_unknown_method_keeps_the_request_id() {
        let (_temp, server) = test_server().await;
        let response = dispatch(
            &server,
            r#"{"jsonrpc":"2.0","id":7,"method":"nope"}"#,
            &NullNotifier,
        )
        .await
        .expect("response");
        assert_eq!(response["id"], 7);
        assert_eq!(response["error"]["code"], error_codes::METHOD_NOT_FOUND);
        assert_eq!(response["error"]["data"]["kind"], "method_not_found");
    }

    #[tokio::test]
    async fn a_wrong_version_is_an_invalid_request() {
        let (_temp, server) = test_server().await;
        let response = dispatch(
            &server,
            r#"{"jsonrpc":"1.0","id":"a","method":"version"}"#,
            &NullNotifier,
        )
        .await
        .expect("response");
        assert_eq!(response["id"], "a");
        assert_eq!(response["error"]["code"], error_codes::INVALID_REQUEST);
    }

    #[tokio::test]
    async fn a_stdio_client_that_attaches_receives_the_sessions_broadcasts() {
        use tokio::io::AsyncBufReadExt;
        use tokio::io::AsyncWriteExt;
        let (_temp, server) = test_server().await;
        server
            .handle(
                "session/start",
                Some(json!({"session_id": "s"})),
                &NullNotifier,
            )
            .await
            .expect("start");
        let (mut client_in, server_in) = tokio::io::duplex(4096);
        let (server_out, client_out) = tokio::io::duplex(4096);
        let notifier: Arc<dyn Notifier> = Arc::new(LineWriter::new(server_out));
        tokio::spawn(connection_loop(server.clone(), server_in, notifier));
        let mut lines = tokio::io::BufReader::new(client_out).lines();
        client_in
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"session/attach\",\"params\":{\"session_id\":\"s\"}}\n",
            )
            .await
            .expect("write");
        let reply: Value =
            serde_json::from_str(&lines.next_line().await.expect("read").expect("line"))
                .expect("json");
        assert_eq!(reply["result"]["attached"], true, "{reply}");
        server
            .broadcaster()
            .broadcast("s", "approval/request", json!({"approval_id": 7}));
        let message: Value = serde_json::from_str(
            &tokio::time::timeout(std::time::Duration::from_secs(5), lines.next_line())
                .await
                .expect("a broadcast within 5 s")
                .expect("read")
                .expect("line"),
        )
        .expect("json");
        assert_eq!(message["method"], "approval/request");
        assert_eq!(message["params"]["approval_id"], 7);
    }

    #[tokio::test]
    async fn an_approval_does_not_outlive_the_only_client() {
        let (_temp, server) = test_server().await;
        let ask = || {
            ram_policy::ApprovalRequest::new(
                "a",
                "bash",
                "ls",
                Value::Null,
                std::time::Duration::from_secs(3600),
            )
        };
        let ended = || {
            let (_, lines) = mpsc::unbounded_channel();
            lines
        };
        let approvals = server.approvals().clone();
        let id = approvals.register(ask()).expect("register");
        let notifier: Arc<dyn Notifier> = Arc::new(NullNotifier);

        // Another client may still answer: the request stays.
        run_requests(server.clone(), ended(), notifier.clone(), false)
            .await
            .expect("loop");
        assert_eq!(approvals.pending().expect("pending").len(), 1);

        run_requests(server.clone(), ended(), notifier, true)
            .await
            .expect("loop");
        assert_eq!(
            approvals.wait(id).expect("outcome"),
            ram_policy::ApprovalOutcome::Cancelled
        );
        assert!(approvals.register(ask()).is_err());
    }

    #[tokio::test]
    async fn stdio_style_lines_produce_one_response_each() {
        let (_temp, server) = test_server().await;
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"version"}"#;
        let response = dispatch(&server, request, &NullNotifier)
            .await
            .expect("response");
        assert_eq!(response["result"]["protocol"], ram_protocol::PROTOCOL_NAME);
        assert!(response.get("error").is_none());
    }
}
