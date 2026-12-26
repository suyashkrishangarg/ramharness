//! Model providers behind the [`ram_core::TurnProvider`] seam.
//!
//! - [`echo`] is deterministic and offline. Scripts and tests use it to prove
//!   the CLI, the server and resume without a network or a key.
//! - Every other one is a [`ram_agent::OpenAiChatClient`], with the agent loop
//!   around it or, for the `chat` profile, alone ([`text`]). Requests go
//!   straight to the provider, there is no gateway in the engine path, and the
//!   key ([`keys`]) is never stored in a session.
//! - [`chatgpt`] has a person's own ChatGPT sign-in in place of a key.

pub mod catalog;
pub mod chatgpt;
pub mod custom;
pub mod echo;
pub mod keys;
pub mod text;

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ram_agent::AgentLoop;
use ram_agent::Approver;
use ram_agent::OpenAiChatClient;
use ram_agent::Profile;
use ram_agent::ProfileKind;
use ram_policy::PermissionMode;
use ram_policy::PolicyConfig;
use ram_policy::PolicyEngine;
use ram_sandbox::LocalBackend;
use ram_sandbox::MxcBackend;
use ram_sandbox::SandboxBackend;
use ram_tools::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;

use ram_core::TurnProvider;

use crate::error::ProviderError;

pub use echo::EchoProvider;
pub use text::TextProvider;

/// Provider id recorded in `session.started`.
pub const NIM_PROVIDER_NAME: &str = "nim";
/// NIM's OpenAI-compatible base URL. Development and testing only.
pub const NIM_BASE_URL: &str = "https://integrate.api.nvidia.com/v1";
/// Environment variable that holds the NIM key.
pub const NIM_ENV_KEY: &str = "NVIDIA_API_KEY";
/// Primary development model.
pub const NIM_DEFAULT_MODEL: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";
/// Smaller, faster development model.
pub const NIM_LIGHTNING_MODEL: &str = "nvidia/nemotron-3.5-lightning-30b-a3b";
/// Overrides [`NIM_BASE_URL`] for a local compatible server.
pub const NIM_BASE_URL_ENV: &str = "RAMHARNESS_NIM_BASE_URL";

/// raminfer's default OpenAI-compatible base URL (`raminfer serve`).
pub const RAMINFER_BASE_URL: &str = "http://127.0.0.1:8080/v1";
/// Overrides [`RAMINFER_BASE_URL`].
pub const RAMINFER_BASE_URL_ENV: &str = "RAMHARNESS_RAMINFER_BASE_URL";
/// raminfer answers with the loaded model when a request names this id.
pub const RAMINFER_DEFAULT_MODEL: &str = "local";
/// Replaces the home folder that user-level skills, MCP servers and hooks
/// are read from.
pub const USER_HOME_ENV: &str = "RAMHARNESS_USER_HOME";

/// The folder user-level skills, MCP servers, hooks and the routing file are
/// read from: `RAMHARNESS_USER_HOME`, else the user's home folder.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os(USER_HOME_ENV)
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .map(PathBuf::from)
}

/// Base URL and key for the generic `compatible` provider.
pub const COMPATIBLE_BASE_URL_ENV: &str = "RAMHARNESS_COMPATIBLE_BASE_URL";
pub const COMPATIBLE_KEY_ENV: &str = "RAMHARNESS_COMPATIBLE_API_KEY";

/// One OpenAI-compatible endpoint family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Family {
    name: &'static str,
    base_url: &'static str,
    base_url_env: &'static str,
    key_env: Option<&'static str>,
    /// Whether a missing key is fatal.
    key_required: bool,
    default_model: &'static str,
}

const FAMILIES: &[Family] = &[
    Family {
        name: "raminfer",
        base_url: RAMINFER_BASE_URL,
        base_url_env: RAMINFER_BASE_URL_ENV,
        key_env: None,
        key_required: false,
        default_model: RAMINFER_DEFAULT_MODEL,
    },
    Family {
        name: NIM_PROVIDER_NAME,
        base_url: NIM_BASE_URL,
        base_url_env: NIM_BASE_URL_ENV,
        key_env: Some(NIM_ENV_KEY),
        key_required: true,
        default_model: NIM_DEFAULT_MODEL,
    },
    Family {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        base_url_env: "RAMHARNESS_OPENAI_BASE_URL",
        key_env: Some("OPENAI_API_KEY"),
        key_required: true,
        default_model: "gpt-5.5",
    },
    Family {
        name: chatgpt::NAME,
        base_url: "https://api.openai.com/v1",
        base_url_env: "RAMHARNESS_CHATGPT_BASE_URL",
        key_env: None,
        key_required: true,
        default_model: "gpt-6.2-sol",
    },
    Family {
        name: "openrouter",
        base_url: "https://openrouter.ai/api/v1",
        base_url_env: "RAMHARNESS_OPENROUTER_BASE_URL",
        key_env: Some("OPENROUTER_API_KEY"),
        key_required: true,
        default_model: "openrouter/auto",
    },
    Family {
        name: "gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        base_url_env: "RAMHARNESS_GEMINI_BASE_URL",
        key_env: Some("GEMINI_API_KEY"),
        key_required: true,
        default_model: "gemini-3.5-flash-lite",
    },
    Family {
        name: "ollama",
        base_url: "http://127.0.0.1:11434/v1",
        base_url_env: "RAMHARNESS_OLLAMA_BASE_URL",
        key_env: None,
        key_required: false,
        default_model: "qwen3.5:4b",
    },
    Family {
        name: "compatible",
        base_url: "http://127.0.0.1:8000/v1",
        base_url_env: COMPATIBLE_BASE_URL_ENV,
        key_env: Some(COMPATIBLE_KEY_ENV),
        key_required: false,
        default_model: "default",
    },
];

/// The built-in families, then the ones the user added.
fn families() -> Vec<Family> {
    let mut all = FAMILIES.to_vec();
    // A broken file is reported where one of its names is used.
    all.extend(
        user_home()
            .and_then(|home| custom::families(&home).ok())
            .unwrap_or_default(),
    );
    all
}

