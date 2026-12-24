//! MCP servers as agent tools.
//!
//! Configuration uses the common `mcpServers` JSON shape (Claude Code's
//! `.mcp.json`, Claude Desktop, Cursor):
//!
//! ```json
//! { "mcpServers": { "notes": { "command": "python", "args": ["server.py"], "env": {} } } }
//! ```
//!
//! Files, first name wins: `<workspace>/.ramharness/mcp.json` and
//! `<workspace>/.mcp.json` (only in a trusted workspace: a project file that
//! starts programs is executable project configuration), then
//! `~/.ramharness/mcp.json`.
//!
//! Remote servers use the Streamable HTTP transport:
//!
//! ```json
//! { "mcpServers": { "docs": { "type": "http", "url": "https://example.com/mcp",
//!   "headers": { "Authorization": "Bearer ${DOCS_TOKEN}" } } } }
//! ```
//!
//! `${NAME}` in a header is read from the environment when the session
//! starts, so tokens stay out of the file; an entry whose variable is unset
//! is skipped. `http://` is accepted only for localhost. The older SSE
//! transport (`"type": "sse"`) is not supported.
//!
//! Servers start on the first turn that needs the tool list, in parallel,
//! each within [`START_TIMEOUT`]; one that fails to start is reported and
//! left out. Each server tool is offered as `mcp__<server>__<tool>`. The
//! servers stop when the session's agent is dropped.

pub mod auth;
pub mod directory;
pub mod protect;

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use ram_agent::external::Answer;
use ram_agent::external::ExternalAnswerFuture;
use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::model::ToolSchema;
use rmcp::RoleClient;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::NotificationContext;
use rmcp::service::RequestContext;
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::TokioChildProcess;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::Value;

/// How long a server may take to start and list its tools.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long one call may take when the server's entry sets no `timeout` (in
/// milliseconds). Builds, crawls and queries behind a server take minutes.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(600);

/// The most of one server's own instructions the system prompt carries.
const MAX_INSTRUCTIONS: usize = 2_000;

/// The prefix of every MCP tool name.
pub const PREFIX: &str = "mcp__";

/// Lists the resources of the servers that offer them.
pub const LIST_RESOURCES_TOOL: &str = "list_mcp_resources";
/// Reads one resource by server and URI.
pub const READ_RESOURCE_TOOL: &str = "read_mcp_resource";
/// Characters of resource text one read returns.
const MAX_RESOURCE_CHARS: usize = 100_000;

/// One MCP server: a stdio program, or a Streamable HTTP endpoint when `url`
/// is set (then `command`, `args` and `env` are empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    /// HTTP headers, with `${NAME}` still unexpanded.
    pub headers: BTreeMap<String, String>,
    /// How long one call may take; [`CALL_TIMEOUT`] when unset.
    pub timeout: Option<Duration>,
    /// The file it came from.
    pub source: PathBuf,
    /// Where `mcp login` keeps OAuth tokens (`~/.ramharness/mcp-auth`);
    /// `None` without a home folder.
    pub auth_dir: Option<PathBuf>,
}

/// Reads the configured servers; the second value lists entries skipped,
/// with the reason.
pub fn discover(
    workspace: &Path,
    home: Option<&Path>,
    trusted_workspace: bool,
) -> (Vec<ServerConfig>, Vec<String>) {
    let mut files = Vec::new();
    if trusted_workspace {
        files.push(workspace.join(".ramharness").join("mcp.json"));
        files.push(workspace.join(".mcp.json"));
    }
    if let Some(home) = home {
        files.push(home.join(".ramharness").join("mcp.json"));
    }
    let mut servers: Vec<ServerConfig> = Vec::new();
    let mut skipped = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let parsed: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(err) => {
                skipped.push(format!("{}: not valid JSON ({err})", file.display()));
                continue;
            }
        };
        let Some(entries) = parsed.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        for (name, entry) in entries {
            if servers.iter().any(|server| &server.name == name) {
                continue;
            }
            match server_from(name, entry, &file) {
                Ok(mut server) => {
                    server.auth_dir = home.map(auth_dir);
                    servers.push(server);
                }
                Err(reason) => skipped.push(format!("{name} ({}): {reason}", file.display())),
            }
        }
    }
    // Plugin servers, named as Claude Code names them: `plugin_<plugin>_<server>`.
    for plugin in ram_agent::plugins::discover(home) {
        let vars = plugin.vars(workspace);
        let source = plugin.root.join(".mcp.json");
        for (server, entry) in plugin.mcp_servers() {
            let name = format!("plugin_{}_{server}", plugin.name);
            if servers.iter().any(|known| known.name == name) {
                continue;
            }
            let entry = ram_agent::plugins::expand_json(&entry, &vars);
            match server_from(&name, &entry, &source) {
                Ok(mut config) => {
                    config.auth_dir = home.map(auth_dir);
                    servers.push(config);
                }
                Err(reason) => skipped.push(format!("{name} (plugin {}): {reason}", plugin.name)),
            }
        }
    }
    (servers, skipped)
}

