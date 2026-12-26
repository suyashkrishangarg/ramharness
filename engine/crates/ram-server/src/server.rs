//! The headless control plane.
//!
//! [`Server`] owns the session root, the live session registry and the provider
//! configuration. It exposes one method per JSON-RPC operation; transports
//! (stdio, Unix domain socket) only move lines and never hold session state.
//!
//! Streaming is a notification, not a response extension: `session/prompt`
//! emits one `event` notification per durable event of the turn and then returns
//! the terminal summary as its response. A script that only reads responses can
//! ignore notifications; a script that wants live output reads both.

use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use ram_core::CoreError;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::SessionHandle;
use ram_core::TurnProvider;
use ram_core::history_from_log;
use ram_events::EventEnvelope;
use ram_events::index::SessionIndex;
use ram_events::kinds;
use ram_events::segment::replay_session;
use ram_events::validate_session_id;
use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;
use ram_protocol::jsonrpc::Capabilities;
use ram_protocol::jsonrpc::Welcome;
use ram_protocol::jsonrpc::negotiate_handshake;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use crate::doctor;
use crate::error::ServerError;
use crate::hub::BroadcastHub;
use crate::params::ApprovalRequestParams;
use crate::params::ApprovalResolveParams;
use crate::params::AttachParams;
use crate::params::EventsParams;
use crate::params::InitializeParams;
use crate::params::ListParams;
use crate::params::PromptParams;
use crate::params::SessionParams;
use crate::params::StartParams;
use crate::params::decode;
use crate::provider::AgentOptions;
use crate::provider::ProviderSpec;
use crate::registry::Registry;

/// Future returned by [`Notifier::notify`].
pub type NotifyFuture<'a> = Pin<Box<dyn Future<Output = Result<(), ServerError>> + Send + 'a>>;

/// Where a control surface writes notifications and responses.
///
/// A transport implements [`Notifier::send`] over its write half; tests use
/// [`NullNotifier`] or a capture. The trait is object-safe without `async-trait`.
pub trait Notifier: Send + Sync {
    /// Writes one complete JSON value as one line.
    fn send(&self, value: Value) -> NotifyFuture<'_>;

    /// The connection's client id, when it has one: a session's broadcasts
    /// skip it for what it was already sent directly.
    fn client_id(&self) -> Option<&str> {
        None
    }

    /// Writes a JSON-RPC notification.
    fn notify(&self, method: &str, params: Value) -> NotifyFuture<'_> {
        let notification = ram_protocol::jsonrpc::JsonRpcNotification {
            jsonrpc: ram_protocol::jsonrpc::JSONRPC_VERSION.to_string(),
            method: method.to_string(),
            params: Some(params),
        };
        Box::pin(async move {
            let value = serde_json::to_value(notification)?;
            self.send(value).await
        })
    }
}

/// A notifier that drops every message.
pub struct NullNotifier;

impl Notifier for NullNotifier {
    fn send(&self, _value: Value) -> NotifyFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

/// Everything one server process needs.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Root that holds one directory per session.
    pub root: PathBuf,
    /// Workspace the engine is allowed to touch once tools are wired in.
    pub workspace: PathBuf,
    /// Agent identity recorded in every event.
    pub agent_id: String,
    /// Provider a session uses unless it asks for another.
    pub provider: ProviderSpec,
    /// Model override applied when a client names another provider.
    pub model: Option<String>,
    /// Optional bearer token required to authenticate clients.
    pub auth_token: Option<String>,
    /// Agent profile: `minimal`, `standard` (default) or `chat` (no tools).
    pub profile: String,
    /// The model's context window in tokens, when known.
    pub context_window: Option<u64>,
    /// Permission mode for tool calls. `None` lets the sandbox be the only
    /// boundary (every call runs); a mode adds the policy engine.
    pub permission_mode: Option<ram_policy::PermissionMode>,
    /// Lets a client switch a session to any mode, not only to a stricter one
    /// than `permission_mode`: for a client that is the person's own app.
    pub any_permission_mode: bool,
    /// Nobody chose a model and none is ready: a session has to name one.
    pub no_model: bool,
    /// Who answers the policy's "ask"; `None` denies those calls.
    pub approver: Option<crate::provider::ApproverHandle>,
    /// The workspace's trust decision. `Unknown` (the default) refuses shell
    /// and extension calls under a permission mode; `run` and `exec` trust
    /// the folder they are started in, as `claude -p` and `codex exec` do.
    pub trust: ram_policy::ProjectTrust,
    /// Fallbacks, summarizer and escalation models.
    pub routing: crate::provider::Routing,
    /// Reasoning effort and temperature a session starts with.
    pub sampling: ram_agent::sampling::Sampling,
    /// A harness variant applied to every session's profile (ADR 0024).
    pub variant: Option<std::sync::Arc<ram_agent::variant::Variant>>,
    /// Snapshot the workspace before each turn's first change.
    pub checkpoints: bool,
    /// Run plugin monitors (`run` and `serve`; not `exec`, as Claude Code
    /// does not start them with `-p`).
    pub monitors: bool,
    /// Without an approver, ask the session's connected clients
    /// (`approval/request`) instead of denying. For `serve`.
    pub client_approvals: bool,
    /// Sandboxed commands and `web_fetch` may use the network.
    pub allow_network: bool,
    /// The workspace is the app's folder for chats without a project.
    pub no_project: bool,
    /// Offer the `computer` tool on this desktop (ADR 0048).
    pub computer_use: bool,
    /// Folders added to the workspace (`--add-dir`).
    pub added_dirs: Vec<PathBuf>,
    /// Offer `view_image` whatever the model's name says.
    pub vision: bool,
    /// Where it is kept which models take pictures; `None` asks no model.
    pub sight: Option<PathBuf>,
    /// Sessions plan instead of acting (`--plan`).
    pub plan: bool,
    /// Command-line tool, prompt and step changes.
    pub overrides: crate::provider::SessionOverrides,
    /// Optional verified organization-managed policy enforced across every session (C3.7).
    pub managed_policy: Option<std::sync::Arc<ram_policy::VerifiedManagedPolicy>>,
}