fn family(name: &str) -> Result<Family, ProviderError> {
    if let Some(family) = FAMILIES.iter().find(|family| family.name == name) {
        return Ok(*family);
    }
    let added = match user_home() {
        Some(home) => custom::families(&home).map_err(|reason| ProviderError::Setup {
            provider: name.to_string(),
            reason,
        })?,
        None => Vec::new(),
    };
    added
        .into_iter()
        .find(|family| family.name == name)
        // What people call it.
        .or_else(|| (name == "nvidia").then(|| family(NIM_PROVIDER_NAME).ok())?)
        .ok_or_else(|| ProviderError::Unknown(name.to_string()))
}

/// The providers that take a key, with the variable that holds it.
pub fn with_keys() -> Vec<(&'static str, &'static str)> {
    families()
        .iter()
        .filter_map(|family| Some((family.name, family.key_env?)))
        .collect()
}

/// Whether a ChatGPT plan can be used.
fn signed_in() -> bool {
    user_home().is_some_and(|home| chatgpt::ChatGpt::new(&home).ready())
}

/// Which provider a session runs against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderSpec {
    /// Deterministic offline provider.
    Echo,
    /// An OpenAI-compatible Chat Completions endpoint.
    Chat {
        name: &'static str,
        base_url: String,
        model: String,
        key_env: Option<&'static str>,
        key_required: bool,
    },
}