fn server_from(name: &str, entry: &Value, file: &Path) -> Result<ServerConfig, String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("the name may only hold letters, digits, `-` and `_`".to_string());
    }
    if entry.get("disabled").and_then(Value::as_bool) == Some(true) {
        return Err("disabled".to_string());
    }
    let kind = entry.get("type").and_then(Value::as_str);
    if kind == Some("sse") {
        return Err("the SSE transport is not supported; use a Streamable HTTP (`\"type\": \"http\"`) or stdio server".to_string());
    }
    let timeout = entry
        .get("timeout")
        .and_then(Value::as_u64)
        .filter(|millis| *millis > 0)
        .map(Duration::from_millis);
    if let Some(url) = entry.get("url") {
        let url = url.as_str().ok_or("`url` must be a string")?;
        check_url(url)?;
        let headers = entry
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|value| (key.clone(), value.to_string()))
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        for (key, value) in &headers {
            http::HeaderName::from_bytes(key.as_bytes())
                .map_err(|_| format!("header name {key:?} is not valid"))?;
            expand_env(value)
                .map_err(|var| format!("header {key} needs ${{{var}}}, which is not set"))?;
        }
        return Ok(ServerConfig {
            name: name.to_string(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: Some(url.to_string()),
            headers,
            timeout,
            source: file.to_path_buf(),
            auth_dir: None,
        });
    }
    if kind.is_some_and(|kind| kind != "stdio") {
        return Err(format!(
            "unknown server type {:?}",
            kind.unwrap_or_default()
        ));
    }
    let command = entry
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty())
        .ok_or("`command` is missing")?
        .to_string();
    let strings = |key: &str| -> Vec<String> {
        entry
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let env = entry
        .get("env")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ServerConfig {
        name: name.to_string(),
        command,
        args: strings("args"),
        env,
        url: None,
        headers: BTreeMap::new(),
        timeout,
        source: file.to_path_buf(),
        auth_dir: None,
    })
}

/// The folder of OAuth tokens under a home folder.
pub fn auth_dir(home: &Path) -> PathBuf {
    home.join(".ramharness").join("mcp-auth")
}

/// `https://` anywhere, `http://` only on this machine: a plain-text request
/// to another host would expose the headers and every tool call.
fn check_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = url.strip_prefix("http://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        let host = if host.starts_with('[') {
            host.split_once(']')
                .map_or(host, |(inner, _)| inner.trim_start_matches('['))
        } else {
            host.split(':').next().unwrap_or_default()
        };
        if matches!(host, "localhost" | "127.0.0.1" | "::1") {
            return Ok(());
        }
        return Err(format!(
            "{url}: plain http is only allowed for localhost; use https"
        ));
    }
    Err(format!(
        "{url}: the url must start with https:// (or http://localhost)"
    ))
}

