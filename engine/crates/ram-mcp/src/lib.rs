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
//! `~/.ramharness/mcp.json`. Only stdio servers are supported; entries with a
//! `url` are reported and skipped.
//!
//! Servers start on the first turn that needs the tool list, in parallel,
//! each within [`START_TIMEOUT`]; one that fails to start is reported and
//! left out. Each server tool is offered as `mcp__<server>__<tool>`. The
//! servers stop when the session's agent is dropped.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::model::ToolSchema;
use rmcp::RoleClient;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::transport::TokioChildProcess;
use serde_json::Value;

/// How long a server may take to start and list its tools.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);

/// The prefix of every MCP tool name.
pub const PREFIX: &str = "mcp__";

/// One stdio MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The file it came from.
    pub source: PathBuf,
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
                Ok(server) => servers.push(server),
                Err(reason) => skipped.push(format!("{name} ({}): {reason}", file.display())),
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
    if entry.get("url").is_some() {
        return Err("HTTP MCP servers are not supported yet; use a stdio server".to_string());
    }
    if entry.get("disabled").and_then(Value::as_bool) == Some(true) {
        return Err("disabled".to_string());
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
        source: file.to_path_buf(),
    })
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

struct Connected {
    servers: Vec<RunningService<RoleClient, ()>>,
    schemas: Vec<ToolSchema>,
    routes: BTreeMap<String, Route>,
}

struct Inner {
    configs: Vec<ServerConfig>,
    workspace: PathBuf,
    connected: tokio::sync::OnceCell<Connected>,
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
            }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.inner.configs.is_empty()
    }

    async fn connected(&self) -> &Connected {
        self.inner
            .connected
            .get_or_init(|| connect(&self.inner.configs, &self.inner.workspace))
            .await
    }
}

async fn connect(configs: &[ServerConfig], workspace: &Path) -> Connected {
    let mut starting = tokio::task::JoinSet::new();
    for (index, config) in configs.iter().cloned().enumerate() {
        let workspace = workspace.to_path_buf();
        starting.spawn(async move {
            let started = tokio::time::timeout(START_TIMEOUT, start(&config, &workspace)).await;
            (index, config.name, started)
        });
    }
    let mut started: Vec<(
        usize,
        RunningService<RoleClient, ()>,
        Vec<rmcp::model::Tool>,
    )> = Vec::new();
    while let Some(joined) = starting.join_next().await {
        let Ok((index, name, result)) = joined else {
            continue;
        };
        match result {
            Ok(Ok((service, tools))) => started.push((index, service, tools)),
            Ok(Err(err)) => eprintln!("ramharness: MCP server {name} did not start: {err}"),
            Err(_) => eprintln!(
                "ramharness: MCP server {name} did not start within {} s",
                START_TIMEOUT.as_secs()
            ),
        }
    }
    // Configuration order, so the tool list is stable across sessions.
    started.sort_by_key(|(index, _, _)| *index);
    let mut connected = Connected {
        servers: Vec::new(),
        schemas: Vec::new(),
        routes: BTreeMap::new(),
    };
    for (index, service, tools) in started {
        let server = connected.servers.len();
        let server_name = &configs[index].name;
        for tool in tools {
            let name = qualified_name(server_name, &tool.name);
            if connected.routes.contains_key(&name) {
                continue;
            }
            connected.schemas.push(ToolSchema {
                name: name.clone(),
                description: format!(
                    "[MCP server {server_name}] {}",
                    tool.description.as_deref().unwrap_or("")
                )
                .trim_end()
                .to_string(),
                parameters: Value::Object((*tool.input_schema).clone()),
            });
            connected.routes.insert(
                name,
                Route {
                    server,
                    tool: tool.name.to_string(),
                },
            );
        }
        connected.servers.push(service);
    }
    connected
}

async fn start(
    config: &ServerConfig,
    workspace: &Path,
) -> Result<(RunningService<RoleClient, ()>, Vec<rmcp::model::Tool>), String> {
    let mut command = tokio::process::Command::new(resolve_program(&config.command));
    command
        .args(&config.args)
        .envs(&config.env)
        .current_dir(workspace);
    let transport = TokioChildProcess::new(command).map_err(|err| err.to_string())?;
    let service = ().serve(transport).await.map_err(|err| err.to_string())?;
    let tools = service
        .list_all_tools()
        .await
        .map_err(|err| format!("tools/list failed: {err}"))?;
    Ok((service, tools))
}

/// Finds `npx`-style shims on Windows, where spawning needs the extension.
fn resolve_program(command: &str) -> PathBuf {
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

/// The text the model reads for a tool result.
fn render(result: &rmcp::model::CallToolResult) -> String {
    let mut parts: Vec<String> = Vec::new();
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
            Some(kind) => parts.push(format!("[{kind} content omitted]")),
            None => {}
        }
    }
    if parts.is_empty()
        && let Some(structured) = &result.structured_content
    {
        parts.push(structured.to_string());
    }
    parts.join("\n")
}

impl ExternalTools for McpHub {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async move { self.connected().await.schemas.clone() })
    }

    fn handles(&self, name: &str) -> bool {
        name.starts_with(PREFIX)
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let hub = self.clone();
        let name = name.to_string();
        Box::pin(async move {
            let connected = hub.connected().await;
            let Some(route) = connected.routes.get(&name) else {
                return Err(format!(
                    "unknown_tool: `{name}` is not offered by a running MCP server."
                ));
            };
            let arguments = match arguments {
                Value::Object(map) => map,
                Value::Null => serde_json::Map::new(),
                _ => return Err("invalid_arguments: pass a JSON object.".to_string()),
            };
            let params = CallToolRequestParams::new(route.tool.clone()).with_arguments(arguments);
            match connected.servers[route.server].call_tool(params).await {
                Ok(result) if result.is_error == Some(true) => Err(render(&result)),
                Ok(result) => Ok(render(&result)),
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
        assert_eq!(names, vec![("notes", "python"), ("files", "fs-server")]);
        assert_eq!(servers[0].args, vec!["notes.py"]);
        assert_eq!(servers[0].env.get("K").map(String::as_str), Some("v"));
        assert_eq!(skipped.len(), 2, "{skipped:?}");

        // An untrusted workspace's file is not read at all.
        let (servers, _) = discover(workspace.path(), Some(home.path()), false);
        let names: Vec<(&str, &str)> = servers
            .iter()
            .map(|server| (server.name.as_str(), server.command.as_str()))
            .collect();
        assert_eq!(names, vec![("files", "fs-server"), ("notes", "other")]);
    }

    #[test]
    fn qualified_names_fit_function_name_rules() {
        assert_eq!(qualified_name("notes", "lookup"), "mcp__notes__lookup");
        assert_eq!(qualified_name("a", "get.thing/x"), "mcp__a__get_thing_x");
        assert_eq!(qualified_name("s", &"t".repeat(100)).len(), 64);
    }
}