impl ProviderSpec {
    /// Resolves a provider name.
    pub fn parse(name: &str, model: Option<&str>) -> Result<Self, ProviderError> {
        if name == "echo" {
            return Ok(Self::Echo);
        }
        let family = family(name)?;
        Ok(Self::Chat {
            name: family.name,
            base_url: std::env::var(family.base_url_env)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| family.base_url.to_string()),
            model: model.unwrap_or(family.default_model).to_string(),
            key_env: family.key_env,
            key_required: family.key_required,
        })
    }

    /// The provider to use when nobody chose one: the first with a key or a
    /// sign-in.
    pub fn first_ready() -> Option<Self> {
        families()
            .iter()
            .filter(|family| {
                family.key_env.and_then(keys::read).is_some()
                    || (family.name == chatgpt::NAME && signed_in())
            })
            .find_map(|family| Self::parse(family.name, None).ok())
    }

    /// `provider:model` (or `echo`), the form routes and routing files use.
    pub fn route_key(&self) -> String {
        match self {
            Self::Echo => "echo".to_string(),
            Self::Chat { name, model, .. } => format!("{name}:{model}"),
        }
    }

    /// Provider names `parse` accepts.
    pub fn names() -> Vec<&'static str> {
        let mut names = vec!["echo"];
        names.extend(families().iter().map(|family| family.name));
        names
    }

    /// Stable provider name, also recorded in the session log.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Echo => "echo",
            Self::Chat { name, .. } => name,
        }
    }

    /// Model id, when the provider has one.
    pub fn model(&self) -> Option<&str> {
        match self {
            Self::Echo => None,
            Self::Chat { model, .. } => Some(model),
        }
    }

    /// Base URL, when the provider is remote.
    pub fn base_url(&self) -> Option<&str> {
        match self {
            Self::Echo => None,
            Self::Chat { base_url, .. } => Some(base_url),
        }
    }

    /// Environment variable that holds the key, when the provider uses one.
    pub fn key_env(&self) -> Option<&'static str> {
        match self {
            Self::Echo => None,
            Self::Chat { key_env, .. } => *key_env,
        }
    }

    /// Whether the provider can run right now.
    pub fn is_configured(&self) -> bool {
        match self {
            Self::Echo => true,
            Self::Chat { name, .. } if *name == chatgpt::NAME => signed_in(),
            Self::Chat {
                key_env,
                key_required,
                ..
            } => !key_required || key_env.is_some_and(|variable| keys::read(variable).is_some()),
        }
    }

    /// The key; a ChatGPT sign-in has tokens in its place ([`Self::client`]).
    fn key(&self) -> Result<Option<String>, ProviderError> {
        match self {
            Self::Echo => Ok(None),
            Self::Chat { name, .. } if *name == chatgpt::NAME => Ok(None),
            Self::Chat {
                name,
                key_env,
                key_required,
                ..
            } => {
                let key = key_env.and_then(keys::read);
                if key.is_none() && *key_required {
                    return Err(ProviderError::MissingKey {
                        // `nvidia` is the word of our other texts.
                        provider: if *name == NIM_PROVIDER_NAME {
                            "nvidia".to_string()
                        } else {
                            name.to_string()
                        },
                        variable: key_env.unwrap_or_default().to_string(),
                    });
                }
                Ok(key)
            }
        }
    }

    /// A model client for routing (fallbacks, summarizer, escalation).
    pub fn chat_client(&self) -> Result<Arc<dyn ram_agent::ModelClient>, ProviderError> {
        Ok(Arc::new(self.client()?))
    }

    /// This model, then `fallbacks` in order when it fails. A fallback that
    /// is this same model, or that is not set up, is left out.
    pub fn client_with_fallbacks(
        &self,
        fallbacks: &[Self],
    ) -> Result<Arc<dyn ram_agent::ModelClient>, ProviderError> {
        let primary = self.client()?;
        let mut others: Vec<Arc<dyn ram_agent::ModelClient>> = Vec::new();
        for spec in fallbacks {
            if spec.route_key() == self.route_key() {
                continue;
            }
            match spec.chat_client() {
                Ok(client) => others.push(client),
                Err(err) => {
                    ram_events::notice!("fallback model {} is left out: {err}", spec.route_key())
                }
            }
        }
        if others.is_empty() {
            return Ok(Arc::new(primary));
        }
        // Give up early: the fallback answers.
        let mut chain: Vec<Arc<dyn ram_agent::ModelClient>> = vec![Arc::new(
            primary.with_rate_limit_attempts(2).with_max_attempts(3),
        )];
        chain.extend(others);
        Ok(Arc::new(ram_agent::route::FallbackClient::new(chain)))
    }

    fn client(&self) -> Result<OpenAiChatClient, ProviderError> {
        let Self::Chat {
            name,
            base_url,
            model,
            ..
        } = self
        else {
            return Err(ProviderError::Setup {
                provider: "echo".to_string(),
                reason: "echo cannot be a routed model".to_string(),
            });
        };
        let client = OpenAiChatClient::new(*name, base_url.clone(), model.clone(), self.key()?);
        if *name != chatgpt::NAME {
            return Ok(client);
        }
        let account = user_home()
            .map(|home| chatgpt::ChatGpt::new(&home))
            .filter(chatgpt::ChatGpt::ready)
            .ok_or_else(|| ProviderError::Setup {
                provider: chatgpt::NAME.to_string(),
                reason: "you are not signed in.\nRemedy: choose Continue with ChatGPT in \
                         Settings, or run `ramharness chatgpt login`"
                    .to_string(),
            })?;
        Ok(client.with_plan(Arc::new(account)))
    }

    /// Parses `provider` or `provider:model` (the model may contain `:`,
    /// as Ollama tags do).
    pub fn parse_route(text: &str) -> Result<Self, ProviderError> {
        match text.split_once(':') {
            Some((name, model)) if !model.is_empty() => Self::parse(name, Some(model)),
            _ => Self::parse(text.trim_end_matches(':'), None),
        }
    }

    /// Builds a text-only provider (no tools): the C1.5 behaviour, kept for
    /// the `chat` profile and for tests.
    pub fn build(&self) -> Result<Arc<dyn TurnProvider>, ProviderError> {
        match self {
            Self::Echo => Ok(Arc::new(EchoProvider::new())),
            Self::Chat { .. } => Ok(Arc::new(TextProvider::new(self.chat_client()?))),
        }
    }

    /// Builds the provider for a session: the agent loop with the options'
    /// profile over the workspace's tools, or text-only for `chat` and `echo`.
    pub fn build_for(
        &self,
        workspace: &Path,
        options: &AgentOptions,
    ) -> Result<Arc<dyn TurnProvider>, ProviderError> {
        let profile = options.profile.as_str();
        let context_window = options.context_window;
        let Self::Chat { name, .. } = self else {
            return self.build();
        };
        if profile == "chat" {
            if let Some(switch) = &options.model_switch {
                switch.attach(self.route_key(), None);
            }
            let provider = TextProvider::new(self.chat_client()?)
                .with_controls(options.sampling.clone(), options.model_switch.clone());
            return Ok(Arc::new(provider));
        }
        let kind = ProfileKind::parse(profile).ok_or_else(|| ProviderError::Setup {
            provider: name.to_string(),
            reason: format!("unknown profile {profile:?}; use minimal, standard or chat"),
        })?;
        let client = self.client_with_fallbacks(&options.routing.fallbacks)?;
        let (dispatcher, shells) = agent_dispatcher(
            workspace,
            options.allow_network,
            options.sandbox_root.as_deref(),
        )
        .and_then(|(dispatcher, shells)| {
            // A subagent gets the folders its parent added so far, too.
            let mut added = options.added_dirs.clone();
            if options.is_subagent
                && let Some(dirs) = &options.session_dirs
            {
                added.extend(dirs.dirs());
            }
            if added.is_empty() {
                return Ok((dispatcher, shells));
            }
            let dispatcher = dispatcher
                .with_added_dirs(&added)
                .map_err(|failure| format!("--add-dir: {}", failure.render()))?;
            Ok((dispatcher, shells))
        })
        .map_err(|reason| ProviderError::Setup {
            provider: name.to_string(),
            reason,
        })?;
        let root = dispatcher.workspace().root().to_path_buf();
        // User-level skills, MCP servers and hooks come from this folder.
        // RAMHARNESS_USER_HOME replaces it, so a benchmark run is not shaped
        // by the host user's own skills (the Lab found a host skill steering
        // every run, 2026-12-17).
        let home = user_home();
        let vision = options.vision || ram_agent::image::sees_images(client.model());
        let mut profile = Profile::build(kind, &root, &shells);
        // The output style shapes the main agent only; subagents keep the
        // plain rules and report back to it.
        if !options.is_subagent {
            match ram_agent::output_style::resolve(
                &root,
                home.as_deref(),
                options.overrides.output_style.as_deref(),
            ) {
                Ok((style, note)) => {
                    if let Some(note) = note {
                        ram_events::notice!("{note}");
                    }
                    if let Some(style) = style {
                        profile = profile.with_output_style(&style);
                    }
                }
                Err(reason) => {
                    return Err(ProviderError::Setup {
                        provider: name.to_string(),
                        reason,
                    });
                }
            }
        }
        let mut profile = profile
            .with_added_dirs(dispatcher.workspace().added())
            .with_project_memory(&root)
            .with_skills(
                ram_agent::skills::Skills::discover(&root, home.as_deref())
                    .with_workspace_trust(options.trust == ram_policy::ProjectTrust::Trusted),
            )
            .with_vision(vision);
        if let Some(window) = context_window {
            profile = profile.with_context_window(window);
        }
        // What the workspace holds, so the model need not spend its first
        // steps looking (ADR 0043). Git runs only in a trusted workspace.
        if kind == ProfileKind::Standard && ram_agent::snapshot::enabled() {
            let trusted = options.trust == ram_policy::ProjectTrust::Trusted;
            let reach = (dispatcher.policy().environment.iter())
                .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                .map(|(_, path)| std::ffi::OsString::from(path));
            profile = profile.with_snapshot(&ram_agent::snapshot::take(&root, trusted, reach));
        }
        if cfg!(windows) && dispatcher.backend_name() == "mxc" {
            // Git Bash cannot start inside an MXC ProcessContainer (ADR 0007).
            profile = profile.without_tool("bash");
        }
        if let Some(variant) = &options.variant {
            profile = variant
                .apply(profile)
                .map_err(|reason| ProviderError::Setup {
                    provider: name.to_string(),
                    reason,
                })?;
        }
        // Auto memory: the project's notes from earlier sessions, read once
        // here so the prompt stays the same for the whole session.
        let memory = (kind == ProfileKind::Standard
            && !options.is_subagent
            && ram_agent::automemory::enabled())
        .then(|| {
            home.as_ref()
                .map(|home| ram_agent::automemory::AutoMemory::new(memory_dir(home, &root)))
        })
        .flatten();
        if let Some(memory) = &memory {
            profile.system_prompt.push_str(&memory.prompt_section());
        }
        let profile = options.overrides.apply(profile);
        let sandboxed = dispatcher.backend_name() == "mxc";
        if sandboxed {
            ram_sandbox::door::keep();
        }
        // Plan mode and the policy live in the switch, so a client can
        // change them between turns (`session/mode`).
        let switch = options.mode.clone().unwrap_or_default();
        // Full access is outside the sandbox, unless this computer's owner
        // asks for one always.
        let unconfined = !sandbox_required();
        let open = unconfined.then(|| Arc::new(dispatcher.unconfined(&plugin_bins())));
        let mut agent = AgentLoop::new(client, Arc::new(dispatcher), profile)
            .with_sampling(options.sampling.clone());
        if let Some(open) = open {
            agent = agent.with_open_dispatcher(open);
        }
        if let Some(spec) = &options.routing.summarizer {
            agent = agent.with_summarizer(spec.chat_client()?);
        }
        if let Some(spec) = &options.routing.escalate {
            agent = agent.with_escalation(ram_agent::route::Escalation::new(spec.chat_client()?));
        }
        let (servers, skipped) = ram_mcp::discover(
            &root,
            home.as_deref(),
            options.trust == ram_policy::ProjectTrust::Trusted,
        );
        for note in skipped {
            ram_events::notice!("MCP server skipped: {note}");
        }
        let mut mcp_hub = None;
        if !servers.is_empty() {
            let hub = ram_mcp::McpHub::new(servers, &root);
            mcp_hub = Some(hub.clone());
            agent = agent.with_external_tools(Arc::new(hub));
        }
        if kind == ProfileKind::Standard {
            // Searching, and reading what a search found, is always possible
            // and never asked about (ADR 0066). Any other page follows the
            // session's switch, or the policy decides when a mode is set.
            let found = options.pages.clone();
            let open = options.allow_network || options.permission_mode.is_some();
            let fetch = crate::web::WebFetch::new(open).with_found(found.clone());
            // One browser per person: subagents read the web, they do not shop.
            if !options.is_subagent
                && let Some(home) = home
                    .as_ref()
                    .filter(|_| crate::browser::installed().is_some())
            {
                agent = agent.with_external_tools(Arc::new(crate::browser::Browser::new(
                    home.clone(),
                    root.clone(),
                    open,
                    found.clone(),
                    options.approver.clone(),
                    switch.clone(),
                )));
            }
            let search = crate::web_search::WebSearch::new().with_found(found);
            agent = agent
                .with_external_tools(Arc::new(fetch))
                .with_external_tools(Arc::new(search));
            if let Some(memory) = memory {
                agent = agent.with_external_tools(Arc::new(memory));
            }
            // Language servers, started on first use (ADR 0038).
            let (servers, notes) = ram_agent::lsp::discover(
                &root,
                home.as_deref(),
                options.trust == ram_policy::ProjectTrust::Trusted,
            );
            for note in notes {
                ram_events::notice!("lsp: {note}");
            }
            if !servers.is_empty() {
                // The same servers answer the tool and check each edit.
                let lsp = Arc::new(ram_agent::lsp::LspTool(Arc::new(ram_agent::lsp::Lsp::new(
                    &root, servers,
                ))));
                agent = agent
                    .with_external_tools(lsp.clone())
                    .with_edit_feedback(lsp);
            }
            // Questions to the user, when someone can answer and this is
            // not a subagent.
            if !options.is_subagent
                && let Some(approver) = options
                    .approver
                    .as_ref()
                    .filter(|approver| approver.can_answer_questions())
            {
                agent = agent
                    .with_external_tools(Arc::new(ram_agent::ask::AskUser::new(approver.clone())));
                // Offered only while plan mode is on (the tool checks).
                agent = agent.with_external_tools(Arc::new(ram_agent::plan_exit::ExitPlan::new(
                    switch.clone(),
                    approver.clone(),
                )));
            }
        }
        if let Some(schedules) = options.schedules.as_ref().filter(|_| !options.is_subagent) {
            agent = agent.with_external_tools(Arc::new(ram_agent::schedule::ScheduleTools::new(
                schedules.clone(),
            )));
        }
        if options.monitors && !options.is_subagent {
            let (specs, notes) = ram_agent::monitors::discover(&root, home.as_deref());
            for note in notes {
                ram_events::notice!("monitors: {note}");
            }
            if !specs.is_empty() {
                agent =
                    agent.with_monitors(Arc::new(ram_agent::monitors::Monitors::new(specs, &root)));
            }
        }
        let trusted = options.trust == ram_policy::ProjectTrust::Trusted;
        let (hooks, notes) = ram_agent::hooks::Hooks::discover(&root, home.as_deref(), trusted);
        for note in notes {
            ram_events::notice!("hooks: {note}");
        }
        // The parent's own hooks: its subagents' worktrees use them.
        let worktree_hooks = hooks.clone();
        agent = agent.with_hooks(if options.is_subagent {
            hooks
                .for_subagent()
                .with_agent_type(options.subagent_type.clone())
        } else {
            hooks
        });
        if let Some(home) = &options.subagents {
            let mut subagents = crate::subagent::Subagents::new(
                self.clone(),
                workspace.to_path_buf(),
                options,
                switch.clone(),
                home.root.clone(),
                home.parent.clone(),
                worktree_hooks.clone(),
            );
            if crate::team::enabled() {
                let team = crate::team::Team::new(crate::team::TeamParts {
                    spec: self.clone(),
                    workspace: workspace.to_path_buf(),
                    options: options.clone(),
                    root: home.root.clone(),
                    lead_session: home.parent.clone(),
                    mode: switch.clone(),
                    hooks: Arc::new(worktree_hooks),
                    agents: Arc::new(ram_agent::agents::discover(
                        workspace,
                        user_home().as_deref(),
                    )),
                });
                if let Some(directory) = &options.teams {
                    directory.register(&home.parent, &team);
                }
                agent = agent
                    .with_team(team.lead_link())
                    .with_external_tools(team.lead_tools());
                subagents = subagents.with_team(team);
            }
            agent = agent.with_external_tools(Arc::new(subagents));
        }
        if let Some(seat) = &options.team {
            agent = agent
                .with_team(seat.link())
                .with_external_tools(seat.tools());
        }
        if let Some(steering) = options.steering.clone().filter(|_| !options.is_subagent) {
            agent = agent.with_steering(steering);
        }
        if let Some(jobs) = options.jobs.clone().filter(|_| !options.is_subagent) {
            agent = agent.with_jobs(jobs);
        }
        // The desktop is outside the sandbox: only the main agent, and only
        // when asked for.
        if options.computer_use && !options.is_subagent && options.team.is_none() {
            agent = agent.with_computer(Arc::new(ram_agent::computer::Computer::new(
                ram_computer::desktop(),
            )));
        }
        if let Some(place) = options
            .place
            .as_ref()
            .filter(|_| !options.is_subagent && options.team.is_none())
        {
            agent = agent
                .with_turn_end(place.end())
                .with_external_tools(Arc::new(crate::session_worktree::WorktreeTools::new(
                    place.clone(),
                )));
        }
        if let Some(base) = &options.checkpoint_root {
            match crate::rewind::open_checkpoints(base, &root) {
                Ok(store) => agent = agent.with_checkpoints(Arc::new(store)),
                Err(err) => ram_events::notice!("checkpoints are off for this session: {err}"),
            }
        }
        let (mut rules, notes) = permission_rules(&root, home.as_deref(), trusted);
        rules.extend(options.overrides.rules.iter().cloned());
        for note in notes {
            ram_events::notice!("permissions: {note}");
        }
        // Settings rules apply with or without a permission mode. Without
        // one there was no policy: the rules alone decide, and a call they
        // do not name runs as before.
        let trust = options.trust;
        let managed = options.managed_policy.clone();
        // With the internet open, a command could carry something out.
        let no_project = options.no_project && !options.allow_network;
        let provider = name.to_string();
        let factory: ram_agent::mode::PolicyFactory = Box::new(move |mode| {
            let mut config = match mode {
                Some(mode) => PolicyConfig::new(&root, mode)
                    .with_sandboxed(sandboxed)
                    .with_full_access(mode == PermissionMode::DangerFullAccess)
                    .with_unconfined(unconfined)
                    .with_no_project(no_project)
                    .with_trust(trust),
                None if managed.is_some() => {
                    let fallback = managed
                        .as_ref()
                        .and_then(|policy| policy.lock_mode())
                        .unwrap_or(PermissionMode::WorkspaceWrite);
                    PolicyConfig::new(&root, fallback)
                        .with_sandboxed(sandboxed)
                        .with_full_access(false)
                        .with_trust(trust)
                }
                None if !rules.is_empty() => {
                    PolicyConfig::new(&root, PermissionMode::DangerFullAccess)
                        .with_sandboxed(sandboxed)
                        .with_full_access(true)
                        .with_trust(ram_policy::ProjectTrust::Trusted)
                }
                None => return Ok(None),
            };
            if let Some(policy) = &managed {
                config = config.with_managed((**policy).clone());
            }
            PolicyEngine::new(config.with_rules(ram_policy::RuleSet::new(rules.clone())))
                .map(|policy| Some(Arc::new(policy)))
                .map_err(|err| format!("permission policy: {err}"))
        });
        agent = agent.with_sight(options.sight.clone());
        let policy = factory(options.permission_mode)
            .map_err(|reason| ProviderError::Setup { provider, reason })?;
        let mode = ram_agent::mode::Mode {
            plan: options.plan,
            permission: options.permission_mode,
        };
        switch.install(mode, policy, factory, options.logged_mode);
        agent = agent
            .with_approver(options.approver.clone())
            .with_mode(switch);
        if let Some(models) = options
            .model_switch
            .clone()
            .filter(|_| !options.is_subagent)
        {
            agent = agent
                .with_vision_always(options.vision)
                .with_model_switch(models);
        }
        if let Some(shell) = options
            .prompt_shell
            .clone()
            .filter(|_| !options.is_subagent)
        {
            agent = agent.with_prompt_shell(shell);
        }
        if let Some(dirs) = options
            .session_dirs
            .clone()
            .filter(|_| !options.is_subagent)
        {
            agent = agent.with_session_dirs(dirs);
        }
        // MCP servers' elicitations go through the session's hooks, then
        // its user (ADR 0021 addendum).
        if let Some(hub) = mcp_hub {
            hub.set_elicitor(Arc::new(ram_agent::elicit::SessionElicitor::new(
                agent.hooks(),
                options.approver.clone(),
            )));
        }
        Ok(Arc::new(agent))
    }
}