impl ServerConfig {
    pub fn new(root: impl Into<PathBuf>, workspace: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            workspace: workspace.into(),
            agent_id: ram_events::DEFAULT_AGENT_ID.to_string(),
            provider: ProviderSpec::Echo,
            model: None,
            auth_token: None,
            profile: "standard".to_string(),
            context_window: None,
            permission_mode: None,
            any_permission_mode: false,
            no_model: false,
            approver: None,
            trust: ram_policy::ProjectTrust::Unknown,
            routing: crate::provider::Routing::default(),
            sampling: Default::default(),
            variant: None,
            checkpoints: true,
            monitors: false,
            client_approvals: false,
            allow_network: false,
            no_project: false,
            computer_use: false,
            added_dirs: Vec::new(),
            vision: false,
            sight: None,
            plan: false,
            overrides: crate::provider::SessionOverrides::default(),
            managed_policy: None,
        }
    }

    /// Enforces a verified organization-managed policy on every session (C3.7).
    pub fn with_managed_policy(mut self, policy: ram_policy::VerifiedManagedPolicy) -> Self {
        self.managed_policy = Some(std::sync::Arc::new(policy));
        self
    }

    /// Applies command-line tool, prompt and step changes to every session.
    pub fn with_overrides(mut self, overrides: crate::provider::SessionOverrides) -> Self {
        self.overrides = overrides;
        self
    }

    /// Sessions read and reply with a plan; nothing is changed.
    pub fn with_plan_mode(mut self, on: bool) -> Self {
        self.plan = on;
        self
    }

    /// Offers `view_image` to any model, not only those whose name says
    /// they take images.
    pub fn with_vision(mut self, on: bool) -> Self {
        self.vision = on;
        self
    }

    /// Asks a model nobody knows about once whether it takes pictures, and keeps that in `store`.
    pub fn with_sight(mut self, store: Option<PathBuf>) -> Self {
        self.sight = store;
        self
    }

    /// Lets sandboxed commands and `web_fetch` use the network.
    pub fn with_network(mut self, allow: bool) -> Self {
        self.allow_network = allow;
        self
    }

    /// Sessions have no project: their sandboxed commands, which have no
    /// internet, run without a question.
    pub fn with_no_project(mut self, on: bool) -> Self {
        self.no_project = on;
        self
    }

    /// Offers the `computer` tool: the desktop's screen, mouse and keyboard.
    pub fn with_computer_use(mut self, on: bool) -> Self {
        self.computer_use = on;
        self
    }

    /// Adds folders the sessions may read and write besides the workspace.
    pub fn with_added_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.added_dirs = dirs;
        self
    }

    /// Sets the session's model routing.
    /// Applies a harness variant to every session's profile.
    pub fn with_variant(
        mut self,
        variant: Option<std::sync::Arc<ram_agent::variant::Variant>>,
    ) -> Self {
        self.variant = variant;
        self
    }

    pub fn with_sampling(mut self, sampling: ram_agent::sampling::Sampling) -> Self {
        self.sampling = sampling;
        self
    }

    pub fn with_routing(mut self, routing: crate::provider::Routing) -> Self {
        self.routing = routing;
        self
    }

    /// Records the workspace's trust decision.
    pub fn with_trust(mut self, trust: ram_policy::ProjectTrust) -> Self {
        self.trust = trust;
        self
    }

    /// Sets the model's context window.
    pub fn with_context_window(mut self, tokens: Option<u64>) -> Self {
        self.context_window = tokens;
        self
    }

    /// Sets the permission mode and who answers its questions.
    pub fn with_permissions(
        mut self,
        mode: Option<ram_policy::PermissionMode>,
        approver: Option<std::sync::Arc<dyn ram_agent::Approver>>,
    ) -> Self {
        self.permission_mode = mode;
        self.approver = approver.map(crate::provider::ApproverHandle);
        self
    }

    /// Lets clients switch a session to any permission mode.
    pub fn with_any_permission_mode(mut self, any: bool) -> Self {
        self.any_permission_mode = any;
        self
    }

    /// Lets connected clients answer the policy's questions.
    pub fn with_client_approvals(mut self, enabled: bool) -> Self {
        self.client_approvals = enabled;
        self
    }

    /// Turns workspace checkpoints on or off.
    pub fn with_checkpoints(mut self, enabled: bool) -> Self {
        self.checkpoints = enabled;
        self
    }

    /// Runs plugin monitors in this server's sessions.
    pub fn with_monitors(mut self, enabled: bool) -> Self {
        self.monitors = enabled;
        self
    }

    /// Sets the agent profile sessions run with.
    pub fn with_profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = profile.into();
        self
    }

    pub fn with_provider(mut self, provider: ProviderSpec) -> Self {
        self.provider = provider;
        self
    }

    pub fn with_no_model(mut self, none: bool) -> Self {
        self.no_model = none;
        self
    }

    pub fn with_model(mut self, model: Option<String>) -> Self {
        self.model = model;
        self
    }

    pub fn with_agent_id(mut self, agent_id: impl Into<String>) -> Self {
        self.agent_id = agent_id.into();
        self
    }

    pub fn with_auth_token(mut self, auth_token: impl Into<String>) -> Self {
        self.auth_token = Some(auth_token.into());
        self
    }
}

/// The control plane: sessions, providers and the methods clients call.
pub struct Server {
    config: ServerConfig,
    registry: Registry,
    seams: ram_seams::Registry,
    policy_seam_name: String,
    sandbox_seam_name: String,
    approvals: Arc<ram_policy::ApprovalRegistry>,
    broadcaster: Arc<BroadcastHub>,
    /// Each open session's mode, changed by `session/mode`.
    modes: std::sync::Mutex<std::collections::HashMap<String, Arc<ram_agent::mode::ModeSwitch>>>,
    /// Each open session's effort and temperature (`session/settings`).
    samplings: std::sync::Mutex<
        std::collections::HashMap<String, Arc<ram_agent::sampling::SharedSampling>>,
    >,
    /// Each open session's model switch (`session/model`).
    models: std::sync::Mutex<
        std::collections::HashMap<String, Arc<ram_agent::model_switch::ModelSwitch>>,
    >,
    /// Each open session's queue of slash-command shell lines.
    prompt_shells: std::sync::Mutex<
        std::collections::HashMap<String, Arc<ram_agent::prompt_shell::PromptShell>>,
    >,
    /// What each open session may read on the web without asking.
    pages: std::sync::Mutex<std::collections::HashMap<String, crate::web::FoundPages>>,
    /// Each open session's scheduled prompts, run by its timer.
    schedules:
        std::sync::Mutex<std::collections::HashMap<String, Arc<ram_agent::schedule::Schedules>>>,
    /// Each open session's folders added with `session/add_dir`.
    session_dirs:
        std::sync::Mutex<std::collections::HashMap<String, Arc<ram_agent::added_dirs::AddedDirs>>>,
    /// Where each open session works: its workspace or a worktree it
    /// entered (ADR 0047).
    places:
        std::sync::Mutex<std::collections::HashMap<String, Arc<crate::session_worktree::Place>>>,
    /// Each lead session's agent team (ADR 0046).
    teams: Arc<crate::team::TeamDirectory>,
    /// Each open session's steering queue (ADR 0049).
    steerings: std::sync::Mutex<std::collections::HashMap<String, Arc<ram_agent::steer::Steering>>>,
    /// Each open session's background jobs. Weak: they end with the session.
    jobs:
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Weak<ram_agent::jobs::Jobs>>>,
}

/// What `session/mode` answers and broadcasts.
fn mode_json(session_id: &str, mode: ram_agent::mode::Mode, changed: bool) -> Value {
    json!({
        "session_id": session_id,
        "plan": mode.plan,
        "permission_mode": ram_agent::mode::Mode::permission_name(mode.permission),
        "changed": changed,
    })
}

impl Server {
    /// Creates the session root if it does not exist yet.
    pub fn new(config: ServerConfig) -> Result<Self, ServerError> {
        std::fs::create_dir_all(&config.root)?;
        let policy_seam_name = config
            .managed_policy
            .as_ref()
            .map(|policy| format!("managed:{}", policy.key_id()))
            .unwrap_or_else(|| "default".to_string());
        let sandbox_seam_name = if ram_sandbox::MxcProbe::detect().is_available() {
            "mxc"
        } else {
            "local"
        }
        .to_string();
        let seams = crate::seams::build_registry(&policy_seam_name, &sandbox_seam_name);
        Ok(Self {
            config,
            registry: Registry::new(),
            seams,
            policy_seam_name,
            sandbox_seam_name,
            approvals: Arc::new(ram_policy::ApprovalRegistry::new()),
            broadcaster: Arc::new(BroadcastHub::new()),
            modes: std::sync::Mutex::default(),
            samplings: std::sync::Mutex::default(),
            models: std::sync::Mutex::default(),
            prompt_shells: std::sync::Mutex::default(),
            pages: std::sync::Mutex::default(),
            schedules: std::sync::Mutex::default(),
            session_dirs: std::sync::Mutex::default(),
            places: std::sync::Mutex::default(),
            teams: Arc::default(),
            steerings: std::sync::Mutex::default(),
            jobs: std::sync::Mutex::default(),
        })
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    pub fn root(&self) -> &Path {
        &self.config.root
    }

    pub fn broadcaster(&self) -> &Arc<BroadcastHub> {
        &self.broadcaster
    }

    pub fn approvals(&self) -> &Arc<ram_policy::ApprovalRegistry> {
        &self.approvals
    }

    /// Validates an incoming client authorization token against [`ServerConfig::auth_token`].
    pub fn validate_auth(&self, token: Option<&str>) -> Result<(), ServerError> {
        if let Some(expected) = &self.config.auth_token {
            match token {
                Some(t) if t == expected => Ok(()),
                _ => Err(ServerError::Unauthorized(
                    "missing or invalid authorization token".to_string(),
                )),
            }
        } else {
            Ok(())
        }
    }

    /// Ids of sessions that are live in this process.
    pub fn live_sessions(&self) -> Vec<String> {
        self.registry.ids()
    }

    /// Dispatches one method. `params` is the request's `params` value.
    pub async fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        notifier: &dyn Notifier,
    ) -> Result<Value, ServerError> {
        match method {
            "ping" => self.ping(params),
            "auth" => self.auth(params),
            "initialize" => self.initialize(params),
            "version" => Ok(self.version()),
            "doctor" => Ok(doctor::report(&self.config, self.registry.len())),
            "session/list" => self.session_list(params).await,
            "session/start" => self.session_start(params).await,
            "session/resume" => self.session_resume(params).await,
            "session/fork" => self.session_fork(params).await,
            "session/title" => self.session_title(params).await,
            "session/attach" => self.session_attach(params).await,
            "session/prompt" => self.session_prompt(params, notifier).await,
            "session/cancel" => self.session_cancel(params).await,
            "session/mode" => self.session_mode(params).await,
            "session/model" => self.session_model(params).await,
            "session/settings" => self.session_settings(params),
            "session/add_dir" => self.session_add_dir(params),
            "session/rewind" => self.session_rewind(params).await,
            "session/end" => self.session_end(params).await,
            "session/events" => self.session_events(params).await,
            "session/steer" => self.session_steer(params),
            "session/jobs" => self.session_jobs(params),
            "team/list" => self.team_list(params),
            "team/message" => self.team_message(params),
            "mcp/list" => Ok(self.mcp_list()),
            "mcp/login" => self.mcp_login(params, notifier).await,
            "mcp/logout" => self.mcp_logout(params),
            "approval/request" => self.approval_request(params).await,
            "approval/resolve" => self.approval_resolve(params).await,
            other => Err(ServerError::UnknownMethod(other.to_string())),
        }
    }