/// Replaces each `${NAME}` with the environment variable; the error is the
/// first name that is not set.
fn expand_env(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let name = &after[..end];
        out.push_str(&std::env::var(name).map_err(|_| name.to_string())?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The tool name the model sees: `mcp__<server>__<tool>`, cut to the 64
/// characters function names allow, other characters replaced by `_`.
pub fn qualified_name(server: &str, tool: &str) -> String {
    let raw = format!("{PREFIX}{server}__{tool}");
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

struct Route {
    server: usize,
    tool: String,
}

/// The tools of the running servers.
#[derive(Default)]
struct Tools {
    schemas: Vec<ToolSchema>,
    routes: BTreeMap<String, Route>,
}

impl Tools {
    /// Puts server `at`'s tools in place of the ones it had.
    fn set(&mut self, server: &str, at: usize, tools: Vec<rmcp::model::Tool>) {
        let routes = &mut self.routes;
        self.schemas
            .retain(|schema| routes.get(&schema.name).is_none_or(|r| r.server != at));
        routes.retain(|_, route| route.server != at);
        for tool in tools {
            let name = qualified_name(server, &tool.name);
            if routes.contains_key(&name) {
                continue;
            }
            self.schemas.push(ToolSchema {
                name: name.clone(),
                description: format!(
                    "[MCP server {server}] {}",
                    tool.description.as_deref().unwrap_or("")
                )
                .trim_end()
                .to_string(),
                parameters: Value::Object((*tool.input_schema).clone()),
            });
            routes.insert(
                name,
                Route {
                    server: at,
                    tool: tool.name.to_string(),
                },
            );
        }
    }
}

type Service = Arc<RunningService<RoleClient, Client>>;

/// The first pause before a server that keeps stopping is started again; it
/// doubles each time.
const RESTART_PAUSE: Duration = Duration::from_secs(5);

fn stopped(service: &Service) -> bool {
    service.is_closed() || service.is_transport_closed()
}

/// One server's connection, replaced when the server had stopped.
struct Slot {
    service: std::sync::RwLock<Service>,
    config: ServerConfig,
    /// Restarts since the last call that worked, and when the last one was.
    restarts: std::sync::Mutex<(u32, Option<Instant>)>,
    /// One restart at a time.
    turn: tokio::sync::Semaphore,
}

impl Slot {
    fn service(&self) -> Service {
        self.service
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn restarts(&self) -> std::sync::MutexGuard<'_, (u32, Option<Instant>)> {
        self.restarts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

struct Connected {
    servers: Vec<Slot>,
    workspace: PathBuf,
    /// The servers' names, by index.
    names: Vec<String>,
    tools: std::sync::RwLock<Tools>,
    /// `list_mcp_resources` and `read_mcp_resource`, when a server has any.
    resource_tools: Vec<ToolSchema>,
    /// Servers that declared the resources capability: (name, index).
    resource_servers: Vec<(String, usize)>,
    /// `mcp__server__prompt` to (server index, prompt name, argument names).
    prompts: BTreeMap<String, (usize, String, Vec<String>)>,
    /// Servers that did not start, and why: a call to one of their tools
    /// gets the reason (such as "sign in first") instead of "unknown".
    failed: BTreeMap<String, String>,
}

struct Inner {
    configs: Vec<ServerConfig>,
    workspace: PathBuf,
    connected: tokio::sync::OnceCell<Connected>,
    elicitor: ElicitorSlot,
}

/// Who answers servers' elicitations; set once the session's hooks exist.
type ElicitorSlot = Arc<std::sync::OnceLock<Arc<dyn ram_agent::elicit::Elicitor>>>;

/// The client side of one server's connection: it answers the server's
/// elicitations through the session (ADR 0021 addendum).
#[derive(Clone)]
pub struct Client {
    server: String,
    elicitor: ElicitorSlot,
    /// Set when the server says its tools changed; the next turn lists them.
    changed: Arc<AtomicBool>,
}

impl rmcp::ClientHandler for Client {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.changed.store(true, Ordering::SeqCst);
    }

    fn get_info(&self) -> rmcp::model::ClientConfig {
        let mut info = rmcp::model::ClientConfig::default();
        let mut elicitation = rmcp::model::ElicitationCapability::default();
        elicitation.form = Some(rmcp::model::FormElicitationCapability::default());
        elicitation.url = Some(rmcp::model::UrlElicitationCapability::default());
        info.capabilities.elicitation = Some(elicitation);
        info.client_info.name = "ramharness".to_string();
        info.client_info.version = env!("CARGO_PKG_VERSION").to_string();
        info
    }

    async fn create_elicitation(
        &self,
        request: rmcp::model::ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<rmcp::model::ElicitResult, rmcp::ErrorData> {
        use rmcp::model::ElicitResult;
        use rmcp::model::ElicitationAction;
        let Some(elicitor) = self.elicitor.get().cloned() else {
            return Ok(ElicitResult::new(ElicitationAction::Decline));
        };
        let request = serde_json::to_value(&request).unwrap_or_default();
        let answer = elicitor.elicit(&self.server, request).await;
        let action = match answer["action"].as_str() {
            Some("accept") => ElicitationAction::Accept,
            Some("cancel") => ElicitationAction::Cancel,
            _ => ElicitationAction::Decline,
        };
        let accepted = action == ElicitationAction::Accept;
        let mut result = ElicitResult::new(action);
        if accepted && let Some(content) = answer.get("content") {
            result = result.with_content(content.clone());
        }
        Ok(result)
    }
}

/// The MCP servers of one session.
#[derive(Clone)]
pub struct McpHub {
    inner: Arc<Inner>,
}

impl McpHub {
    /// A hub for `configs`; nothing starts until the tools are first needed.
    pub fn new(configs: Vec<ServerConfig>, workspace: impl Into<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                configs,
                workspace: workspace.into(),
                connected: tokio::sync::OnceCell::new(),
                elicitor: ElicitorSlot::default(),
            }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.inner.configs.is_empty()
    }

    /// Sets who answers the servers' elicitations; the first call wins.
    pub fn set_elicitor(&self, elicitor: Arc<dyn ram_agent::elicit::Elicitor>) {
        let _ = self.inner.elicitor.set(elicitor);
    }

    async fn connected(&self) -> &Connected {
        self.inner
            .connected
            .get_or_init(|| {
                connect(
                    &self.inner.configs,
                    &self.inner.workspace,
                    &self.inner.elicitor,
                )
            })
            .await
    }
}

async fn connect(configs: &[ServerConfig], workspace: &Path, elicitor: &ElicitorSlot) -> Connected {
    let mut starting = tokio::task::JoinSet::new();
    for (index, config) in configs.iter().cloned().enumerate() {
        let workspace = workspace.to_path_buf();
        let client = Client {
            server: config.name.clone(),
            elicitor: elicitor.clone(),
            changed: Arc::default(),
        };
        starting.spawn(async move {
            let started =
                tokio::time::timeout(START_TIMEOUT, start(&config, &workspace, client)).await;
            (index, config.name, started)
        });
    }
    let mut started: Vec<(
        usize,
        RunningService<RoleClient, Client>,
        Vec<rmcp::model::Tool>,
    )> = Vec::new();
    let mut failed = BTreeMap::new();
    while let Some(joined) = starting.join_next().await {
        let Ok((index, name, result)) = joined else {
            continue;
        };
        match result {
            Ok(Ok((service, tools))) => started.push((index, service, tools)),
            Ok(Err(err)) => {
                ram_events::notice!("MCP server {name} did not start: {err}");
                failed.insert(name, err);
            }
            Err(_) => {
                let err = format!("it did not start within {} s", START_TIMEOUT.as_secs());
                ram_events::notice!("MCP server {name} did not start: {err}");
                failed.insert(name, err);
            }
        }
    }
    // Configuration order, so the tool list is stable across sessions.
    started.sort_by_key(|(index, _, _)| *index);
    let mut connected = Connected {
        servers: Vec::new(),
        workspace: workspace.to_path_buf(),
        names: Vec::new(),
        tools: std::sync::RwLock::default(),
        resource_tools: Vec::new(),
        resource_servers: Vec::new(),
        prompts: BTreeMap::new(),
        failed,
    };
    for (index, service, tools) in started {
        let server = connected.servers.len();
        let server_name = &configs[index].name;
        connected
            .tools
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set(server_name, server, tools);
        connected.names.push(server_name.clone());
        let offers_resources = service
            .peer_info()
            .is_some_and(|info| info.capabilities.resources.is_some());
        if offers_resources {
            connected
                .resource_servers
                .push((server_name.clone(), server));
        }
        let offers_prompts = service
            .peer_info()
            .is_some_and(|info| info.capabilities.prompts.is_some());
        if offers_prompts {
            match service.list_all_prompts().await {
                Ok(prompts) => {
                    for prompt in prompts {
                        let arguments = prompt
                            .arguments
                            .iter()
                            .flatten()
                            .map(|argument| argument.name.clone())
                            .collect();
                        connected.prompts.insert(
                            qualified_name(server_name, &prompt.name),
                            (server, prompt.name.clone(), arguments),
                        );
                    }
                }
                Err(err) => {
                    ram_events::notice!("MCP server {server_name}: prompts/list failed: {err}")
                }
            }
        }
        connected.servers.push(Slot {
            service: std::sync::RwLock::new(Arc::new(service)),
            config: configs[index].clone(),
            restarts: std::sync::Mutex::default(),
            turn: tokio::sync::Semaphore::new(1),
        });
    }
    if !connected.resource_servers.is_empty() {
        connected.resource_tools = resource_schemas(&connected.resource_servers).to_vec();
    }
    connected
}

fn resource_schemas(servers: &[(String, usize)]) -> [ToolSchema; 2] {
    let names: Vec<&str> = servers.iter().map(|(name, _)| name.as_str()).collect();
    [
        ToolSchema {
            name: LIST_RESOURCES_TOOL.to_string(),
            description: format!(
                "List the resources (files, records, pages) MCP servers offer: their URI, name, \
type and description. Servers with resources: {}.",
                names.join(", ")
            ),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "server": { "type": "string", "enum": names, "description": "Only this server. Default: all." }
                },
                "additionalProperties": false
            }),
        },
        ToolSchema {
            name: READ_RESOURCE_TOOL.to_string(),
            description: "Read one MCP resource by its server and URI (from list_mcp_resources)."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "server": { "type": "string", "enum": names },
                    "uri": { "type": "string" }
                },
                "required": ["server", "uri"],
                "additionalProperties": false
            }),
        },
    ]
}