/// Permission rules from `.ramharness/settings.json` and
/// `settings.local.json`: the home folder's as user rules, then, for a
/// trusted workspace, the workspace's as project rules.
pub fn permission_rules(
    workspace: &Path,
    home: Option<&Path>,
    trusted: bool,
) -> (Vec<ram_policy::Rule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut notes = Vec::new();
    for (file, source, settings) in settings_files(workspace, home, trusted) {
        let (found, skipped) = ram_policy::settings::rules_from_settings(&settings, source, home);
        rules.extend(found);
        notes.extend(
            skipped
                .into_iter()
                .map(|note| format!("{}: {note}", file.display())),
        );
    }
    (rules, notes)
}

/// `permissions.defaultMode` from the same files as [`permission_rules`]:
/// the last file that sets it wins (home, home local, workspace, workspace
/// local), and a value it cannot use is a note, never a mode.
pub fn settings_default_mode(
    workspace: &Path,
    home: Option<&Path>,
    trusted: bool,
) -> (Option<ram_policy::settings::DefaultMode>, Vec<String>) {
    let mut mode = None;
    let mut notes = Vec::new();
    for (file, _, settings) in settings_files(workspace, home, trusted) {
        match ram_policy::settings::default_mode(&settings) {
            Ok(Some(found)) => mode = Some(found),
            Ok(None) => {}
            Err(note) => notes.push(format!("{}: {note}", file.display())),
        }
    }
    (mode, notes)
}