    /// Shuts down every live session, recording a clean end in each log.
    pub async fn shutdown(&self) {
        for session_id in self.registry.ids() {
            if let Some(handle) = self.registry.remove(&session_id) {
                let _ = handle.shutdown().await;
            }
        }
    }

    /// The MCP servers sessions here would load, as `ramharness mcp` lists
    /// them, with each HTTP server's sign-in state.
    fn mcp_servers(&self) -> (Vec<ram_mcp::ServerConfig>, Vec<String>) {
        let home = crate::provider::user_home();
        ram_mcp::discover(
            &self.config.workspace,
            home.as_deref(),
            self.config.trust == ram_policy::ProjectTrust::Trusted,
        )
    }

    fn mcp_list(&self) -> Value {
        let (servers, skipped) = self.mcp_servers();
        let servers: Vec<Value> = servers
            .iter()
            .map(|server| match &server.url {
                Some(url) => json!({
                    "name": server.name,
                    "transport": "http",
                    "url": url,
                    "signed_in": server
                        .auth_dir
                        .as_ref()
                        .is_some_and(|dir| ram_mcp::auth::FileStore::new(dir, url).exists()),
                }),
                None => json!({
                    "name": server.name,
                    "transport": "stdio",
                    "command": server.command,
                }),
            })
            .collect();
        json!({ "servers": servers, "skipped": skipped })
    }

    /// The URL and token folder of the HTTP server `name`.
    fn mcp_http(&self, name: &str) -> Result<(String, PathBuf), ServerError> {
        let server = self
            .mcp_servers()
            .0
            .into_iter()
            .find(|server| server.name == name)
            .ok_or_else(|| ServerError::InvalidParams(format!("no MCP server named {name:?}")))?;
        let url = server.url.ok_or_else(|| {
            ServerError::InvalidParams(format!(
                "{name} is a stdio server; only HTTP servers sign in"
            ))
        })?;
        let dir = server.auth_dir.ok_or_else(|| {
            ServerError::InvalidParams("no home folder (set RAMHARNESS_USER_HOME)".to_string())
        })?;
        Ok((url, dir))
    }

    /// Signs in to an HTTP MCP server for the client. The address to open
    /// arrives as an `mcp/authorize` notification; the request answers when
    /// the browser comes back to this machine's loopback redirect (so the
    /// browser must run where the server runs), or after five minutes.
    async fn mcp_login(
        &self,
        params: Option<Value>,
        notifier: &dyn Notifier,
    ) -> Result<Value, ServerError> {
        let params: crate::params::McpServerParams = decode(params)?;
        let (url, dir) = self.mcp_http(&params.name)?;
        let (sender, mut addresses) = tokio::sync::mpsc::unbounded_channel::<String>();
        let open = move |address: &str| {
            let _ = sender.send(address.to_string());
        };
        let login = ram_mcp::auth::login(&url, &dir, &open);
        tokio::pin!(login);
        let outcome = loop {
            tokio::select! {
                outcome = &mut login => break outcome,
                Some(address) = addresses.recv() => {
                    notifier
                        .notify(
                            "mcp/authorize",
                            json!({ "name": params.name, "url": address }),
                        )
                        .await?;
                }
            }
        };
        match outcome.map_err(ServerError::McpLogin)? {
            ram_mcp::auth::LoginOutcome::SignedIn(_) => {
                Ok(json!({ "name": params.name, "status": "signed_in" }))
            }
            ram_mcp::auth::LoginOutcome::NotNeeded => {
                Ok(json!({ "name": params.name, "status": "not_needed" }))
            }
        }
    }

    fn mcp_logout(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::McpServerParams = decode(params)?;
        let (url, dir) = self.mcp_http(&params.name)?;
        let signed_out = ram_mcp::auth::logout(&url, &dir)?;
        Ok(json!({ "name": params.name, "signed_out": signed_out }))
    }

    fn initialize(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: InitializeParams = decode(params)?;
        let welcome = match params.into_hello()? {
            None => Welcome {
                schema_version: CURRENT_SCHEMA_VERSION,
                capabilities: Capabilities::ENGINE,
            },
            Some(hello) => negotiate_handshake(&hello)
                .map_err(|err| ServerError::InvalidParams(err.to_string()))?,
        };
        Ok(json!({
            "protocol": PROTOCOL_NAME,
            "schema_version": welcome.schema_version,
            "capabilities": welcome.capabilities,
            "server": {
                "name": "ramharness",
                "version": env!("CARGO_PKG_VERSION"),
            },
        }))
    }

    fn version(&self) -> Value {
        json!({
            "name": "ramharness",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_NAME,
            "schema_version": CURRENT_SCHEMA_VERSION,
            "capabilities": Capabilities::ENGINE,
            "root": self.config.root,
        })
    }