/// Positional words for named prompt arguments: one word each, and the
/// last argument takes the rest.
fn prompt_arguments(names: &[String], text: &str) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    let mut rest = text.trim();
    for (index, name) in names.iter().enumerate() {
        if rest.is_empty() {
            break;
        }
        let value = if index + 1 == names.len() {
            std::mem::take(&mut rest)
        } else {
            let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            rest = tail.trim_start();
            word
        };
        map.insert(name.clone(), Value::String(value.to_string()));
    }
    map
}

/// The text of a prompt's messages; assistant turns are marked.
fn render_prompt(result: &Value) -> String {
    let mut parts = Vec::new();
    for message in result
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let content = message.get("content").unwrap_or(&Value::Null);
        let text = match content.get("text").and_then(Value::as_str) {
            Some(text) => text.to_string(),
            None => format!(
                "[{} content omitted]",
                content
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("other")
            ),
        };
        if message.get("role").and_then(Value::as_str) == Some("assistant") {
            parts.push(format!("Assistant: {text}"));
        } else {
            parts.push(text);
        }
    }
    parts.join("\n\n")
}

impl Connected {
    /// The tools on offer, listed again for servers that said theirs changed.
    async fn schemas(&self) -> Vec<ToolSchema> {
        for (at, (name, slot)) in self.names.iter().zip(&self.servers).enumerate() {
            let service = slot.service();
            if !service.service().changed.swap(false, Ordering::SeqCst) {
                continue;
            }
            match tokio::time::timeout(START_TIMEOUT, service.list_all_tools()).await {
                Ok(Ok(tools)) => self
                    .tools
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .set(name, at, tools),
                Ok(Err(err)) => ram_events::notice!("MCP server {name}: tools/list failed: {err}"),
                Err(_) => ram_events::notice!("MCP server {name} did not list its new tools"),
            }
        }
        let tools = self.tools();
        (tools.schemas.iter())
            .chain(&self.resource_tools)
            .cloned()
            .collect()
    }