/// The settings files that exist and parse, in the order they apply.
fn settings_files(
    workspace: &Path,
    home: Option<&Path>,
    trusted: bool,
) -> Vec<(PathBuf, ram_policy::RuleSource, serde_json::Value)> {
    let mut files = Vec::new();
    if let Some(home) = home {
        for name in ["settings.json", "settings.local.json"] {
            files.push((
                home.join(".ramharness").join(name),
                ram_policy::RuleSource::User,
            ));
        }
    }
    if trusted {
        for name in ["settings.json", "settings.local.json"] {
            files.push((
                workspace.join(".ramharness").join(name),
                ram_policy::RuleSource::Project,
            ));
        }
    }
    files
        .into_iter()
        .filter_map(|(file, source)| {
            let text = std::fs::read_to_string(&file).ok()?;
            // The hooks reader reports a file that is not JSON.
            let settings = serde_json::from_str::<serde_json::Value>(&text).ok()?;
            Some((file, source, settings))
        })
        .collect()
}

/// Per-run changes from the command line (`--allowed-tools`,
/// `--disallowed-tools`, `--append-system-prompt`, `--max-steps`).
#[derive(Debug, Clone, Default)]
pub struct SessionOverrides {
    /// Session permission rules, added to the settings rules.
    pub rules: Vec<ram_policy::Rule>,
    /// Tools taken out of the profile when it has them.
    pub removed_tools: Vec<String>,
    /// Text added to the end of the system prompt.
    pub append_system_prompt: Option<String>,
    /// The turn's step budget.
    pub max_steps: Option<u32>,
    /// When set, the only tools offered (ramharness names): a custom
    /// subagent's `tools` list.
    pub only_tools: Option<Vec<String>>,
    /// `--output-style`: overrides the `outputStyle` setting (ADR 0037).
    pub output_style: Option<String>,
    /// The session ends with its first reply ([`Profile::one_turn`]).
    pub one_turn: bool,
}

