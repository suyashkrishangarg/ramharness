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

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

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
}

type WriteJob = (String, tokio::sync::oneshot::Sender<Result<(), String>>);

impl LineWriter {
    pub fn new<W>(mut writer: W) -> Self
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
        Self { tx }
    }
}

impl Notifier for LineWriter {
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
    connection_loop(server, tokio::io::stdin(), notifier).await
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

/// Reads request lines from `reader` and handles them until EOF.
pub async fn connection_loop<R>(
    server: Arc<Server>,
    reader: R,
    notifier: Arc<dyn Notifier>,
) -> Result<(), ServerError>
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
    run_requests(server, lines_rx, notifier).await
}

async fn run_requests(
    server: Arc<Server>,
    mut lines: mpsc::UnboundedReceiver<String>,
    notifier: Arc<dyn Notifier>,
) -> Result<(), ServerError> {
    let mut tasks = JoinSet::new();
    while let Some(line) = lines.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        let server = server.clone();
        let notifier = notifier.clone();
        tasks.spawn(async move {
            if let Some(response) = dispatch(&server, &line, notifier.as_ref()).await
                && let Err(err) = notifier.send(response).await
            {
                eprintln!("ramya: could not write a response: {err}");
            }
        });
    }
    while let Some(joined) = tasks.join_next().await {
        if let Err(err) = joined {
            eprintln!("ramya: a request task failed: {err}");
        }
    }
    server.shutdown().await;
    Ok(())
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
                    eprintln!("ramya: uds connection ended: {err}");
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
                    eprintln!("ramya: uds connection ended: {err}");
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
        run_requests(server, lines_rx, notifier).await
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