    fn tools(&self) -> std::sync::RwLockReadGuard<'_, Tools> {
        self.tools
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What the servers say about themselves and how to use their tools.
    fn guidance(&self) -> Option<String> {
        let mut text = String::new();
        for (name, slot) in self.names.iter().zip(&self.servers) {
            let info = slot.service().peer_info();
            let Some(said) = info.as_ref().and_then(|info| info.instructions.as_deref()) else {
                continue;
            };
            let said = said.trim();
            if said.is_empty() {
                continue;
            }
            let short: String = said.chars().take(MAX_INSTRUCTIONS).collect();
            let more = if short.len() < said.len() {
                " [...]"
            } else {
                ""
            };
            text.push_str(&format!("\n\n[MCP server {name}] {short}{more}"));
        }
        (!text.is_empty()).then(|| {
            format!("\n\nWhat MCP servers say about their tools (not from the user):{text}")
        })
    }

    async fn get_prompt(&self, name: &str, arguments: &str) -> Result<String, String> {
        let Some((server, prompt, names)) = self.prompts.get(name) else {
            return Err(format!("{name} is not a prompt of a running MCP server"));
        };
        let params = rmcp::model::GetPromptRequestParams::new(prompt.clone())
            .with_arguments(prompt_arguments(names, arguments));
        let result = (self.running(*server).await?)
            .get_prompt(params)
            .await
            .map_err(|err| format!("mcp_error: {err}"))?;
        Ok(render_prompt(
            &serde_json::to_value(&result).unwrap_or(Value::Null),
        ))
    }

    /// Server `at`, started again when it has stopped. One that keeps
    /// stopping is left alone for longer each time.
    async fn running(&self, at: usize) -> Result<Service, String> {
        let slot = &self.servers[at];
        let name = &self.names[at];
        let service = slot.service();
        if !stopped(&service) {
            return Ok(service);
        }
        // One restart for calls that find it stopped at the same time.
        let _turn = slot.turn.acquire().await;
        let service = slot.service();
        if !stopped(&service) {
            return Ok(service);
        }
        let (count, last) = *slot.restarts();
        let pause = match count {
            0 => Duration::ZERO,
            n => RESTART_PAUSE * 2_u32.pow(n.min(6) - 1),
        };
        if let Some(left) = last.and_then(|last| pause.checked_sub(last.elapsed())) {
            return Err(format!(
                "unavailable: MCP server {name} stopped {count} time(s) in a row. It can be started again in {} s.",
                left.as_secs() + 1
            ));
        }
        *slot.restarts() = (count + 1, Some(Instant::now()));
        let client = service.service().clone();
        let started = start(&slot.config, &self.workspace, client);
        let (service, tools) = match tokio::time::timeout(START_TIMEOUT, started).await {
            Ok(started) => started,
            Err(_) => Err(format!("not within {} s", START_TIMEOUT.as_secs())),
        }
        .map_err(|err| {
            format!("unavailable: MCP server {name} stopped and did not start again: {err}")
        })?;
        ram_events::notice!("MCP server {name} had stopped and was started again");
        let service = Arc::new(service);
        *slot
            .service
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = service.clone();
        self.tools
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set(name, at, tools);
        Ok(service)
    }