impl SessionOverrides {
    /// Builds the overrides from Claude Code-style entries. A bare
    /// disallowed name (`Bash`, `web_fetch`) removes the tool and denies it,
    /// so a tool that is not in the profile (an MCP tool) is refused too.
    pub fn from_entries(
        allowed: &[String],
        disallowed: &[String],
        append_system_prompt: Option<String>,
        max_steps: Option<u32>,
    ) -> Result<Self, String> {
        let home = user_home();
        let split = |values: &[String]| -> Vec<String> {
            values
                .iter()
                .flat_map(|value| ram_policy::settings::split_entries(value))
                .collect()
        };
        let allowed = split(allowed);
        let disallowed = split(disallowed);
        let mut rules = ram_policy::settings::rules_from_entries(
            &allowed,
            ram_policy::Decision::Allow,
            home.as_deref(),
        )?;
        rules.extend(ram_policy::settings::rules_from_entries(
            &disallowed,
            ram_policy::Decision::Deny,
            home.as_deref(),
        )?);
        let removed_tools = disallowed
            .iter()
            .filter_map(|entry| ram_policy::settings::bare_tool_names(entry))
            .flatten()
            .collect();
        if let Some(steps) = max_steps
            && !(1..=10_000).contains(&steps)
        {
            return Err(format!("--max-steps must be 1..=10000, got {steps}"));
        }
        Ok(Self {
            rules,
            removed_tools,
            append_system_prompt: append_system_prompt.filter(|text| !text.trim().is_empty()),
            max_steps,
            only_tools: None,
            output_style: None,
            one_turn: false,
        })
    }

    /// Applies the prompt, step and tool changes to a built profile.
    pub fn apply(&self, mut profile: Profile) -> Profile {
        profile.one_turn = self.one_turn;
        for tool in &self.removed_tools {
            if profile.allows(tool) && profile.tools.len() > 1 {
                profile = profile.without_tool(tool);
            }
        }
        if let Some(text) = &self.append_system_prompt {
            profile.system_prompt.push_str("\n\n");
            profile.system_prompt.push_str(text.trim());
        }
        if let Some(steps) = self.max_steps {
            profile.max_steps = steps;
        }
        if let Some(tools) = &self.only_tools {
            profile = profile.with_only_tools(tools.clone());
        }
        profile
    }
}