    async fn session_list(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: ListParams = decode(params)?;
        let index = SessionIndex::open(&self.config.root).await?;
        let rows = index.list_recent(params.limit).await?;
        index.close().await;
        let sessions: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "session_id": row.session_id,
                    "agent_id": row.agent_id,
                    "status": row.status.as_str(),
                    "last_seq": row.last_seq,
                    "event_count": row.event_count,
                    "started_at_ms": row.started_at_ms,
                    "updated_at_ms": row.updated_at_ms,
                    "session_dir": row.session_dir,
                    "live": self.registry.contains(&row.session_id),
                })
            })
            .collect();
        Ok(json!({ "sessions": sessions }))
    }

    async fn session_start(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: StartParams = decode(params)?;
        let session_id = params
            .session_id
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        validate_session_id(&session_id)
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?;
        if self.registry.contains(&session_id) {
            return Err(ServerError::SessionExists(session_id));
        }
        if has_segments(&self.config.root.join(&session_id)) {
            return Err(ServerError::SessionExists(session_id));
        }
        let provider = self.provider_for(params.provider.as_deref(), &session_id, None)?;
        let agent_id = params
            .agent_id
            .unwrap_or_else(|| self.config.agent_id.clone());
        let handle = self.spawn_session(
            &session_id,
            &agent_id,
            provider,
            ram_core::SessionHistory::default(),
        )?;
        let session_dir = handle.session_dir().to_string_lossy().into_owned();
        self.registry.insert(handle);
        Ok(json!({
            "session_id": session_id,
            "session_dir": session_dir,
            "agent_id": agent_id,
            "provider": provider_name(&self.config, params.provider.as_deref()),
        }))
    }

    /// Resumes every session under the root that has scheduled jobs and is
    /// not open, so its jobs run (`serve` calls it as it starts). Returns
    /// the sessions resumed, and the reason for each that could not be.
    pub async fn resume_scheduled(&self) -> (Vec<String>, Vec<String>) {
        let mut resumed = Vec::new();
        let mut failed = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.config.root) else {
            return (resumed, failed);
        };
        let mut sessions: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| {
                ram_agent::schedule::Schedules::file_has_jobs(&entry.path().join(SCHEDULES_FILE))
                    && has_segments(&entry.path())
            })
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
        sessions.sort();
        for session_id in sessions {
            if self.registry.contains(&session_id) {
                continue;
            }
            match self
                .session_resume(Some(json!({ "session_id": session_id })))
                .await
            {
                Ok(_) => resumed.push(session_id),
                Err(err) => failed.push(format!("{session_id}: {err}")),
            }
        }
        (resumed, failed)
    }

    async fn session_resume(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::ResumeParams = decode(params)?;
        validate_session_id(&params.session_id)
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?;
        if self.registry.contains(&params.session_id) {
            return Err(ServerError::SessionExists(params.session_id));
        }
        let history = history_from_log(&self.config.root, &params.session_id)?;
        let session_dir = self.config.root.join(&params.session_id);
        if !session_dir.is_dir() || (history.is_empty() && !has_segments(&session_dir)) {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let messages = history.messages.len();
        let (turns, last_seq) = (history.turns, history.last_seq);
        // The mode the log last told the model of: the first turn notes a
        // difference from this server's mode.
        let logged = history
            .messages
            .iter()
            .rev()
            .filter(|message| message.note)
            .find_map(|message| ram_agent::mode::Mode::from_note(&message.text));
        let provider = self.provider_for(params.provider.as_deref(), &params.session_id, logged)?;
        let handle =
            self.spawn_session(&params.session_id, &self.config.agent_id, provider, history)?;
        // A resume may have repaired a crash. Report it before the handle moves
        // into the registry, so the caller learns what was interrupted without
        // reading the log.
        let recovery = handle.recovery();
        let recovery_json = recovery.to_json();
        let notice = recovery.was_unclean().then(|| {
            ram_core::crash_notice(
                recovery.interrupted_turns.len(),
                recovery.interrupted_tools.len(),
            )
        });
        self.registry.insert(handle);
        Ok(json!({
            "session_id": params.session_id,
            "session_dir": session_dir.to_string_lossy(),
            "agent_id": self.config.agent_id,
            "turns": turns,
            "messages": messages,
            "last_seq": last_seq,
            "recovery": recovery_json,
            "notice": notice,
        }))
    }

    /// `session/fork`: copies a session up to a turn into a new one, which
    /// the client then resumes. The original is not touched, and may be open
    /// or even running (ADR 0058).
    async fn session_fork(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::ForkParams = decode(params)?;
        validate_session_id(&params.session_id)
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?;
        if !has_segments(&self.config.root.join(&params.session_id)) {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let root = self.config.root.clone();
        let (source, before) = (params.session_id.clone(), params.before_seq);
        let target = Uuid::new_v4().to_string();
        let copy = target.clone();
        let events = tokio::task::spawn_blocking(move || {
            ram_events::segment::fork_session(root, &source, &copy, before)
        })
        .await
        .map_err(|err| ServerError::InvalidParams(err.to_string()))??;
        self.index_copy(&params.session_id, &target, events).await?;
        Ok(json!({
            "session_id": target,
            "forked_from": params.session_id,
            "events": events,
        }))
    }

    /// Lists a new copy of a session beside it: only a running session
    /// writes itself into the index.
    async fn index_copy(&self, source: &str, copy: &str, events: u64) -> Result<(), ServerError> {
        use ram_events::index::SessionRecord;
        use ram_events::index::SessionStatus;
        let index = SessionIndex::open(&self.config.root).await?;
        let agent = index
            .get(source)
            .await?
            .map_or(ram_events::DEFAULT_AGENT_ID.to_string(), |row| row.agent_id);
        let dir = self.config.root.join(copy);
        let mut record = SessionRecord::started(copy, agent, dir.to_string_lossy());
        record.event_count = events;
        record.last_seq = events.checked_sub(1);
        record.status = SessionStatus::Closed;
        index.upsert(&record).await?;
        index.close().await;
        Ok(())
    }

    /// `session/title`: asks a model for a short name for the chat. `title`
    /// is `null` when it gave none.
    async fn session_title(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::TitleParams = decode(params)?;
        let (root, id) = (self.config.root.clone(), params.session_id.clone());
        let history = tokio::task::spawn_blocking(move || ram_core::history_from_log(root, &id))
            .await
            .map_err(|err| ServerError::InvalidParams(err.to_string()))??;
        if history.is_empty() {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let client = ProviderSpec::parse_route(&params.model)?
            .client_with_fallbacks(&self.config.routing.fallbacks)?;
        let title = crate::title::name(client, &history.messages).await;
        Ok(json!({"session_id": params.session_id, "title": title}))
    }

    /// Runs `UserPromptExpansion` hooks on an expanded command: a block
    /// refuses the prompt, and added context goes after the expanded text,
    /// in the logged prompt.
    async fn prompt_expansion_hooks(
        &self,
        expansion: ram_agent::commands::Expansion,
        workspace: &Path,
        home: Option<&std::path::Path>,
    ) -> Result<String, ServerError> {
        use ram_agent::hooks::HookEvent;
        let trusted = self.config.trust == ram_policy::ProjectTrust::Trusted;
        let (hooks, _) = ram_agent::hooks::Hooks::discover(workspace, home, trusted);
        if !hooks.has(HookEvent::UserPromptExpansion, Some(&expansion.name)) {
            return Ok(expansion.prompt);
        }
        let outcome = hooks
            .run(
                HookEvent::UserPromptExpansion,
                Some(&expansion.name),
                json!({
                    "expansion_type": "slash_command",
                    "command_name": expansion.name,
                    "command_args": expansion.args,
                    "command_source": expansion.source,
                    "prompt": expansion.prompt,
                }),
            )
            .await;
        if let Some(reason) = outcome.blocked {
            return Err(ServerError::InvalidParams(format!(
                "a UserPromptExpansion hook blocked /{}: {reason}",
                expansion.name
            )));
        }
        let mut prompt = expansion.prompt;
        for context in outcome.context {
            prompt.push_str(&format!("\n\n[UserPromptExpansion hook] {context}"));
        }
        Ok(prompt)
    }

    async fn session_prompt(
        &self,
        params: Option<Value>,
        notifier: &dyn Notifier,
    ) -> Result<Value, ServerError> {
        let params: PromptParams = decode(params)?;
        if params.prompt.trim().is_empty() {
            return Err(ServerError::InvalidParams(
                "prompt must not be empty".to_string(),
            ));
        }
        crate::params::check_prompt_images(&params.images).map_err(ServerError::InvalidParams)?;
        let handle = self
            .registry
            .get(&params.session_id)
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        // A site the user names needs no second yes.
        let pages = self
            .pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .cloned();
        if let Some(pages) = pages {
            pages.name_sites_in(&params.prompt);
        }
        // `/name args` runs a custom command: its template is the prompt.
        let home = crate::provider::user_home();
        let workspace = self.workspace_for(&params.session_id);
        let (prompt, typed) =
            match ram_agent::commands::Commands::discover(&workspace, home.as_deref())
                .expansion(&params.prompt)
                .or_else(|| {
                    params.prompt.trim_start().starts_with('/').then(|| {
                        ram_agent::skills::Skills::discover(&workspace, home.as_deref())
                            .expansion(&params.prompt)
                    })?
                }) {
                Some(expansion) => {
                    let shell = expansion.shell.clone();
                    let (name, source) = (expansion.name.clone(), expansion.source);
                    // A workspace's commands run shell only in a trusted
                    // workspace; the user's own and plugins' always may.
                    let may_run = !expansion.from_workspace
                        || self.config.trust == ram_policy::ProjectTrust::Trusted;
                    let mut prompt = self
                        .prompt_expansion_hooks(expansion, &workspace, home.as_deref())
                        .await?;
                    if !shell.is_empty() && !may_run {
                        prompt.push_str(
                            "\n\n[The !`...` shell commands of this command were not run: \
                             the workspace is not trusted.]",
                        );
                    } else if !shell.is_empty() {
                        let queue = self
                            .prompt_shells
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .get(&params.session_id)
                            .cloned();
                        if let Some(queue) = queue {
                            queue.push(ram_agent::prompt_shell::Job {
                                prompt: prompt.clone(),
                                commands: shell,
                                command_name: name,
                                command_source: source.to_string(),
                            });
                        }
                    }
                    (prompt, Some(params.prompt))
                }
                None => (params.prompt, None),
            };
        let mut stream = handle.subscribe_from_current();
        let turn_id = handle.submit_typed(prompt, typed, params.images).await?;

        loop {
            let event = stream.next().await.map_err(|err| match err {
                CoreError::SessionClosed(_) => {
                    ServerError::SessionClosed(params.session_id.clone())
                }
                other => ServerError::Core(other),
            })?;
            if event.payload.get("turn_id").and_then(Value::as_str) != Some(turn_id.as_str()) {
                continue;
            }
            let event_payload = json!({
                "session_id": params.session_id,
                "event": event_json(&event),
            });
            notifier.notify("event", event_payload.clone()).await?;
            self.broadcaster.broadcast_except(
                &params.session_id,
                "event",
                event_payload,
                notifier.client_id(),
            );
            let status = match event.kind.as_str() {
                kinds::TURN_COMPLETED => "completed",
                kinds::TURN_FAILED => "failed",
                kinds::TURN_CANCELLED => "cancelled",
                _ => continue,
            };
            return Ok(json!({
                "session_id": params.session_id,
                "turn_id": turn_id,
                "status": status,
                "message": event.payload.get("message").cloned().unwrap_or(Value::Null),
                "reason": event.payload.get("reason").cloned().unwrap_or(Value::Null),
                "error": event.payload.get("error").cloned().unwrap_or(Value::Null),
                "usage": event.payload.get("usage").cloned().unwrap_or_else(|| json!({})),
            }));
        }
    }

    async fn session_cancel(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: SessionParams = decode(params)?;
        let handle = self
            .registry
            .get(&params.session_id)
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        handle.cancel().await?;
        Ok(json!({ "session_id": params.session_id, "cancelled": true }))
    }

    /// Restores the workspace to a checkpoint. An open session does it
    /// through its actor, between turns, and records the notice there; a
    /// closed one is rewound as the `rewind` command does.
    async fn session_rewind(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::RewindParams = decode(params)?;
        let root = self.config.root.clone();
        let workspace = self.config.workspace.clone();
        let session_id = params.session_id.clone();
        let (checkpoint, apply) = (params.checkpoint, params.apply);
        let report = match self.registry.get(&params.session_id) {
            Some(handle) => {
                let slot = Arc::new(std::sync::Mutex::new(None));
                let out = slot.clone();
                let work: ram_core::IdleWork = Box::new(move || {
                    let report =
                        crate::rewind::restore(&root, &workspace, &session_id, checkpoint, apply)?;
                    let notice = report.applied.then(|| crate::rewind::notice(&report));
                    *out.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(report);
                    Ok(notice)
                });
                handle.when_idle(work).await?;
                slot.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                    .ok_or_else(|| {
                        ServerError::InvalidParams("the rewind did not run".to_string())
                    })?
            }
            None => tokio::task::spawn_blocking(move || {
                crate::rewind::rewind(&root, &workspace, &session_id, checkpoint, apply)
            })
            .await
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?
            .map_err(ServerError::InvalidParams)?,
        };
        Ok(json!({
            "session_id": params.session_id,
            "checkpoint_id": report.checkpoint_id,
            "plan": report.plan,
            "warnings": report.warnings,
            "noop": report.noop,
            "applied": report.applied,
        }))
    }

    async fn session_end(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: SessionParams = decode(params)?;
        let handle = self
            .registry
            .remove(&params.session_id)
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        self.lock_modes().remove(&params.session_id);
        self.models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        self.samplings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        self.prompt_shells
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        self.pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        self.schedules
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        self.session_dirs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.session_id);
        handle.shutdown().await?;
        Ok(json!({ "session_id": params.session_id, "ended": true }))
    }

    fn lock_modes(
        &self,
    ) -> std::sync::MutexGuard<
        '_,
        std::collections::HashMap<String, Arc<ram_agent::mode::ModeSwitch>>,
    > {
        self.modes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads or changes a session's plan and permission mode. The change
    /// applies from the next turn, which tells the model in a logged note.
    /// A client may not give a session more permissions than the server
    /// was started with.
    /// `session/model`: the session answers with `model` (`provider:model`)
    /// from its next turn, unless a `PreModelSwitch` hook refuses.
    async fn session_model(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::ModelParams = decode(params)?;
        if !self.registry.contains(&params.session_id) {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let switch = self
            .models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .cloned()
            .ok_or_else(|| {
                ServerError::InvalidParams(format!(
                    "session {} cannot change its model",
                    params.session_id
                ))
            })?;
        let client = ProviderSpec::parse_route(&params.model)?
            .client_with_fallbacks(&self.config.routing.fallbacks)?;
        let from = switch.current();
        let to = switch
            .switch(client, &params.model, params.confirm)
            .await
            .map_err(ServerError::InvalidParams)?;
        switch.describe(params.vision, params.context_window);
        let result = json!({"session_id": params.session_id, "from_model": from, "model": to});
        self.broadcaster
            .broadcast(&params.session_id, "session/model", result.clone());
        Ok(result)
    }

    /// `session/settings`: the session's model settings, from its next
    /// model call. A setting the model refuses is dropped for
    /// that model and named in `model.call`'s `settings.ignored`.
    fn session_settings(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::SettingsParams = decode(params)?;
        let shared = self
            .samplings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .cloned()
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        let sampling = ram_agent::sampling::Sampling::parse(&params.settings)
            .map_err(ServerError::InvalidParams)?;
        let changed = shared.get() != sampling;
        let mut result = sampling.json();
        result.insert("session_id".to_string(), json!(params.session_id));
        let result = Value::Object(result);
        shared.set(sampling);
        if changed {
            self.broadcaster
                .broadcast(&params.session_id, "session/settings", result.clone());
        }
        Ok(result)
    }

    /// `session/add_dir`: adds a folder to a session from its next turn
    /// (`/add-dir`). The file tools may use it, sandboxed commands may
    /// write it, and the workspace's protections apply inside it. A drive
    /// or filesystem root, and the server's own session folder, are refused.
    fn session_add_dir(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::AddDirParams = decode(params)?;
        if !self.registry.contains(&params.session_id) {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let dirs = self
            .session_dirs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .cloned()
            .ok_or_else(|| {
                ServerError::InvalidParams(format!(
                    "session {} cannot add folders",
                    params.session_id
                ))
            })?;
        let raw = std::path::Path::new(params.directory.trim());
        let path = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.config.workspace.join(raw)
        };
        let canonical = dunce::canonicalize(&path)
            .map_err(|err| ServerError::InvalidParams(format!("{}: {err}", path.display())))?;
        if canonical.parent().is_none() {
            return Err(ServerError::InvalidParams(format!(
                "{} is a filesystem root; add a folder inside it",
                canonical.display()
            )));
        }
        let state =
            dunce::canonicalize(&self.config.root).unwrap_or_else(|_| self.config.root.clone());
        if canonical.starts_with(&state) || state.starts_with(&canonical) {
            return Err(ServerError::InvalidParams(format!(
                "{} holds ramharness's session logs and cannot be added",
                canonical.display()
            )));
        }
        let workspace = dunce::canonicalize(&self.config.workspace)
            .unwrap_or_else(|_| self.config.workspace.clone());
        if canonical.starts_with(&workspace) {
            return Err(ServerError::InvalidParams(format!(
                "{} is already in the workspace",
                canonical.display()
            )));
        }
        let (directory, added) = dirs.add(&canonical).map_err(ServerError::InvalidParams)?;
        let result = json!({
            "session_id": params.session_id,
            "directory": directory,
            "added": added,
            "directories": dirs.dirs(),
        });
        if added {
            self.broadcaster
                .broadcast(&params.session_id, "session/add_dir", result.clone());
        }
        Ok(result)
    }

    async fn session_mode(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::ModeParams = decode(params)?;
        if !self.registry.contains(&params.session_id) {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let switch = self
            .lock_modes()
            .get(&params.session_id)
            .cloned()
            .ok_or_else(|| {
                ServerError::InvalidParams(format!(
                    "session {} has no switchable mode",
                    params.session_id
                ))
            })?;
        let mut mode = switch.mode();
        if let Some(plan) = params.plan {
            mode.plan = plan;
        }
        if let Some(name) = params.permission_mode.as_deref() {
            mode.permission = match name {
                "sandbox-only" | "none" => None,
                other => Some(ram_policy::PermissionMode::parse(other).ok_or_else(|| {
                    ServerError::InvalidParams(format!(
                        "unknown permission_mode {other:?}: use read-only, workspace-write, \
                         danger-full-access or sandbox-only"
                    ))
                })?),
            };
        }
        if !self.config.any_permission_mode && !mode.within(self.config.permission_mode) {
            return Err(ServerError::InvalidParams(format!(
                "this server runs sessions with at most {}; a client cannot raise it",
                self.config
                    .permission_mode
                    .map_or("sandbox-only", ram_policy::PermissionMode::as_str)
            )));
        }
        let changed = mode != switch.mode();
        // The switch tells the session's clients (see `provider_for`).
        switch.set(mode).map_err(ServerError::InvalidParams)?;
        Ok(mode_json(&params.session_id, mode, changed))
    }

    async fn session_events(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: EventsParams = decode(params)?;
        let since = params.since.unwrap_or(0);
        let session_dir = self.config.root.join(&params.session_id);
        let (events, last_seq) = if session_dir.is_dir() {
            let replay = replay_session(&session_dir, true)?;
            let last_seq = replay.events.last().map(|event| event.seq);
            let events: Vec<Value> = replay
                .events
                .iter()
                .filter(|event| event.seq >= since)
                .map(event_json)
                .collect();
            (events, last_seq)
        } else if let Some(handle) = self.registry.get(&params.session_id) {
            let events = handle.events_since(since)?;
            let last_seq = events.last().map(|event| event.seq);
            (
                events.iter().map(|event| event_json(event)).collect(),
                last_seq,
            )
        } else {
            return Err(ServerError::SessionNotFound(params.session_id));
        };
        Ok(json!({
            "session_id": params.session_id,
            "events": events,
            "last_seq": last_seq,
        }))
    }

    /// `session/steer`: words for the running turn, read before its next
    /// step (ADR 0049). Refused when no turn runs: send a prompt instead.
    fn session_steer(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::SteerParams = decode(params)?;
        if params.message.trim().is_empty() {
            return Err(ServerError::InvalidParams(
                "message must not be empty".to_string(),
            ));
        }
        let steering = self
            .steerings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .cloned()
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        if !steering.push(&params.message) {
            return Err(ServerError::InvalidParams(format!(
                "no turn is running in session {}: send it with session/prompt",
                params.session_id
            )));
        }
        Ok(json!({ "session_id": params.session_id, "queued": true }))
    }

    /// `session/jobs`: what the session has running in the background. With
    /// `stop`, that job is stopped first, and the model hears that the user
    /// did it.
    fn session_jobs(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::JobsParams = decode(params)?;
        let jobs = self
            .jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.session_id)
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| ServerError::SessionNotFound(params.session_id.clone()))?;
        if let Some(id) = &params.stop {
            jobs.stop_for_user(id);
        }
        Ok(json!({ "session_id": params.session_id, "jobs": jobs.shown() }))
    }

    /// `team/list`: the session's agent team, if it has one (ADR 0046).
    fn team_list(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: SessionParams = decode(params)?;
        Ok(match self.teams.get(&params.session_id) {
            Some(team) => team.roster(),
            None => json!({ "team": null, "members": [] }),
        })
    }

    /// `team/message`: the user writes to one teammate directly.
    fn team_message(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: crate::params::TeamMessageParams = decode(params)?;
        let team = self.teams.get(&params.session_id).ok_or_else(|| {
            ServerError::InvalidParams(format!("session {} has no team", params.session_id))
        })?;
        let sent = team
            .deliver("user", &params.to, &params.message)
            .map_err(ServerError::InvalidParams)?;
        Ok(json!({ "sent": sent }))
    }

    fn ping(&self, _params: Option<Value>) -> Result<Value, ServerError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Ok(json!({
            "pong": true,
            "protocol": PROTOCOL_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "timestamp_ms": now_ms,
        }))
    }

    fn auth(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let token = params
            .as_ref()
            .and_then(|p| p.get("token").or_else(|| p.get("auth_token")))
            .and_then(Value::as_str);
        self.validate_auth(token)?;
        Ok(json!({ "authenticated": true }))
    }

    async fn session_attach(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: AttachParams = decode(params)?;
        validate_session_id(&params.session_id)
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?;
        let session_dir = self.config.root.join(&params.session_id);
        if !self.registry.contains(&params.session_id) && !session_dir.is_dir() {
            return Err(ServerError::SessionNotFound(params.session_id));
        }
        let client_id = params
            .client_id
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        Ok(json!({
            "session_id": params.session_id,
            "client_id": client_id,
            "attached": true,
        }))
    }

    async fn approval_request(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: ApprovalRequestParams = decode(params)?;
        let timeout = params
            .timeout_secs
            .map(std::time::Duration::from_secs)
            .unwrap_or(ram_policy::DEFAULT_APPROVAL_TIMEOUT);
        let request = ram_policy::ApprovalRequest::new(
            Uuid::new_v4().to_string(),
            params.tool,
            params.summary,
            params.arguments,
            timeout,
        );
        let approval_id = request.id;
        self.approvals
            .register(request.clone())
            .map_err(|err| ServerError::InvalidParams(err.to_string()))?;

        self.broadcaster.broadcast(
            &params.session_id,
            "approval/request",
            json!({
                "session_id": params.session_id,
                "approval_id": approval_id.get(),
                "tool": request.tool,
                "summary": request.summary,
                "arguments": request.arguments,
                "timeout_secs": timeout.as_secs(),
            }),
        );

        Ok(json!({
            "session_id": params.session_id,
            "approval_id": approval_id.get(),
            "status": "pending",
        }))
    }

    async fn approval_resolve(&self, params: Option<Value>) -> Result<Value, ServerError> {
        let params: ApprovalResolveParams = decode(params)?;
        let id = ram_policy::ApprovalId::from_u64(params.approval_id);
        let decision = match params.decision.as_str() {
            "approve" => ram_policy::ApprovalDecision::Approve {
                arguments: params.arguments,
            },
            "deny" => ram_policy::ApprovalDecision::Deny {
                reason: params.reason,
            },
            other => {
                return Err(ServerError::InvalidParams(format!(
                    "decision must be 'approve' or 'deny', found {other:?}"
                )));
            }
        };

        match self.approvals.resolve(id, "client", decision) {
            Ok(outcome) => {
                let outcome_json = match &outcome {
                    ram_policy::ApprovalOutcome::Approved {
                        arguments,
                        edited,
                        client,
                    } => json!({
                        "status": "approved",
                        "arguments": arguments,
                        "edited": edited,
                        "client": client,
                    }),
                    ram_policy::ApprovalOutcome::Denied { reason, client } => json!({
                        "status": "denied",
                        "reason": reason,
                        "client": client,
                    }),
                    ram_policy::ApprovalOutcome::TimedOut => json!({ "status": "timed_out" }),
                    ram_policy::ApprovalOutcome::Cancelled => json!({ "status": "cancelled" }),
                };

                self.broadcaster.broadcast(
                    "", // Global or all sessions
                    "approval/resolved",
                    json!({
                        "approval_id": params.approval_id,
                        "outcome": outcome_json,
                    }),
                );

                Ok(json!({
                    "approval_id": params.approval_id,
                    "resolved": true,
                    "outcome": outcome_json,
                }))
            }
            Err(ram_policy::ApprovalError::AlreadyResolved { id: _, outcome }) => {
                Err(ServerError::AlreadyResolved(format!(
                    "approval {} is already resolved ({:?})",
                    params.approval_id, outcome
                )))
            }
            Err(err) => Err(ServerError::InvalidParams(err.to_string())),
        }
    }

    /// The mode a new session starts in: `--permission-mode` or `--plan` when
    /// given, otherwise the settings files' `permissions.defaultMode`
    /// (ADR 0050), otherwise no mode.
    fn starting_mode(&self) -> (Option<ram_policy::PermissionMode>, bool) {
        if self.config.permission_mode.is_some() || self.config.plan {
            return (self.config.permission_mode, self.config.plan);
        }
        let (mode, notes) = crate::provider::settings_default_mode(
            &self.config.workspace,
            crate::provider::user_home().as_deref(),
            self.config.trust == ram_policy::ProjectTrust::Trusted,
        );
        for note in notes {
            ram_events::notice!("permissions: {note}");
        }
        match mode {
            Some(ram_policy::settings::DefaultMode::Permission(mode)) => (Some(mode), false),
            Some(ram_policy::settings::DefaultMode::Plan) => (None, true),
            None => (None, false),
        }
    }

    /// Where a session works now: a worktree it entered, or the workspace.
    fn workspace_for(&self, session_id: &str) -> PathBuf {
        self.places
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session_id)
            .map_or_else(|| self.config.workspace.clone(), |place| place.workspace())
    }

    fn provider_for(
        &self,
        name: Option<&str>,
        session_id: &str,
        logged_mode: Option<ram_agent::mode::Mode>,
    ) -> Result<Arc<dyn TurnProvider>, ServerError> {
        let switch = Arc::new(ram_agent::mode::ModeSwitch::default());
        // An approved plan and a hook change the mode too, not only clients.
        {
            let (broadcaster, session) = (self.broadcaster.clone(), session_id.to_string());
            switch.on_change(move |mode| {
                broadcaster.broadcast(&session, "session/mode", mode_json(&session, mode, true));
            });
        }
        let steering = Arc::new(ram_agent::steer::Steering::default());
        self.steerings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), steering.clone());
        let jobs = Arc::new(ram_agent::jobs::Jobs::default());
        self.jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), Arc::downgrade(&jobs));
        let models = Arc::new(ram_agent::model_switch::ModelSwitch::default());
        let sampling = Arc::new(ram_agent::sampling::SharedSampling::new(
            self.config.sampling.clone(),
        ));
        let prompt_shell = Arc::new(ram_agent::prompt_shell::PromptShell::default());
        let pages = crate::web::FoundPages::default();
        let schedules = Arc::new(ram_agent::schedule::Schedules::persisted(
            self.config.root.join(session_id).join(SCHEDULES_FILE),
        ));
        let session_dirs = Arc::new(ram_agent::added_dirs::AddedDirs::persisted(
            self.config.root.join(session_id).join(ADDED_DIRS_FILE),
        ));
        let spec = match name {
            Some(name) if name != self.config.provider.name() => {
                ProviderSpec::parse(name, self.config.model.as_deref())?
            }
            None if self.config.no_model => {
                return Err(ServerError::ProviderUnavailable {
                    provider: "none".to_string(),
                    reason: "no model is set up: save a key with `ramharness keys add`, or name a \
                             provider"
                        .to_string(),
                });
            }
            _ => self.config.provider.clone(),
        };
        let (permission_mode, plan) = self.starting_mode();
        let options = AgentOptions {
            profile: self.config.profile.clone(),
            context_window: self.config.context_window,
            checkpoint_root: self
                .config
                .checkpoints
                .then(|| self.config.root.join("checkpoints")),
            sandbox_root: Some(self.config.root.join("sandbox")),
            permission_mode,
            trust: self.config.trust,
            routing: self.config.routing.clone(),
            variant: self.config.variant.clone(),
            allow_network: self.config.allow_network,
            no_project: self.config.no_project,
            computer_use: self.config.computer_use,
            steering: Some(steering),
            jobs: Some(jobs),
            managed_policy: self.config.managed_policy.clone(),
            added_dirs: self.config.added_dirs.clone(),
            session_dirs: Some(session_dirs.clone()),
            vision: self.config.vision,
            sight: self.config.sight.clone(),
            plan,
            overrides: self.config.overrides.clone(),
            subagents: Some(crate::provider::SubagentHome {
                root: self.config.root.clone(),
                parent: session_id.to_string(),
            }),
            is_subagent: false,
            subagent_type: None,
            team: None,
            place: None,
            teams: Some(self.teams.clone()),
            monitors: self.config.monitors,
            mode: Some(switch.clone()),
            logged_mode,
            schedules: Some(schedules.clone()),
            model_switch: Some(models.clone()),
            sampling: sampling.clone(),
            prompt_shell: Some(prompt_shell.clone()),
            pages: pages.clone(),
            approver: match &self.config.approver {
                Some(handle) => Some(handle.0.clone()),
                None if self.config.client_approvals => {
                    Some(Arc::new(crate::approver::ClientApprover {
                        approvals: self.approvals.clone(),
                        broadcaster: self.broadcaster.clone(),
                        session_id: session_id.to_string(),
                    }) as Arc<dyn ram_agent::Approver>)
                }
                None => None,
            },
        };
        // The session may move into a worktree and back (ADR 0047): its
        // agent is rebuilt for the new folder, in the mode it has then.
        let trusted = self.config.trust == ram_policy::ProjectTrust::Trusted;
        let (place_hooks, _) = ram_agent::hooks::Hooks::discover(
            &self.config.workspace,
            crate::provider::user_home().as_deref(),
            trusted,
        );
        let place = Arc::new(crate::session_worktree::Place::new(
            self.config.workspace.clone(),
            self.config.root.join("worktrees"),
            self.config
                .root
                .join(session_id)
                .join(crate::session_worktree::WORKTREE_FILE),
            place_hooks,
        ));
        let mut options = options;
        options.place = Some(place.clone());
        let first = spec.build_for(&place.workspace(), &options)?;
        let rebuild: crate::session_worktree::Rebuild = {
            let spec = spec.clone();
            let options = options.clone();
            let switch = switch.clone();
            Arc::new(move |workspace: &Path| {
                let mut options = options.clone();
                let mode = switch.mode();
                options.plan = mode.plan;
                options.permission_mode = mode.permission;
                options.logged_mode = Some(mode);
                spec.build_for(workspace, &options)
                    .map_err(|err| err.to_string())
            })
        };
        let provider: Arc<dyn TurnProvider> = Arc::new(crate::session_worktree::Relocating::new(
            first,
            place.clone(),
            rebuild,
        ));
        self.places
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), place);
        self.lock_modes().insert(session_id.to_string(), switch);
        self.samplings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), sampling);
        self.models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), models);
        self.prompt_shells
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), prompt_shell);
        self.pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), pages);
        self.schedules
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), schedules);
        self.session_dirs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id.to_string(), session_dirs);
        Ok(provider)
    }

    fn spawn_session(
        &self,
        session_id: &str,
        agent_id: &str,
        provider: Arc<dyn TurnProvider>,
        history: ram_core::SessionHistory,
    ) -> Result<Arc<SessionHandle>, ServerError> {
        let mut config = SessionConfig::new(&self.config.root, provider)
            .with_session_id(session_id)
            .with_agent_id(agent_id)
            .with_log_history(history);
        if let Ok(generation) = crate::seams::compile_session_generation(
            &self.seams,
            &self.config.profile,
            self.config.provider.name(),
            &self.policy_seam_name,
            &self.sandbox_seam_name,
        ) {
            config = config.with_generation_id(generation.id_hex());
        }
        if let Some(managed) = &self.config.managed_policy {
            config = config.with_policy_loaded_event(managed.to_event_payload());
        }
        match SessionActor::spawn(config) {
            Ok(handle) => {
                let handle = Arc::new(handle);
                let schedules = self
                    .schedules
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(session_id)
                    .cloned();
                if let Some(schedules) = schedules {
                    crate::schedule::start(
                        session_id.to_string(),
                        Arc::downgrade(&handle),
                        schedules,
                        self.broadcaster.clone(),
                    );
                }
                Ok(handle)
            }
            Err(CoreError::SessionAlreadyOpen(id)) => Err(ServerError::SessionExists(id)),
            Err(err) => Err(ServerError::Core(err)),
        }
    }
}

