//! Language servers, as in Claude Code's LSP tool: go to a definition, find
//! references, hover, list symbols, follow calls and read diagnostics, from
//! the servers a user or plugin configures.
//!
//! Configuration uses Claude Code's `.lsp.json` format, one entry per server:
//!
//! ```json
//! { "python": { "command": "pyright-langserver", "args": ["--stdio"],
//!               "extensionToLanguage": { ".py": "python" } } }
//! ```
//!
//! Optional fields: `env`, `initializationOptions`, `settings` (answered to
//! `workspace/configuration`) and `startupTimeout` (milliseconds). Servers
//! come from `~/.ramharness/lsp.json`, plugins (`.lsp.json` at the plugin
//! root, or the manifest's `lspServers`) and, in a trusted workspace,
//! `.ramharness/lsp.json` and `.lsp.json`. A server starts the first time a
//! file it handles is asked about, and stops with the session.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicI64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

use crate::external::ExternalCallFuture;
use crate::external::ExternalSchemasFuture;
use crate::external::ExternalTools;
use crate::model::ToolSchema;

/// The tool name.
pub const LSP_TOOL: &str = "lsp";

/// How long a server may take to start, unless its config says otherwise.
const DEFAULT_STARTUP: Duration = Duration::from_secs(30);

/// How long one request may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// How long `diagnostics` waits for the server to publish.
const DIAGNOSTICS_WAIT: Duration = Duration::from_secs(5);

/// How long a check after an edit waits for the server's new diagnostics.
const EDIT_WAIT: Duration = Duration::from_secs(3);

/// The most time all checks after one edit may take, a server's start
/// included.
const EDIT_BUDGET: Duration = Duration::from_secs(15);

/// The most problems shown after an edit.
const MAX_EDIT_PROBLEMS: usize = 20;

/// The most entries a result lists.
const MAX_ENTRIES: usize = 100;

/// The longest hover text kept.
const MAX_HOVER: usize = 4_000;

const OPERATIONS: [&str; 9] = [
    "goToDefinition",
    "goToImplementation",
    "findReferences",
    "hover",
    "documentSymbol",
    "workspaceSymbol",
    "incomingCalls",
    "outgoingCalls",
    "diagnostics",
];

/// One configured language server.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// File extensions, lower case with the dot (`.py`), to language ids.
    pub extensions: BTreeMap<String, String>,
    pub initialization_options: Option<Value>,
    pub settings: Option<Value>,
    pub startup_timeout: Duration,
    /// The file the entry came from.
    pub source: String,
}

impl ServerConfig {
    /// The language id for `path`, when this server handles it.
    fn language_for(&self, path: &Path) -> Option<&str> {
        let extension = format!(
            ".{}",
            path.extension()?.to_string_lossy().to_ascii_lowercase()
        );
        self.extensions.get(&extension).map(String::as_str)
    }
}

/// Reads the servers of one `.lsp.json` value. Entries that cannot be used
/// are left out with a note.
pub fn parse_config(
    value: &Value,
    source: &str,
    vars: &[(String, String)],
) -> (Vec<ServerConfig>, Vec<String>) {
    let mut servers = Vec::new();
    let mut notes = Vec::new();
    let Some(entries) = value.as_object() else {
        notes.push(format!("{source}: expected an object of servers"));
        return (servers, notes);
    };
    for (name, entry) in entries {
        let entry = crate::plugins::expand_json(entry, vars);
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
        let Some(command) = text("command").filter(|command| !command.trim().is_empty()) else {
            notes.push(format!("{source}: server {name:?} has no command"));
            continue;
        };
        if text("transport").is_some_and(|transport| transport != "stdio") {
            notes.push(format!(
                "{source}: server {name:?} uses a transport other than stdio"
            ));
            continue;
        }
        let extensions: BTreeMap<String, String> = entry
            .get("extensionToLanguage")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(extension, language)| {
                let extension = extension.trim().to_ascii_lowercase();
                let extension = if extension.starts_with('.') {
                    extension
                } else {
                    format!(".{extension}")
                };
                Some((extension, language.as_str()?.to_string()))
            })
            .collect();
        if extensions.is_empty() {
            notes.push(format!(
                "{source}: server {name:?} has no extensionToLanguage"
            ));
            continue;
        }
        servers.push(ServerConfig {
            name: name.clone(),
            command,
            args: entry
                .get("args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|arg| arg.as_str().map(str::to_string))
                .collect(),
            env: entry
                .get("env")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect(),
            extensions,
            initialization_options: entry.get("initializationOptions").cloned(),
            settings: entry.get("settings").cloned(),
            startup_timeout: entry
                .get("startupTimeout")
                .and_then(Value::as_u64)
                .map_or(DEFAULT_STARTUP, Duration::from_millis),
            source: source.to_string(),
        });
    }
    (servers, notes)
}