/// What a session's agent loop is built with, besides the provider.
#[derive(Clone, Default)]
pub struct AgentOptions {
    /// `minimal`, `standard` or `chat`.
    pub profile: String,
    pub context_window: Option<u64>,
    /// Folder holding one checkpoint store per workspace; `None` turns
    /// checkpoints off.
    pub checkpoint_root: Option<PathBuf>,
    /// Folder holding one sandbox profile (home, temp, app data) per
    /// workspace; `None` keeps them in the workspace.
    pub sandbox_root: Option<PathBuf>,
    /// Adds the permission policy; `None` leaves the sandbox as the only
    /// boundary.
    pub permission_mode: Option<PermissionMode>,
    /// The workspace's trust decision; `Unknown` refuses shell calls under a
    /// permission mode.
    pub trust: ram_policy::ProjectTrust,
    pub approver: Option<Arc<dyn Approver>>,
    pub routing: Routing,
    /// Where child sessions are written and the parent's id; both set
    /// enables the `task` tool (ADR 0020).
    pub subagents: Option<SubagentHome>,
    /// This session is a subagent: only tool hooks run.
    pub is_subagent: bool,
    /// A subagent's type, which its `SubagentStart` hooks match.
    pub subagent_type: Option<String>,
    /// Run plugin monitors (never in a subagent).
    pub monitors: bool,
    /// Profile changes as data (ADR 0024); subagents inherit it.
    pub variant: Option<Arc<ram_agent::variant::Variant>>,
    /// Offer `view_image` whatever the model's name says (`--vision`).
    pub vision: bool,
    /// Where it is kept which models take pictures; `None` asks no model.
    pub sight: Option<PathBuf>,
    /// Plan mode (`--plan`): read, then reply with a plan; subagents
    /// inherit it.
    pub plan: bool,
    /// Command-line tool, prompt and step changes; subagents inherit them.
    pub overrides: SessionOverrides,
    /// Sandboxed commands and `web_fetch` may use the network.
    pub allow_network: bool,
    /// The workspace is a folder for chats without a project.
    pub no_project: bool,
    /// The session's switchable mode, kept by the server to change it
    /// between turns; `None` makes a private one.
    pub mode: Option<Arc<ram_agent::mode::ModeSwitch>>,
    /// The mode a resumed session's log last stated; the first turn notes
    /// a difference from `plan` and `permission_mode`.
    pub logged_mode: Option<ram_agent::mode::Mode>,
    /// The session's scheduled prompts (`cron_create`); the server runs
    /// them, so only `serve` sets it. Never for a subagent.
    pub schedules: Option<Arc<ram_agent::schedule::Schedules>>,
    /// The session's model switch (`session/model`); kept by the server.
    /// Never for a subagent.
    pub model_switch: Option<Arc<ram_agent::model_switch::ModelSwitch>>,
    /// Reasoning effort and temperature (`session/settings`); subagents
    /// share it.
    pub sampling: Arc<ram_agent::sampling::SharedSampling>,
    /// Slash commands' `` !`command` `` lines for the session's turns; kept
    /// by the server. Never for a subagent.
    pub prompt_shell: Option<Arc<ram_agent::prompt_shell::PromptShell>>,
    /// What the session may read on the web without asking; the server adds
    /// the sites the user names. A subagent starts with none of its own.
    pub pages: crate::web::FoundPages,
    /// Folders added to the workspace (`--add-dir`).
    pub added_dirs: Vec<PathBuf>,
    /// Folders added during the session (`session/add_dir`); kept by the
    /// server. A subagent starts with the ones added so far.
    pub session_dirs: Option<Arc<ram_agent::added_dirs::AddedDirs>>,
    /// A teammate's place in its agent team (ADR 0046).
    pub team: Option<crate::team::TeamSeat>,
    /// Where the session works, for `enter_worktree` and `exit_worktree`
    /// (ADR 0047). Never for a subagent or a teammate.
    pub place: Option<Arc<crate::session_worktree::Place>>,
    /// Where a lead's team is listed for clients (`team/list`).
    pub teams: Option<Arc<crate::team::TeamDirectory>>,
    /// Offer the `computer` tool to the main agent (ADR 0048).
    pub computer_use: bool,
    /// The user's messages to the running turn (`session/steer`, ADR 0049).
    /// Never for a subagent.
    pub steering: Option<Arc<ram_agent::steer::Steering>>,
    /// The session's background jobs, for clients (`session/jobs`). Never for
    /// a subagent.
    pub jobs: Option<Arc<ram_agent::jobs::Jobs>>,
    /// Verified organization-managed policy enforced across this session and
    /// all subagents (C3.7).
    pub managed_policy: Option<Arc<ram_policy::VerifiedManagedPolicy>>,
}

/// Where a session's subagents live.
#[derive(Debug, Clone)]
pub struct SubagentHome {
    /// The sessions root.
    pub root: PathBuf,
    /// The parent session's id; children are `<parent>-task-<n>`.
    pub parent: String,
}

/// Model routing for a session (H1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Routing {
    /// Tried in order when the primary model fails.
    pub fallbacks: Vec<ProviderSpec>,
    /// Writes compaction summaries.
    pub summarizer: Option<ProviderSpec>,
    /// The stronger model a troubled turn moves to (auto-routing cascade).
    pub escalate: Option<ProviderSpec>,
    /// Routes for custom agents' `model:` names (`haiku`, `fast`, ...).
    pub models: std::collections::BTreeMap<String, ProviderSpec>,
}

/// An approver that can sit in a `Debug` + `Clone` config.
#[derive(Clone)]
pub struct ApproverHandle(pub Arc<dyn Approver>);

impl std::fmt::Debug for ApproverHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ApproverHandle")
    }
}

/// Where the notes the agent keeps about `workspace` are (ADR 0036).
pub fn memory_dir(home: &Path, workspace: &Path) -> PathBuf {
    home.join(".ramharness")
        .join("projects")
        .join(workspace_key(workspace))
        .join("memory")
}

/// A stable folder name for a workspace's checkpoint store: its last path
/// part plus an FNV-1a hash of the full path.
pub fn workspace_key(workspace: &Path) -> String {
    let text = workspace.to_string_lossy().to_lowercase();
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let name: String = workspace
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    format!("{name}-{hash:016x}")
}

/// Plugins' `bin/` folders: they go first on the shell tools' PATH.
fn plugin_bins() -> Vec<PathBuf> {
    ram_agent::plugins::discover(user_home().as_deref())
        .iter()
        .filter_map(ram_agent::plugins::Plugin::bin_dir)
        .collect()
}

/// `RAMHARNESS_REQUIRE_SANDBOX=1`: nothing runs outside a sandbox here.
fn sandbox_required() -> bool {
    std::env::var("RAMHARNESS_REQUIRE_SANDBOX").is_ok_and(|value| value == "1")
}