fn provider_name(config: &ServerConfig, requested: Option<&str>) -> String {
    requested
        .map(str::to_string)
        .unwrap_or_else(|| config.provider.name().to_string())
}

pub(crate) fn event_json(event: &EventEnvelope) -> Value {
    json!({
        "seq": event.seq,
        "kind": event.kind,
        "recorded_at_ms": event.recorded_at_ms,
        "payload": event.payload,
    })
}

/// Whether a session directory already holds durable segments.
/// A session's scheduled jobs, beside its log (ADR 0040).
pub const SCHEDULES_FILE: &str = "schedules.json";
/// Where a session keeps the folders added with `session/add_dir`.
pub const ADDED_DIRS_FILE: &str = "added_dirs.json";

fn has_segments(session_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(session_dir) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // Must match `ram_events::segment`: `seg-000001.raml` and its
        // compressed form. A start on a session that already has a log would
        // silently resume it instead of rejecting the duplicate.
        name.starts_with("seg-") && (name.ends_with(".raml") || name.ends_with(".raml.zst"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture {
        notifications: Mutex<Vec<(String, Value)>>,
    }

    impl Notifier for Capture {
        fn send(&self, value: Value) -> NotifyFuture<'_> {
            let method = value["method"].as_str().unwrap_or("").to_string();
            self.notifications
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((method, value));
            Box::pin(async { Ok(()) })
        }
    }

    fn server() -> (tempfile::TempDir, Server) {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = ServerConfig::new(temp.path().join("root"), temp.path());
        let server = Server::new(config).expect("server");
        (temp, server)
    }

    async fn start(server: &Server, id: &str) -> Value {
        server
            .handle(
                "session/start",
                Some(json!({"session_id": id})),
                &NullNotifier,
            )
            .await
            .expect("start")
    }

    #[tokio::test]
    async fn initialize_reports_the_protocol_and_capabilities() {
        let (_temp, server) = server();
        let result = server
            .handle("initialize", None, &NullNotifier)
            .await
            .expect("initialize");
        assert_eq!(result["protocol"], PROTOCOL_NAME);
        assert_eq!(result["schema_version"]["major"], 1);
        assert_eq!(result["capabilities"]["event_streaming"], true);
        assert_eq!(result["server"]["name"], "ramharness");
    }

    #[tokio::test]
    async fn initialize_rejects_an_incompatible_major_version() {
        let (_temp, server) = server();
        let err = server
            .handle(
                "initialize",
                Some(json!({"schema_version": {"major": 2, "minor": 0}})),
                &NullNotifier,
            )
            .await
            .expect_err("major mismatch");
        assert_eq!(err.kind(), "invalid_params");
    }

    #[tokio::test]
    async fn an_unknown_method_is_method_not_found() {
        let (_temp, server) = server();
        let err = server
            .handle("session/teleport", None, &NullNotifier)
            .await
            .expect_err("unknown method");
        assert_eq!(err.code(), ram_protocol::error_codes::METHOD_NOT_FOUND);
        assert_eq!(err.kind(), "method_not_found");
    }

    #[tokio::test]
    async fn a_prompt_streams_events_and_returns_the_terminal_summary() {
        let (_temp, server) = server();
        start(&server, "streamed").await;
        let capture = Capture::default();
        let result = server
            .handle(
                "session/prompt",
                Some(json!({"session_id": "streamed", "prompt": "hello"})),
                &capture,
            )
            .await
            .expect("prompt");
        assert_eq!(result["status"], "completed");
        assert_eq!(result["message"], "echo: hello");

        let notifications = capture
            .notifications
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(!notifications.is_empty());
        assert!(notifications.iter().all(|(method, _)| method == "event"));
        let kinds: Vec<String> = notifications
            .iter()
            .map(|(_, params)| {
                params["params"]["event"]["kind"]
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        assert!(kinds.contains(&kinds::TURN_STARTED.to_string()));
        assert!(kinds.contains(&kinds::ITEM_DELTA.to_string()));
        assert_eq!(
            kinds.last().map(String::as_str),
            Some(kinds::TURN_COMPLETED)
        );
    }

    #[tokio::test]
    async fn prompting_an_unknown_session_is_session_not_found() {
        let (_temp, server) = server();
        let err = server
            .handle(
                "session/prompt",
                Some(json!({"session_id": "absent", "prompt": "hi"})),
                &NullNotifier,
            )
            .await
            .expect_err("unknown session");
        assert_eq!(err.kind(), "session_not_found");
    }

    #[tokio::test]
    async fn starting_an_existing_session_is_rejected() {
        let (_temp, server) = server();
        start(&server, "twice").await;
        let err = server
            .handle(
                "session/start",
                Some(json!({"session_id": "twice"})),
                &NullNotifier,
            )
            .await
            .expect_err("duplicate start");
        assert_eq!(err.kind(), "session_exists");
    }

    #[tokio::test]
    async fn starting_a_session_with_a_durable_log_is_rejected() {
        let (temp, server) = server();
        let root = temp.path().join("root");
        let (mut log, _) =
            ram_events::segment::SessionLog::open(&root, "on-disk", "agent").expect("open log");
        log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
            .expect("session started");
        log.sync().expect("sync");
        drop(log);

        let err = server
            .handle(
                "session/start",
                Some(json!({"session_id": "on-disk"})),
                &NullNotifier,
            )
            .await
            .expect_err("durable session must not start again");
        assert_eq!(err.kind(), "session_exists");
    }

    #[tokio::test]
    async fn resuming_a_crashed_session_reports_recovery_and_a_notice() {
        let (temp, server) = server();
        let root = temp.path().join("root");
        let (mut log, _) =
            ram_events::segment::SessionLog::open(&root, "crashed", "agent").expect("open log");
        log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
            .expect("session started");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t1", "turn_index": 1, "prompt": "half done"}),
        )
        .expect("turn started");
        log.append(
            kinds::TOOL_STARTED,
            json!({"call_id": "c1", "tool": "bash"}),
        )
        .expect("tool started");
        log.sync().expect("sync");
        drop(log);

        let resumed = server
            .handle(
                "session/resume",
                Some(json!({"session_id": "crashed"})),
                &NullNotifier,
            )
            .await
            .expect("resume");
        assert_eq!(resumed["recovery"]["unclean"], json!(true));
        assert_eq!(
            resumed["recovery"]["interrupted_turns"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            resumed["recovery"]["interrupted_tools"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        let notice = resumed["notice"].as_str().expect("notice");
        assert!(notice.contains("nothing was re-run"));

        let events = server
            .handle(
                "session/events",
                Some(json!({"session_id": "crashed", "since": 0})),
                &NullNotifier,
            )
            .await
            .expect("events");
        let seen: Vec<&str> = events["events"]
            .as_array()
            .expect("array")
            .iter()
            .filter_map(|event| event["kind"].as_str())
            .collect();
        assert!(seen.contains(&kinds::TURN_INTERRUPTED));
        assert!(seen.contains(&kinds::TOOL_INTERRUPTED));
        assert!(seen.contains(&kinds::LOG_RECOVERED));
        assert!(seen.contains(&kinds::SYSTEM_NOTICE));
    }

    #[tokio::test]
    async fn resume_after_end_replays_the_conversation() {
        let (_temp, server) = server();
        start(&server, "resumable").await;
        server
            .handle(
                "session/prompt",
                Some(json!({"session_id": "resumable", "prompt": "first"})),
                &NullNotifier,
            )
            .await
            .expect("first prompt");
        server
            .handle(
                "session/end",
                Some(json!({"session_id": "resumable"})),
                &NullNotifier,
            )
            .await
            .expect("end");

        let resumed = server
            .handle(
                "session/resume",
                Some(json!({"session_id": "resumable"})),
                &NullNotifier,
            )
            .await
            .expect("resume");
        assert_eq!(resumed["turns"], 1);
        assert_eq!(resumed["messages"], 2);

        let events = server
            .handle(
                "session/events",
                Some(json!({"session_id": "resumable", "since": 0})),
                &NullNotifier,
            )
            .await
            .expect("events");
        let resumed = events["events"]
            .as_array()
            .expect("array")
            .iter()
            .any(|event| event["kind"] == kinds::SESSION_RESUMED);
        assert!(resumed);
    }

    #[tokio::test]
    async fn list_reports_the_sessions_the_actor_indexed() {
        let (_temp, server) = server();
        start(&server, "listed").await;
        server
            .handle(
                "session/prompt",
                Some(json!({"session_id": "listed", "prompt": "index"})),
                &NullNotifier,
            )
            .await
            .expect("prompt");
        let result = server
            .handle("session/list", None, &NullNotifier)
            .await
            .expect("list");
        let sessions = result["sessions"].as_array().expect("sessions");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["session_id"], "listed");
        assert_eq!(sessions[0]["live"], true);
    }

    #[tokio::test]
    async fn doctor_reports_the_provider_and_paths() {
        let (_temp, server) = server();
        let result = server
            .handle("doctor", None, &NullNotifier)
            .await
            .expect("doctor");
        assert_eq!(result["provider"]["name"], "echo");
        assert_eq!(result["paths"]["root_writable"], true);
        assert_eq!(result["live_sessions"], 0);
    }

    #[tokio::test]
    async fn shutdown_ends_every_live_session() {
        let (_temp, server) = server();
        start(&server, "a").await;
        start(&server, "b").await;
        assert_eq!(server.live_sessions().len(), 2);
        server.shutdown().await;
        assert!(server.live_sessions().is_empty());
        for id in ["a", "b"] {
            let err = server
                .handle(
                    "session/prompt",
                    Some(json!({"session_id": id, "prompt": "after"})),
                    &NullNotifier,
                )
                .await
                .expect_err("closed session");
            assert_eq!(err.kind(), "session_not_found");
        }
    }
}