/// Every server a session in `workspace` can use; a later entry with the
/// same name replaces an earlier one.
pub fn discover(
    workspace: &Path,
    home: Option<&Path>,
    trusted: bool,
) -> (Vec<ServerConfig>, Vec<String>) {
    let mut servers: Vec<ServerConfig> = Vec::new();
    let mut notes = Vec::new();
    let mut add = |value: Option<Value>, source: &Path, vars: &[(String, String)]| {
        let Some(value) = value else { return };
        let (found, problems) = parse_config(&value, &source.display().to_string(), vars);
        notes.extend(problems);
        for server in found {
            servers.retain(|old| old.name != server.name);
            servers.push(server);
        }
    };
    let read = |path: &Path| -> Option<Value> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    };
    if let Some(home) = home {
        let file = home.join(".ramharness").join("lsp.json");
        add(read(&file), &file, &[]);
        for plugin in crate::plugins::discover(Some(home)) {
            let vars = plugin.vars(workspace);
            for (value, source) in plugin.lsp_configs() {
                add(Some(value), &source, &vars);
            }
        }
    }
    let workspace_files = [
        workspace.join(".ramharness").join("lsp.json"),
        workspace.join(".lsp.json"),
    ];
    if trusted {
        for file in &workspace_files {
            add(read(file), file, &[]);
        }
    } else if workspace_files.iter().any(|file| file.is_file()) {
        notes.push(
            "workspace language servers are ignored until the workspace is trusted".to_string(),
        );
    }
    (servers, notes)
}

/// A `file://` URI for an absolute path.
pub fn path_to_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                uri.push(byte as char);
            }
            // The drive colon in `C:/...`.
            b':' if index == 1 => uri.push(':'),
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

/// The path of a `file://` URI.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%'
            && index + 2 < raw.len()
            && let Ok(byte) = u8::from_str_radix(&rest[index + 1..index + 3], 16)
        {
            bytes.push(byte);
            index += 3;
            continue;
        }
        bytes.push(raw[index]);
        index += 1;
    }
    let text = String::from_utf8(bytes).ok()?;
    // `/C:/x` on Windows is `C:/x`.
    let text = match text.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => text[1..].to_string(),
        _ => text,
    };
    Some(PathBuf::from(text))
}

/// Converts a 1-based character column to an LSP (UTF-16) column.
fn utf16_column(line: &str, character: usize) -> usize {
    line.chars()
        .take(character.saturating_sub(1))
        .map(char::len_utf16)
        .sum()
}

/// Converts an LSP (UTF-16) column to a 1-based character column.
fn char_column(line: &str, utf16: usize) -> usize {
    let mut units = 0;
    let mut chars = 0;
    for c in line.chars() {
        if units >= utf16 {
            break;
        }
        units += c.len_utf16();
        chars += 1;
    }
    chars + 1
}

/// The `kind` names of LSP symbols.
fn symbol_kind(kind: u64) -> &'static str {
    const KINDS: [&str; 26] = [
        "file",
        "module",
        "namespace",
        "package",
        "class",
        "method",
        "property",
        "field",
        "constructor",
        "enum",
        "interface",
        "function",
        "variable",
        "constant",
        "string",
        "number",
        "boolean",
        "array",
        "object",
        "key",
        "null",
        "enum member",
        "struct",
        "event",
        "operator",
        "type parameter",
    ];
    usize::try_from(kind)
        .ok()
        .and_then(|kind| KINDS.get(kind.wrapping_sub(1)))
        .copied()
        .unwrap_or("symbol")
}

type StartCell = tokio::sync::OnceCell<Result<Arc<Connection>, String>>;

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>>;

/// Diagnostics by URI, with a counter bumped on each publish.
#[derive(Default)]
struct Published {
    by_uri: HashMap<String, Vec<Value>>,
    generation: HashMap<String, u64>,
}

/// One running server.
struct Connection {
    name: String,
    /// Messages to the server, written in order by one writer task.
    outgoing: tokio::sync::mpsc::UnboundedSender<Value>,
    pending: Pending,
    published: Arc<Mutex<Published>>,
    notify: Arc<tokio::sync::Notify>,
    next_id: AtomicI64,
    /// Open documents: URI to (version, text).
    open: Mutex<HashMap<String, (i64, String)>>,
    /// Killed when the connection is dropped.
    _child: tokio::process::Child,
}

async fn write_frame(
    stdin: &mut tokio::process::ChildStdin,
    message: &Value,
) -> Result<(), String> {
    let body = message.to_string();
    let frame = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    stdin
        .write_all(frame.as_bytes())
        .await
        .map_err(|err| err.to_string())?;
    stdin.flush().await.map_err(|err| err.to_string())
}

/// Reads one framed message; `None` at the end of the stream.
async fn read_frame<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Option<Value> {
    loop {
        let mut length = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.trim().eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse::<usize>().ok();
            }
        }
        let Some(length) = length else { continue };
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.ok()?;
        if let Ok(value) = serde_json::from_slice(&body) {
            return Some(value);
        }
    }
}

/// The answer to a request the server sends the client.
fn answer_server_request(method: &str, params: &Value, settings: Option<&Value>) -> Value {
    match method {
        "workspace/configuration" => {
            let items = params
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Value::Array(
                items
                    .iter()
                    .map(|item| {
                        let Some(settings) = settings else {
                            return Value::Null;
                        };
                        match item.get("section").and_then(Value::as_str) {
                            Some(section) => section
                                .split('.')
                                .try_fold(settings, |value, key| value.get(key))
                                .cloned()
                                .unwrap_or(Value::Null),
                            None => settings.clone(),
                        }
                    })
                    .collect(),
            )
        }
        "workspace/workspaceFolders" => Value::Null,
        _ => Value::Null,
    }
}