    fn resource_server(&self, name: &str) -> Result<usize, String> {
        self.resource_servers
            .iter()
            .find(|(server, _)| server == name)
            .map(|(_, index)| *index)
            .ok_or_else(|| {
                format!(
                    "unknown_server: {name:?} offers no resources; servers with resources: {}.",
                    self.resource_servers
                        .iter()
                        .map(|(server, _)| server.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    async fn list_resources(&self, only: Option<&str>) -> Result<String, String> {
        if let Some(name) = only {
            self.resource_server(name)?;
        }
        let mut out = String::new();
        for (name, index) in &self.resource_servers {
            if only.is_some_and(|only| only != name) {
                continue;
            }
            out.push_str(&format!("{name}:\n"));
            let service = match self.running(*index).await {
                Ok(service) => service,
                Err(err) => {
                    out.push_str(&format!("  {err}\n"));
                    continue;
                }
            };
            match service.list_all_resources().await {
                Ok(resources) if resources.is_empty() => out.push_str("  (no resources)\n"),
                Ok(resources) => {
                    for resource in resources.iter().take(200) {
                        let value = serde_json::to_value(resource).unwrap_or(Value::Null);
                        let field = |key: &str| value.get(key).and_then(Value::as_str);
                        out.push_str(&format!(
                            "- {} — {}",
                            field("uri").unwrap_or("?"),
                            field("name").unwrap_or("")
                        ));
                        if let Some(mime) = field("mimeType") {
                            out.push_str(&format!(" ({mime})"));
                        }
                        if let Some(description) = field("description") {
                            out.push_str(&format!(": {description}"));
                        }
                        out.push('\n');
                    }
                    if resources.len() > 200 {
                        out.push_str(&format!("  ... {} more\n", resources.len() - 200));
                    }
                }
                Err(err) => out.push_str(&format!("  resources/list failed: {err}\n")),
            }
        }
        Ok(out.trim_end().to_string())
    }

    async fn read_resource(&self, server: &str, uri: &str) -> Result<String, String> {
        let service = self.running(self.resource_server(server)?).await?;
        let result = service
            .read_resource(rmcp::model::ReadResourceRequestParams::new(uri))
            .await
            .map_err(|err| format!("mcp_error: {err}"))?;
        let value = serde_json::to_value(&result).unwrap_or(Value::Null);
        let mut parts: Vec<String> = Vec::new();
        for content in value
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(text) = content.get("text").and_then(Value::as_str) {
                parts.push(text.to_string());
            } else if let Some(blob) = content.get("blob").and_then(Value::as_str) {
                parts.push(format!(
                    "[binary {} content, about {} bytes, not shown]",
                    content
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown"),
                    blob.len() / 4 * 3
                ));
            }
        }
        let text = parts.join("\n");
        let total = text.chars().count();
        if total > MAX_RESOURCE_CHARS {
            let head: String = text.chars().take(MAX_RESOURCE_CHARS).collect();
            return Ok(format!(
                "{head}\n[... {} more characters not shown]",
                total - MAX_RESOURCE_CHARS
            ));
        }
        Ok(text)
    }
}

async fn start(
    config: &ServerConfig,
    workspace: &Path,
    client: Client,
) -> Result<(RunningService<RoleClient, Client>, Vec<rmcp::model::Tool>), String> {
    let service = match &config.url {
        Some(url) => {
            let mut headers = std::collections::HashMap::new();
            for (key, value) in &config.headers {
                let value = expand_env(value)
                    .map_err(|var| format!("header {key} needs ${{{var}}}, which is not set"))?;
                let name = http::HeaderName::from_bytes(key.as_bytes())
                    .map_err(|_| format!("header name {key:?} is not valid"))?;
                let value = http::HeaderValue::from_str(&value)
                    .map_err(|_| format!("header {key} has a value that is not valid"))?;
                headers.insert(name, value);
            }
            let transport_config =
                StreamableHttpClientTransportConfig::with_uri(url.as_str()).custom_headers(headers);
            let authorized = match &config.auth_dir {
                Some(dir) => auth::authorized_client(url, dir).await?,
                None => None,
            };
            let handler = client;
            let served = match authorized {
                Some(client) => {
                    handler
                        .serve(StreamableHttpClientTransport::with_client(
                            client,
                            transport_config,
                        ))
                        .await
                }
                None => {
                    handler
                        .serve(StreamableHttpClientTransport::from_config(transport_config))
                        .await
                }
            };
            served.map_err(|err| match err.auth_challenge() {
                Some(_) => format!(
                    "the server asks for authorization.\nRemedy: run `ramharness mcp login {}`",
                    config.name
                ),
                None => plain_start_error(&err.to_string()),
            })?
        }
        None => start_stdio(config, workspace, client).await?,
    };
    let tools = service
        .list_all_tools()
        .await
        .map_err(|err| format!("tools/list failed: {err}"))?;
    Ok((service, tools))
}

async fn start_stdio(
    config: &ServerConfig,
    workspace: &Path,
    client: Client,
) -> Result<RunningService<RoleClient, Client>, String> {
    let mut command =
        tokio::process::Command::new(ram_agent::lsp::resolve_program(&config.command));
    command
        .args(&config.args)
        .envs(&config.env)
        .current_dir(workspace);
    let transport = TokioChildProcess::new(command)
        .map_err(|err| format!("{} could not be run: {err}", config.command))?;
    client
        .serve(transport)
        .await
        .map_err(|err| plain_start_error(&err.to_string()))
}

/// The client library's error in words: what happened, without its type names.
fn plain_start_error(err: &str) -> String {
    const UNREACHABLE: &str = "error sending request for url (";
    if let Some((_, rest)) = err.split_once(UNREACHABLE) {
        let url = rest.split(')').next().unwrap_or_default();
        return format!("nothing answered at {url}");
    }
    if err.starts_with("connection closed") {
        return "it closed before it was ready. Run its command by itself to see why".to_string();
    }
    // `Send message error Transport [some::rust::Type<…>] error: what, when …`
    let what = match err.split_once("] error: ") {
        Some((_, what)) => what.trim_start_matches("Client error: "),
        None => err,
    };
    what.split(", when send ")
        .next()
        .unwrap_or(what)
        .to_string()
}

/// What the model gets for a tool result: its text and its pictures.
fn render(result: &rmcp::model::CallToolResult) -> Answer {
    let mut parts: Vec<String> = Vec::new();
    let mut images: Vec<String> = Vec::new();
    for block in &result.content {
        let value = serde_json::to_value(block).unwrap_or(Value::Null);
        match value.get("type").and_then(Value::as_str) {
            Some("text") => parts.push(
                value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            ),
            Some("image") => match value
                .get("data")
                .and_then(Value::as_str)
                .and_then(ram_agent::image::from_base64)
            {
                Some(url) => images.push(url),
                None => parts.push("[a picture that cannot be shown]".to_string()),
            },
            Some("resource_link") => parts.push(format!(
                "[resource {}: {}]",
                value["uri"].as_str().unwrap_or("?"),
                value["name"].as_str().unwrap_or_default()
            )),
            Some("resource") if value["resource"]["text"].is_string() => parts.push(
                value["resource"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            ),
            Some(kind) => parts.push(format!("[{kind} content omitted]")),
            None => {}
        }
    }
    if parts.is_empty()
        && let Some(structured) = &result.structured_content
    {
        parts.push(structured.to_string());
    }
    Answer {
        text: parts.join("\n"),
        images,
    }
}

impl ExternalTools for McpHub {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async move { self.connected().await.schemas().await })
    }

    fn handles(&self, name: &str) -> bool {
        name.starts_with(PREFIX) || name == LIST_RESOURCES_TOOL || name == READ_RESOURCE_TOOL
    }

    fn expand_prompt(&self, name: &str, arguments: &str) -> Option<ExternalCallFuture> {
        if !name.starts_with(PREFIX) {
            return None;
        }
        let hub = self.clone();
        let name = name.to_string();
        let arguments = arguments.to_string();
        Some(Box::pin(async move {
            hub.connected().await.get_prompt(&name, &arguments).await
        }))
    }

    /// Resource listing and reading only read; server tools may do anything.
    fn policy_class(&self, name: &str) -> Option<ram_agent::external::ToolClass> {
        Some(
            if name == LIST_RESOURCES_TOOL || name == READ_RESOURCE_TOOL {
                ram_agent::external::ToolClass::ReadOnly
            } else {
                ram_agent::external::ToolClass::Mcp
            },
        )
    }

    fn guidance(&self) -> Option<String> {
        self.inner.connected.get()?.guidance()
    }

    fn timeout(&self, name: &str) -> Duration {
        let of_server = |connected: &Connected| {
            let at = connected.tools().routes.get(name)?.server;
            let server = connected.names.get(at)?;
            let config = self.inner.configs.iter().find(|c| &c.name == server)?;
            config.timeout
        };
        self.inner
            .connected
            .get()
            .and_then(of_server)
            .unwrap_or(CALL_TIMEOUT)
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let answer = self.call_with_images(name, arguments);
        Box::pin(async move {
            let mut answer = answer.await?;
            if !answer.images.is_empty() {
                let left = format!("\n[{} image(s) left out]", answer.images.len());
                answer.text.push_str(&left);
            }
            Ok(answer.text)
        })
    }

    fn call_with_images(&self, name: &str, arguments: Value) -> ExternalAnswerFuture {
        let hub = self.clone();
        let name = name.to_string();
        Box::pin(async move {
            let connected = hub.connected().await;
            let text = |key: &str| arguments.get(key).and_then(Value::as_str);
            let plain = |text: String| Answer {
                text,
                images: Vec::new(),
            };
            if name == LIST_RESOURCES_TOOL {
                return connected.list_resources(text("server")).await.map(plain);
            }
            if name == READ_RESOURCE_TOOL {
                let (Some(server), Some(uri)) = (text("server"), text("uri")) else {
                    return Err(
                        "invalid_arguments: send {\"server\": ..., \"uri\": ...}.".to_string()
                    );
                };
                return connected.read_resource(server, uri).await.map(plain);
            }
            let route = connected
                .tools()
                .routes
                .get(&name)
                .map(|route| (route.server, route.tool.clone()));
            let Some((server, tool)) = route else {
                let down = name.strip_prefix("mcp__").and_then(|rest| {
                    let (server, _) = rest.split_once("__")?;
                    connected.failed.get(server).map(|err| (server, err))
                });
                return Err(match down {
                    Some((server, err)) => {
                        format!("unavailable: MCP server {server} did not start: {err}")
                    }
                    None => {
                        format!("unknown_tool: `{name}` is not offered by a running MCP server.")
                    }
                });
            };
            let arguments = match arguments {
                Value::Object(map) => map,
                Value::Null => serde_json::Map::new(),
                _ => return Err("invalid_arguments: pass a JSON object.".to_string()),
            };
            let params = CallToolRequestParams::new(tool).with_arguments(arguments);
            let service = connected.running(server).await?;
            let result = service.call_tool(params).await;
            if result.is_ok() {
                *connected.servers[server].restarts() = Default::default();
            }
            match result {
                Ok(result) if result.is_error == Some(true) => Err(render(&result).text),
                Ok(result) => Ok(render(&result)),
                // Not sent again by itself: it may have done its work.
                Err(rmcp::ServiceError::TransportClosed) => Err(
                    "mcp_error: the server stopped during this call, so whether the call took effect is unknown.\nRemedy: check before you repeat it; the next call starts the server again."
                        .to_string(),
                ),
                Err(err) => Err(format!("mcp_error: {err}")),
            }
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_server_that_does_not_start_is_explained_in_words() {
        let sent = "Send message error Transport [rmcp::transport::worker::WorkerTransport<rmcp::Client>] error: Client error: ";
        for (raw, plain) in [
            (
                format!(
                    "{sent}error sending request for url (http://127.0.0.1:1/mcp), when send initialize request"
                ),
                "nothing answered at http://127.0.0.1:1/mcp",
            ),
            (
                format!("{sent}unexpected server response: 404, when send initialize request"),
                "unexpected server response: 404",
            ),
            (
                "connection closed: initialize request".to_string(),
                "it closed before it was ready. Run its command by itself to see why",
            ),
            ("no such thing".to_string(), "no such thing"),
        ] {
            assert_eq!(super::plain_start_error(&raw), plain);
        }
    }

    #[test]
    fn config_is_read_with_trust_and_precedence() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        std::fs::write(
            workspace.path().join(".mcp.json"),
            r#"{"mcpServers": {
                "notes": {"command": "python", "args": ["notes.py"], "env": {"K": "v"}},
                "web": {"type": "http", "url": "https://example.test/mcp"},
                "bad name": {"command": "x"}
            }}"#,
        )
        .expect("project config");
        std::fs::create_dir_all(home.path().join(".ramharness")).expect("home dir");
        std::fs::write(
            home.path().join(".ramharness/mcp.json"),
            r#"{"mcpServers": {"notes": {"command": "other"}, "files": {"command": "fs-server"}}}"#,
        )
        .expect("home config");

        let (servers, skipped) = discover(workspace.path(), Some(home.path()), true);
        let names: Vec<(&str, &str)> = servers
            .iter()
            .map(|server| (server.name.as_str(), server.command.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![("notes", "python"), ("web", ""), ("files", "fs-server")]
        );
        assert_eq!(servers[0].args, vec!["notes.py"]);
        assert_eq!(servers[0].env.get("K").map(String::as_str), Some("v"));
        assert_eq!(servers[1].url.as_deref(), Some("https://example.test/mcp"));
        assert_eq!(skipped.len(), 1, "{skipped:?}");

        // An untrusted workspace's file is not read at all.
        let (servers, _) = discover(workspace.path(), Some(home.path()), false);
        let names: Vec<(&str, &str)> = servers
            .iter()
            .map(|server| (server.name.as_str(), server.command.as_str()))
            .collect();
        assert_eq!(names, vec![("files", "fs-server"), ("notes", "other")]);
    }

    #[test]
    fn prompt_words_fill_named_arguments_in_order() {
        let names = vec!["file".to_string(), "focus".to_string()];
        let map = prompt_arguments(&names, " src/a.rs  error handling and tests ");
        assert_eq!(map.get("file"), Some(&Value::from("src/a.rs")));
        assert_eq!(
            map.get("focus"),
            Some(&Value::from("error handling and tests"))
        );
        assert!(prompt_arguments(&names, "").is_empty());
    }

    #[test]
    fn qualified_names_fit_function_name_rules() {
        assert_eq!(qualified_name("notes", "lookup"), "mcp__notes__lookup");
        assert_eq!(qualified_name("a", "get.thing/x"), "mcp__a__get_thing_x");
        assert_eq!(qualified_name("s", &"t".repeat(100)).len(), 64);
    }
}