/// The tool dispatcher for an agent session.
///
/// With `sandbox_root`, sandboxed commands use
/// `<sandbox_root>/<workspace key>` as their home, temp and app-data folders
/// instead of the workspace itself.
///
/// MXC confines every command when the host supports it. Otherwise commands
/// run unconfined (file tools stay policy-checked), and the
/// `RAMHARNESS_REQUIRE_SANDBOX=1` setting refuses to start instead.
pub fn agent_dispatcher(
    workspace: &Path,
    allow_network: bool,
    sandbox_root: Option<&Path>,
) -> Result<(ToolDispatcher, ShellInventory), String> {
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(workspace, &shells);
    if let Some(base) = sandbox_root {
        let profile = base.join(workspace_key(&crate::rewind::canonical(workspace)));
        policy = match ram_tools::policy::with_profile(policy.clone(), &profile) {
            Ok(moved) => ram_tools::policy::with_git_settings(moved, workspace),
            Err(err) => {
                ram_events::notice!(
                    "the sandbox keeps its home in the workspace ({}: {err})",
                    profile.display()
                );
                policy
            }
        };
    }
    let mxc = MxcBackend::new();
    if allow_network {
        // Less than was asked for, but commands that need no network work;
        // the sandbox would refuse every one of them.
        match mxc.network_gap().filter(|_| mxc.available()) {
            Some(gap) => ram_events::notice!(
                "commands run without the internet: the Linux sandbox can only open it with \
                 slirp4netns and iptables (or nftables) installed ({gap})"
            ),
            None => policy = policy.with_network(ram_sandbox::NetworkMode::Allow),
        }
    }
    policy = ram_tools::policy::with_path_dirs(policy, &plugin_bins());
    // A skill's scripts sit beside its instructions: commands may read the
    // skill folders outside the workspace, never write them.
    for root in ram_agent::skills::home_skill_roots(user_home().as_deref()) {
        let root = crate::rewind::canonical(&root);
        if !policy.readonly_roots.contains(&root) {
            policy = policy.with_readonly_root(root);
        }
    }
    // Long outputs are kept beside the sessions. Commands may read those of
    // their own workspace, never write them.
    let kept = user_home().map(|home| {
        let root = home.join(".ramharness").join("outputs");
        ram_tools::kept::KeptOutputs::new(&root, workspace)
    });
    if let Some(folder) = kept.as_ref().and_then(|kept| kept.folder())
        && !policy.readonly_roots.iter().any(|root| root == folder)
    {
        policy = policy.with_readonly_root(folder);
    }
    let backend: Arc<dyn SandboxBackend> = if mxc.available() {
        Arc::new(mxc)
    } else {
        if sandbox_required() {
            return Err(
                "no OS sandbox is available on this host and RAMHARNESS_REQUIRE_SANDBOX=1"
                    .to_string(),
            );
        }
        policy.allow_unconfined = true;
        Arc::new(LocalBackend::new())
    };
    let dispatcher =
        ToolDispatcher::new(workspace, policy, backend).map_err(|failure| failure.render())?;
    let dispatcher = match kept {
        Some(kept) => dispatcher.with_kept_outputs(kept),
        None => dispatcher,
    };
    Ok((dispatcher, shells))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_overrides_change_tools_prompt_steps_and_rules() {
        let overrides = SessionOverrides::from_entries(
            &["Read(src/**),Bash(cargo test:*)".to_string()],
            &["apply_patch".to_string(), "Bash(rm:*)".to_string()],
            Some("Answer in French.".to_string()),
            Some(12),
        )
        .expect("overrides");
        assert_eq!(overrides.removed_tools, vec!["apply_patch".to_string()]);
        let decisions: Vec<(ram_policy::Decision, Option<&str>)> = overrides
            .rules
            .iter()
            .map(|rule| (rule.decision, rule.tool.as_deref()))
            .collect();
        // Read is five tools, Bash two; apply_patch and Bash(rm:*) are denied.
        assert_eq!(decisions.len(), 5 + 2 + 1 + 2, "{decisions:?}");
        assert!(
            overrides
                .rules
                .iter()
                .all(|rule| rule.source == ram_policy::RuleSource::Session)
        );

        let workspace = tempfile::tempdir().expect("workspace");
        let shells = ram_tools::shell::ShellInventory::discover();
        let profile = overrides.apply(Profile::build(
            ProfileKind::Standard,
            workspace.path(),
            &shells,
        ));
        assert!(!profile.allows("apply_patch"));
        assert!(profile.allows("edit"));
        assert!(profile.system_prompt.ends_with("\n\nAnswer in French."));
        assert_eq!(profile.max_steps, 12);

        assert!(SessionOverrides::from_entries(&["Bash(ls".to_string()], &[], None, None).is_err());
        assert!(SessionOverrides::from_entries(&[], &[], None, Some(0)).is_err());
    }

    #[test]
    fn settings_rules_come_from_home_and_a_trusted_workspace_only() {
        let home = tempfile::tempdir().expect("home");
        let workspace = tempfile::tempdir().expect("workspace");
        for (root, rule) in [(home.path(), "Bash(rm:*)"), (workspace.path(), "WebFetch")] {
            std::fs::create_dir_all(root.join(".ramharness")).expect("dir");
            std::fs::write(
                root.join(".ramharness").join("settings.json"),
                serde_json::json!({"permissions": {"deny": [rule, "Bash(ls"]}}).to_string(),
            )
            .expect("settings");
        }
        let (rules, notes) = permission_rules(workspace.path(), Some(home.path()), false);
        assert_eq!(
            rules
                .iter()
                .map(|rule| rule.tool.as_deref())
                .collect::<Vec<_>>(),
            vec![Some("bash"), Some("pwsh")]
        );
        assert_eq!(notes.len(), 1, "{notes:?}");
        let (rules, notes) = permission_rules(workspace.path(), Some(home.path()), true);
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[2].tool.as_deref(), Some("web_fetch"));
        assert_eq!(rules[2].source, ram_policy::RuleSource::Project);
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn echo_is_always_configured() {
        let spec = ProviderSpec::parse("echo", None).expect("echo");
        assert_eq!(spec.name(), "echo");
        assert!(spec.is_configured());
        assert!(spec.model().is_none());
        assert!(spec.build().is_ok());
    }

    #[test]
    fn nim_defaults_to_the_primary_model_and_reports_its_key() {
        let spec = ProviderSpec::parse("nim", None).expect("nim");
        assert_eq!(spec.name(), "nim");
        assert_eq!(spec.model(), Some(NIM_DEFAULT_MODEL));
        assert_eq!(spec.key_env(), Some(NIM_ENV_KEY));
        assert_eq!(spec.base_url(), Some(NIM_BASE_URL));
    }

    #[test]
    fn an_unknown_provider_is_rejected_by_name() {
        let err = ProviderSpec::parse("nope", None).expect_err("unknown provider");
        assert!(matches!(err, ProviderError::Unknown(name) if name == "nope"));
    }

    #[test]
    fn raminfer_is_local_and_needs_no_key() {
        let spec = ProviderSpec::parse("raminfer", None).expect("raminfer");
        assert_eq!(spec.key_env(), None);
        assert!(spec.is_configured());
        assert_eq!(spec.model(), Some(RAMINFER_DEFAULT_MODEL));
    }

    #[test]
    fn every_listed_name_parses() {
        for name in ProviderSpec::names() {
            assert!(ProviderSpec::parse(name, None).is_ok(), "{name}");
        }
    }
}