impl Connection {
    async fn start(config: &ServerConfig, workspace: &Path) -> Result<Arc<Self>, String> {
        let mut command = tokio::process::Command::new(resolve_program(&config.command));
        command
            .args(&config.args)
            .envs(&config.env)
            .current_dir(workspace)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|err| format!("could not start {:?}: {err}", config.command))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("the server has no stdin or stdout".to_string());
        };
        let pending: Pending = Arc::default();
        let published: Arc<Mutex<Published>> = Arc::default();
        let notify = Arc::new(tokio::sync::Notify::new());
        // One task owns stdin and writes messages in the order they are
        // sent. It ends when the connection and the reader are gone.
        let (outgoing, mut queue) = tokio::sync::mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(message) = queue.recv().await {
                if write_frame(&mut stdin, &message).await.is_err() {
                    break;
                }
            }
        });
        let replies = outgoing.clone();
        let connection = Arc::new(Self {
            name: config.name.clone(),
            outgoing,
            pending: pending.clone(),
            published: published.clone(),
            notify: notify.clone(),
            next_id: AtomicI64::new(1),
            open: Mutex::default(),
            _child: child,
        });
        let settings = config.settings.clone();
        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(stdout);
            while let Some(message) = read_frame(&mut reader).await {
                let method = message.get("method").and_then(Value::as_str);
                match (method, message.get("id")) {
                    (Some(method), Some(id)) => {
                        let params = message.get("params").cloned().unwrap_or(Value::Null);
                        let result = answer_server_request(method, &params, settings.as_ref());
                        let _ = replies.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                    }
                    (Some("textDocument/publishDiagnostics"), None) => {
                        let params = message.get("params").cloned().unwrap_or(Value::Null);
                        if let Some(uri) = params.get("uri").and_then(Value::as_str) {
                            let diagnostics = params
                                .get("diagnostics")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if let Ok(mut published) = published.lock() {
                                let uri = normalize_uri(uri);
                                *published.generation.entry(uri.clone()).or_default() += 1;
                                published.by_uri.insert(uri, diagnostics);
                            }
                            notify.notify_waiters();
                        }
                    }
                    (Some(_), None) => {}
                    (None, Some(id)) => {
                        let Some(id) = id.as_i64() else { continue };
                        let sender = pending.lock().ok().and_then(|mut map| map.remove(&id));
                        if let Some(sender) = sender {
                            let result = match message.get("error") {
                                Some(error) => Err(error
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("the server returned an error")
                                    .to_string()),
                                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = sender.send(result);
                        }
                    }
                    (None, None) => {}
                }
            }
            // The server is gone: fail what is still waiting.
            if let Ok(mut map) = pending.lock() {
                for (_, sender) in map.drain() {
                    let _ = sender.send(Err("the language server exited".to_string()));
                }
            }
        });

        let root = path_to_uri(workspace);
        let folder = workspace
            .file_name()
            .map_or("workspace".to_string(), |name| {
                name.to_string_lossy().to_string()
            });
        let initialize = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "ramharness"},
            "rootUri": root,
            "rootPath": workspace.display().to_string(),
            "workspaceFolders": [{"uri": root, "name": folder}],
            "initializationOptions": config.initialization_options.clone().unwrap_or(Value::Null),
            "capabilities": {
                "general": {"positionEncodings": ["utf-16"]},
                "workspace": {"configuration": true, "workspaceFolders": true,
                              "symbol": {"dynamicRegistration": false}},
                "textDocument": {
                    "synchronization": {"didSave": true, "dynamicRegistration": false},
                    "definition": {"linkSupport": true},
                    "implementation": {"linkSupport": true},
                    "references": {},
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                    "callHierarchy": {},
                    "publishDiagnostics": {"relatedInformation": false}
                }
            }
        });
        connection
            .request_within("initialize", initialize, config.startup_timeout)
            .await
            .map_err(|err| format!("{} did not initialize: {err}", config.name))?;
        connection.notify_server("initialized", json!({}))?;
        if let Some(settings) = &config.settings {
            connection.notify_server(
                "workspace/didChangeConfiguration",
                json!({"settings": settings}),
            )?;
        }
        Ok(connection)
    }

    fn send(&self, message: Value) -> Result<(), String> {
        self.outgoing
            .send(message)
            .map_err(|_| format!("the language server {:?} exited", self.name))
    }

    fn notify_server(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    async fn request_within(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, sender);
        }
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        match tokio::time::timeout(limit, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("the language server exited".to_string()),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(format!("no answer to {method} in {} s", limit.as_secs()))
            }
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.request_within(method, params, REQUEST_TIMEOUT).await
    }

    /// Opens the document, or sends its new text when it changed on disk.
    /// Returns the URI and whether anything was sent.
    fn sync(&self, path: &Path, language: &str) -> Result<(String, bool), String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let uri = path_to_uri(path);
        let version = {
            let mut open = self
                .open
                .lock()
                .map_err(|_| "the document table is poisoned".to_string())?;
            match open.get_mut(&uri) {
                Some((_, old)) if *old == text => return Ok((uri, false)),
                Some((version, old)) => {
                    *version += 1;
                    old.clone_from(&text);
                    Some(*version)
                }
                None => {
                    open.insert(uri.clone(), (1, text.clone()));
                    None
                }
            }
        };
        match version {
            Some(version) => {
                self.notify_server(
                    "textDocument/didChange",
                    json!({"textDocument": {"uri": uri, "version": version},
                           "contentChanges": [{"text": text}]}),
                )?;
                self.notify_server(
                    "textDocument/didSave",
                    json!({"textDocument": {"uri": uri}}),
                )?;
            }
            None => self.notify_server(
                "textDocument/didOpen",
                json!({"textDocument": {"uri": uri, "languageId": language,
                                        "version": 1, "text": text}}),
            )?,
        }
        Ok((uri, true))
    }

    fn generation(&self, uri: &str) -> u64 {
        self.published
            .lock()
            .ok()
            .and_then(|published| published.generation.get(uri).copied())
            .unwrap_or(0)
    }

    /// Waits up to `wait` for a publish for `uri` newer than `since`;
    /// whether one came.
    async fn wait_published(&self, uri: &str, since: u64, wait: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.notify.notified();
            if self.generation(uri) > since {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.generation(uri) > since;
            }
        }
    }

    /// The last diagnostics published for `uri`.
    fn current(&self, uri: &str) -> Vec<Value> {
        self.published
            .lock()
            .ok()
            .and_then(|published| published.by_uri.get(uri).cloned())
            .unwrap_or_default()
    }
}

/// Lower-cases a Windows drive letter and decodes `%3A`, so URIs from the
/// server and ours compare equal.
fn normalize_uri(uri: &str) -> String {
    uri_to_path(uri).map_or_else(|| uri.to_string(), |path| path_to_uri(&path))
}

/// Finds `npx`-style shims on Windows, where spawning needs the extension.
pub fn resolve_program(command: &str) -> PathBuf {
    let path = Path::new(command);
    if !cfg!(windows) || path.extension().is_some() || path.components().count() > 1 {
        return path.to_path_buf();
    }
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let Some(dirs) = std::env::var_os("PATH") else {
        return path.to_path_buf();
    };
    for dir in std::env::split_paths(&dirs) {
        for extension in extensions.split(';').filter(|ext| !ext.is_empty()) {
            let candidate = dir.join(format!("{command}{}", extension.to_ascii_lowercase()));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    path.to_path_buf()
}

/// The `lsp` tool: the configured servers, started on first use.
pub struct Lsp {
    workspace: PathBuf,
    servers: Vec<ServerConfig>,
    /// Each server's start, run once: the connection, or why it failed
    /// (not retried this session).
    running: Mutex<HashMap<String, Arc<StartCell>>>,
}

impl Lsp {
    pub fn new(workspace: impl Into<PathBuf>, servers: Vec<ServerConfig>) -> Self {
        Self {
            workspace: workspace.into(),
            servers,
            running: Mutex::default(),
        }
    }

    pub fn servers(&self) -> &[ServerConfig] {
        &self.servers
    }

    /// The extensions the servers handle, for the tool description.
    fn extensions(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .servers
            .iter()
            .flat_map(|server| server.extensions.keys().cloned())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    pub fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: LSP_TOOL.to_string(),
            description: format!(
                "Ask a language server about code ({} files): go to a definition or \
                 implementation, find references, hover for a type and docs, list a file's or \
                 the workspace's symbols, follow incoming or outgoing calls, or read a file's \
                 diagnostics. Lines and characters count from 1.",
                self.extensions().join(", ")
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "operation": {"type": "string", "enum": OPERATIONS},
                    "filePath": {"type": "string", "description": "The file, relative to the workspace or absolute. Not needed for workspaceSymbol."},
                    "line": {"type": "integer", "minimum": 1, "description": "1-based line, for position operations."},
                    "character": {"type": "integer", "minimum": 1, "description": "1-based column on that line, for position operations."},
                    "query": {"type": "string", "description": "For workspaceSymbol: the name to search for."}
                },
                "required": ["operation"],
                "additionalProperties": false
            }),
        }
    }

    /// The server for `path`, started if needed.
    async fn connection_for(&self, path: &Path) -> Result<(Arc<Connection>, String), String> {
        let (config, language) = self
            .servers
            .iter()
            .find_map(|server| Some((server, server.language_for(path)?.to_string())))
            .ok_or_else(|| {
                format!(
                    "no language server handles {}; configured for: {}",
                    path.display(),
                    self.extensions().join(", ")
                )
            })?;
        self.connection(config).await.map(|conn| (conn, language))
    }

    async fn connection(&self, config: &ServerConfig) -> Result<Arc<Connection>, String> {
        let cell = self
            .running
            .lock()
            .map_err(|_| "the server table is poisoned".to_string())?
            .entry(config.name.clone())
            .or_default()
            .clone();
        cell.get_or_init(|| async {
            Connection::start(config, &self.workspace)
                .await
                .map_err(|reason| {
                    format!("language server {:?} is unavailable: {reason}", config.name)
                })
        })
        .await
        .clone()
    }

    /// The servers that started.
    fn started(&self) -> Vec<Arc<Connection>> {
        self.running
            .lock()
            .map(|running| {
                running
                    .values()
                    .filter_map(|cell| cell.get().and_then(|result| result.clone().ok()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A path inside the workspace.
    fn resolve(&self, file: &str) -> Result<PathBuf, String> {
        let path = Path::new(file);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace.join(path)
        };
        let path = path
            .canonicalize()
            .map_err(|err| format!("cannot open {file}: {err}"))?;
        let root = self
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| self.workspace.clone());
        if !path.starts_with(&root) {
            return Err(format!("{file} is outside the workspace"));
        }
        Ok(strip_verbatim(&path))
    }

    /// A path for the model: relative to the workspace when inside it.
    fn show(&self, path: &Path) -> String {
        let root = strip_verbatim(
            &self
                .workspace
                .canonicalize()
                .unwrap_or_else(|_| self.workspace.clone()),
        );
        let relative = path
            .strip_prefix(&root)
            .ok()
            .or_else(|| path.strip_prefix(&self.workspace).ok());
        relative
            .map_or_else(
                || path.display().to_string(),
                |rel| rel.display().to_string(),
            )
            .replace('\\', "/")
    }

    /// `path:line:col` and the line's text, for a location.
    fn render_location(&self, uri: &str, range: &Value, lines: &mut LineCache) -> String {
        let Some(path) = uri_to_path(uri) else {
            return uri.to_string();
        };
        let start = &range["start"];
        let line = start["line"].as_u64().unwrap_or(0) as usize;
        let utf16 = start["character"].as_u64().unwrap_or(0) as usize;
        let text = lines.line(&path, line);
        let column = text
            .as_deref()
            .map_or(utf16 + 1, |text| char_column(text, utf16));
        let mut out = format!("{}:{}:{}", self.show(&path), line + 1, column);
        if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            let text = text.trim();
            let text: String = text.chars().take(160).collect();
            out.push_str(&format!("  {text}"));
        }
        out
    }

    fn render_locations(&self, value: &Value, empty: &str) -> String {
        let items: Vec<Value> = match value {
            Value::Array(items) => items.clone(),
            Value::Null => Vec::new(),
            single => vec![single.clone()],
        };
        let mut lines = LineCache::default();
        let mut out: Vec<String> = items
            .iter()
            .filter_map(|item| {
                // Location or LocationLink.
                let uri = item
                    .get("uri")
                    .or_else(|| item.get("targetUri"))
                    .and_then(Value::as_str)?;
                let range = item
                    .get("range")
                    .or_else(|| item.get("targetSelectionRange"))
                    .or_else(|| item.get("targetRange"))?;
                Some(self.render_location(uri, range, &mut lines))
            })
            .collect();
        if out.is_empty() {
            return empty.to_string();
        }
        let total = out.len();
        out.truncate(MAX_ENTRIES);
        let mut text = format!(
            "{total} location{}:\n{}",
            if total == 1 { "" } else { "s" },
            out.join("\n")
        );
        if total > MAX_ENTRIES {
            text.push_str(&format!("\n… {} more", total - MAX_ENTRIES));
        }
        text
    }

    fn render_symbols(&self, value: &Value, path: Option<&Path>) -> String {
        let mut out = Vec::new();
        let mut lines = LineCache::default();
        fn walk(items: &[Value], depth: usize, out: &mut Vec<String>) {
            for item in items {
                let name = item["name"].as_str().unwrap_or("?");
                let kind = symbol_kind(item["kind"].as_u64().unwrap_or(0));
                let line = item["selectionRange"]["start"]["line"]
                    .as_u64()
                    .or_else(|| item["range"]["start"]["line"].as_u64())
                    .unwrap_or(0);
                out.push(format!(
                    "{}{kind} {name}  line {}",
                    "  ".repeat(depth),
                    line + 1
                ));
                if let Some(children) = item["children"].as_array() {
                    walk(children, depth + 1, out);
                }
            }
        }
        let items = value.as_array().cloned().unwrap_or_default();
        if items
            .first()
            .is_some_and(|item| item.get("location").is_some())
        {
            // SymbolInformation: flat, with locations.
            for item in &items {
                let name = item["name"].as_str().unwrap_or("?");
                let kind = symbol_kind(item["kind"].as_u64().unwrap_or(0));
                let location = &item["location"];
                let place = location["uri"].as_str().map_or(String::new(), |uri| {
                    self.render_location(uri, &location["range"], &mut lines)
                });
                let container = item["containerName"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(|name| format!(" (in {name})"))
                    .unwrap_or_default();
                let place = if path.is_some() {
                    // Within one file, the line is enough.
                    format!(
                        "line {}",
                        location["range"]["start"]["line"].as_u64().unwrap_or(0) + 1
                    )
                } else {
                    place
                };
                out.push(format!("{kind} {name}{container}  {place}"));
            }
        } else {
            walk(&items, 0, &mut out);
        }
        if out.is_empty() {
            return "no symbols found".to_string();
        }
        let total = out.len();
        out.truncate(MAX_ENTRIES * 2);
        let mut text = out.join("\n");
        if total > out.len() {
            text.push_str(&format!("\n… {} more", total - out.len()));
        }
        text
    }

    fn render_diagnostics(&self, path: &Path, diagnostics: &[Value]) -> String {
        if diagnostics.is_empty() {
            return format!("{}: no diagnostics", self.show(path));
        }
        let mut lines = LineCache::default();
        let mut out: Vec<String> = diagnostics
            .iter()
            .map(|item| {
                let start = &item["range"]["start"];
                let line = start["line"].as_u64().unwrap_or(0) as usize;
                let utf16 = start["character"].as_u64().unwrap_or(0) as usize;
                let column = lines
                    .line(path, line)
                    .map_or(utf16 + 1, |text| char_column(&text, utf16));
                let severity = match item["severity"].as_u64() {
                    Some(1) => "error",
                    Some(2) => "warning",
                    Some(3) => "info",
                    Some(4) => "hint",
                    _ => "error",
                };
                let source = item["source"].as_str().unwrap_or_default();
                let code = match &item["code"] {
                    Value::String(code) => code.clone(),
                    Value::Number(code) => code.to_string(),
                    _ => String::new(),
                };
                let tag = match (source.is_empty(), code.is_empty()) {
                    (true, true) => String::new(),
                    (false, true) => format!(" [{source}]"),
                    (true, false) => format!(" [{code}]"),
                    (false, false) => format!(" [{source} {code}]"),
                };
                let message = item["message"].as_str().unwrap_or_default().trim();
                format!(
                    "{}:{}:{column} {severity}{tag}: {message}",
                    self.show(path),
                    line + 1
                )
            })
            .collect();
        out.sort_by_key(|line| !line.contains(" error"));
        let total = out.len();
        out.truncate(MAX_ENTRIES);
        out.join("\n")
            + &if total > MAX_ENTRIES {
                format!("\n… {} more", total - MAX_ENTRIES)
            } else {
                String::new()
            }
    }

    /// Runs one call.
    pub async fn answer(&self, arguments: &Value) -> Result<String, String> {
        if let Some(unknown) = arguments.as_object().and_then(|fields| {
            fields.keys().find(|key| {
                !["operation", "filePath", "line", "character", "query"].contains(&key.as_str())
            })
        }) {
            return Err(format!(
                "invalid_arguments: unknown argument `{unknown}`.\nRemedy: pass `operation`, \
                 and `filePath`, `line` and `character` (from 1) or `query`."
            ));
        }
        let operation = arguments["operation"].as_str().unwrap_or_default();
        if !OPERATIONS.contains(&operation) {
            return Err(format!(
                "invalid_arguments: unknown operation {operation:?}; use one of {}",
                OPERATIONS.join(", ")
            ));
        }
        if operation == "workspaceSymbol" {
            return self.workspace_symbol(arguments).await;
        }
        let file = arguments["filePath"]
            .as_str()
            .filter(|file| !file.trim().is_empty())
            .ok_or_else(|| format!("invalid_arguments: {operation} needs `filePath`"))?;
        let path = self.resolve(file)?;
        let (connection, language) = self.connection_for(&path).await?;
        let since = connection.generation(&path_to_uri(&path));
        let (uri, changed) = connection.sync(&path, &language)?;
        let document = json!({"uri": uri});
        if operation == "diagnostics" {
            // After a change, wait for the server's new list; otherwise the
            // last one stands, unless none came yet.
            if changed || since == 0 {
                connection
                    .wait_published(&uri, since, DIAGNOSTICS_WAIT)
                    .await;
            }
            return Ok(self.render_diagnostics(&path, &connection.current(&uri)));
        }
        if operation == "documentSymbol" {
            let result = connection
                .request(
                    "textDocument/documentSymbol",
                    json!({"textDocument": document}),
                )
                .await?;
            return Ok(self.render_symbols(&result, Some(&path)));
        }
        let position = self.position(arguments, &path, operation)?;
        let at = json!({"textDocument": document, "position": position});
        match operation {
            "goToDefinition" | "goToImplementation" => {
                let method = if operation == "goToDefinition" {
                    "textDocument/definition"
                } else {
                    "textDocument/implementation"
                };
                let result = connection.request(method, at).await?;
                Ok(self.render_locations(&result, "no definition found at that position"))
            }
            "findReferences" => {
                let mut params = at;
                params["context"] = json!({"includeDeclaration": true});
                let result = connection
                    .request("textDocument/references", params)
                    .await?;
                Ok(self.render_locations(&result, "no references found"))
            }
            "hover" => {
                let result = connection.request("textDocument/hover", at).await?;
                Ok(render_hover(&result))
            }
            _ => {
                let items = connection
                    .request("textDocument/prepareCallHierarchy", at)
                    .await?;
                let Some(item) = items.as_array().and_then(|items| items.first()).cloned() else {
                    return Ok("no callable symbol at that position".to_string());
                };
                let (method, key) = if operation == "incomingCalls" {
                    ("callHierarchy/incomingCalls", "from")
                } else {
                    ("callHierarchy/outgoingCalls", "to")
                };
                let calls = connection.request(method, json!({"item": item})).await?;
                let mut lines = LineCache::default();
                let out: Vec<String> = calls
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(MAX_ENTRIES)
                    .map(|call| {
                        let target = &call[key];
                        let name = target["name"].as_str().unwrap_or("?");
                        let place = target["uri"].as_str().map_or(String::new(), |uri| {
                            self.render_location(uri, &target["selectionRange"], &mut lines)
                        });
                        format!("{name}  {place}")
                    })
                    .collect();
                let name = item["name"].as_str().unwrap_or("?");
                if out.is_empty() {
                    let direction = if key == "from" { "callers" } else { "calls" };
                    return Ok(format!("{name}: no {direction} found"));
                }
                let heading = if key == "from" { "called by" } else { "calls" };
                Ok(format!("{name} {heading}:\n{}", out.join("\n")))
            }
        }
    }

    fn position(&self, arguments: &Value, path: &Path, operation: &str) -> Result<Value, String> {
        let (Some(line), Some(character)) =
            (arguments["line"].as_u64(), arguments["character"].as_u64())
        else {
            return Err(format!(
                "invalid_arguments: {operation} needs `line` and `character`, counted from 1"
            ));
        };
        if line == 0 || character == 0 {
            return Err("invalid_arguments: `line` and `character` count from 1".to_string());
        }
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let line_text = text.lines().nth(line as usize - 1).unwrap_or_default();
        Ok(json!({
            "line": line - 1,
            "character": utf16_column(line_text, character as usize),
        }))
    }

    async fn workspace_symbol(&self, arguments: &Value) -> Result<String, String> {
        let query = arguments["query"].as_str().unwrap_or_default();
        // A file names the server; otherwise ask every server already running,
        // or the first configured one.
        let connections: Vec<Arc<Connection>> = match arguments["filePath"].as_str() {
            Some(file) if !file.trim().is_empty() => {
                vec![self.connection_for(&self.resolve(file)?).await?.0]
            }
            _ => {
                let running = self.started();
                if running.is_empty() {
                    let first = self
                        .servers
                        .first()
                        .ok_or_else(|| "no language servers are configured".to_string())?;
                    vec![self.connection(first).await?]
                } else {
                    running
                }
            }
        };
        let mut results = Vec::new();
        let mut problems = Vec::new();
        for connection in connections {
            match connection
                .request("workspace/symbol", json!({"query": query}))
                .await
            {
                Ok(Value::Array(items)) => results.extend(items),
                Ok(_) => {}
                Err(err) => problems.push(format!("{}: {err}", connection.name)),
            }
        }
        if results.is_empty() && !problems.is_empty() {
            return Err(problems.join("\n"));
        }
        if results.is_empty() {
            return Ok(format!("no symbols match {query:?}"));
        }
        // workspace/symbol may answer with WorkspaceSymbol, whose location can
        // lack a range; give it a zero one.
        for item in &mut results {
            if item["location"].get("range").is_none() {
                item["location"]["range"] = json!({"start": {"line": 0, "character": 0}});
            }
        }
        Ok(self.render_symbols(&Value::Array(results), None))
    }
}

/// Removes Windows' `\\?\` prefix from canonical paths.
fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn render_hover(value: &Value) -> String {
    fn text(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            Value::Array(items) => items
                .iter()
                .map(text)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
            Value::Object(object) => match (object.get("language"), object.get("value")) {
                (Some(language), Some(Value::String(code))) => {
                    format!("```{}\n{code}\n```", language.as_str().unwrap_or_default())
                }
                (_, Some(Value::String(code))) => code.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }
    let mut out = text(&value["contents"]).trim().to_string();
    if out.is_empty() {
        return "no hover information at that position".to_string();
    }
    if out.len() > MAX_HOVER {
        let mut end = MAX_HOVER;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push_str("\n…");
    }
    out
}

/// Files' lines, read once per result.
#[derive(Default)]
struct LineCache {
    files: HashMap<PathBuf, Option<Vec<String>>>,
}

impl LineCache {
    fn line(&mut self, path: &Path, index: usize) -> Option<String> {
        self.files
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                std::fs::read_to_string(path)
                    .ok()
                    .map(|text| text.lines().map(str::to_string).collect())
            })
            .as_ref()?
            .get(index)
            .cloned()
    }
}

impl Lsp {
    /// Errors and warnings in a file an edit just changed, when its server
    /// publishes new ones in time; `None` when there are none or no news.
    async fn problems_after_edit(&self, file: &str) -> Option<String> {
        let path = self.resolve(file).ok()?;
        let (connection, language) = self.connection_for(&path).await.ok()?;
        let since = connection.generation(&path_to_uri(&path));
        let (uri, changed) = connection.sync(&path, &language).ok()?;
        if !changed || !connection.wait_published(&uri, since, EDIT_WAIT).await {
            return None;
        }
        let mut problems: Vec<Value> = connection
            .current(&uri)
            .into_iter()
            .filter(|item| {
                item["severity"]
                    .as_u64()
                    .is_none_or(|severity| severity <= 2)
            })
            .collect();
        if problems.is_empty() {
            return None;
        }
        let total = problems.len();
        problems.truncate(MAX_EDIT_PROBLEMS);
        let mut text = self.render_diagnostics(&path, &problems);
        if total > MAX_EDIT_PROBLEMS {
            text.push_str(&format!("\n… {} more", total - MAX_EDIT_PROBLEMS));
        }
        Some(text)
    }

    /// The problems a language server finds in files an edit changed.
    pub async fn after_edit(&self, files: &[String]) -> Option<String> {
        let checks = async {
            let mut found = Vec::new();
            for file in files {
                if let Some(text) = self.problems_after_edit(file).await {
                    found.push(text);
                }
            }
            found
        };
        let found = tokio::time::timeout(EDIT_BUDGET, checks)
            .await
            .unwrap_or_default();
        (!found.is_empty()).then(|| format!("[lsp diagnostics]\n{}", found.join("\n")))
    }
}

impl crate::agent_loop::EditFeedback for LspTool {
    fn after_edit(&self, files: Vec<String>) -> crate::agent_loop::FeedbackFuture<'_> {
        Box::pin(async move { self.0.after_edit(&files).await })
    }
}

/// The `lsp` tool for the agent loop. Calls share the running servers.
#[derive(Clone)]
pub struct LspTool(pub Arc<Lsp>);

impl ExternalTools for LspTool {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async move { vec![self.0.schema()] })
    }

    fn handles(&self, name: &str) -> bool {
        name == LSP_TOOL
    }

    /// Queries only: reads files inside the workspace and changes nothing.
    fn policy_class(&self, _name: &str) -> Option<ram_tools::ToolClass> {
        None
    }

    fn timeout(&self, _name: &str) -> Duration {
        let startup = self
            .0
            .servers
            .iter()
            .map(|server| server.startup_timeout)
            .max()
            .unwrap_or(DEFAULT_STARTUP);
        startup + REQUEST_TIMEOUT * 2
    }

    fn call(&self, _name: &str, arguments: Value) -> ExternalCallFuture {
        let lsp = self.0.clone();
        Box::pin(async move { lsp.answer(&arguments).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configs_are_read_in_claude_codes_format_and_bad_entries_are_noted() {
        let value = json!({
            "py": {"command": "${CLAUDE_PLUGIN_ROOT}/bin/pyls", "args": ["--stdio"],
                   "extensionToLanguage": {".PY": "python", "pyi": "python"},
                   "env": {"A": "1"}, "startupTimeout": 5000},
            "nocmd": {"extensionToLanguage": {".x": "x"}},
            "noext": {"command": "x"},
            "socket": {"command": "x", "transport": "socket", "extensionToLanguage": {".y": "y"}}
        });
        let vars = vec![("CLAUDE_PLUGIN_ROOT".to_string(), "/plug".to_string())];
        let (servers, notes) = parse_config(&value, "lsp.json", &vars);
        assert_eq!(servers.len(), 1);
        let py = &servers[0];
        assert_eq!(py.command, "/plug/bin/pyls");
        assert_eq!(py.args, ["--stdio"]);
        assert_eq!(py.extensions.keys().collect::<Vec<_>>(), [".py", ".pyi"]);
        assert_eq!(py.startup_timeout, Duration::from_secs(5));
        assert_eq!(py.language_for(Path::new("a/b.Py")), Some("python"));
        assert_eq!(py.language_for(Path::new("a/b.rs")), None);
        assert_eq!(notes.len(), 3, "{notes:?}");
    }

    #[test]
    fn workspace_servers_need_trust_and_later_entries_replace_earlier_ones() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let (home, workspace) = (temp.path().join("home"), temp.path().join("ws"));
        let write = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))
                .unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(path, text).unwrap_or_else(|err| panic!("{err}"));
        };
        write(
            home.join(".ramharness/lsp.json"),
            r#"{"rust": {"command": "rust-analyzer", "extensionToLanguage": {".rs": "rust"}}}"#,
        );
        write(
            workspace.join(".lsp.json"),
            r#"{"rust": {"command": "./ra", "extensionToLanguage": {".rs": "rust"}}}"#,
        );
        let (servers, notes) = discover(&workspace, Some(&home), false);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].command, "rust-analyzer");
        assert!(notes.iter().any(|note| note.contains("trusted")));
        let (servers, _) = discover(&workspace, Some(&home), true);
        assert_eq!(servers[0].command, "./ra");
    }

    #[test]
    fn paths_and_uris_round_trip_and_columns_count_utf16() {
        let path = if cfg!(windows) {
            PathBuf::from(r"C:\Users\a b\proj\é.py")
        } else {
            PathBuf::from("/home/a b/proj/é.py")
        };
        let uri = path_to_uri(&path);
        if cfg!(windows) {
            assert_eq!(uri, "file:///C:/Users/a%20b/proj/%C3%A9.py");
        }
        assert_eq!(
            uri_to_path(&uri).map(|p| p.to_string_lossy().replace('\\', "/")),
            Some(path.to_string_lossy().replace('\\', "/"))
        );
        // A server's `%3A` drive colon compares equal to ours.
        assert_eq!(
            normalize_uri("file:///C%3A/x/y.py"),
            path_to_uri(Path::new("C:/x/y.py"))
        );
        let line = "a😀b = 1";
        assert_eq!(utf16_column(line, 3), 3);
        assert_eq!(char_column(line, 3), 3);
        assert_eq!(utf16_column(line, 1), 0);
        assert_eq!(char_column(line, 0), 1);
    }
}
