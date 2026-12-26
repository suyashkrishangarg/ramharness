//! `ramharness` — the ramharness command-line entry point.
//!
//! The engine is headless. `ramharness run`, `ramharness exec`, `ramharness serve`,
//! `ramharness sessions` and `ramharness log` all use the same agent loop; `ramharness chat`
//! is the terminal UI.

use clap::Parser;
use clap::Subcommand;
use exec_alias::ExecCli;
use ram_events::index::SessionIndex;
use ram_events::segment::replay_session;
use ram_events::validate_session_id;
use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;
use ram_server::Notifier;
use ram_server::NotifyFuture;
use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use ram_server::ServerError;
use serde_json::Value;
use serde_json::json;
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

mod chat;
mod exec_alias;
mod plugin_store;
mod recent;
mod start;
mod update;
mod usage;

#[derive(Debug, Parser)]
#[command(
    name = "ramharness",
    bin_name = "ramharness",
    version,
    about = "An AI agent that works on your files. `ramharness` opens the chat, `ramharness \"fix the tests\"` starts with a task, and `ramharness -c` goes on with the last one.",
    arg_required_else_help = true
)]
struct TopCli {
    /// Load the plugin in this folder (Claude Code's plugin format) for
    /// this run, besides ~/.ramharness/plugins. Repeatable.
    #[arg(long = "plugin-dir", global = true, value_name = "DIR")]
    plugin_dirs: Vec<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Do one task and print what happens, for scripts.
    Run(RunArgs),

    /// Talk with the agent here in the terminal. The first message is optional.
    Chat(RunArgs),

    /// Serve editors, apps and SDKs over JSON-RPC.
    Serve(ServeArgs),

    /// Put the files back as they were before a turn changed them.
    Rewind(RewindArgs),

    /// Replace this binary with the newest release, after checking its
    /// checksum. The desktop app updates its own copy instead.
    Update {
        /// Only say whether a newer release is out.
        #[arg(long)]
        check: bool,
    },

    /// Print engine, protocol and server versions.
    Version {
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },

    /// Check that everything it needs is there: a model, the sandbox, shells.
    Doctor(DoctorArgs),

    /// The same as `run`, with the flags other agents' `exec` takes.
    Exec(Box<ExecCli>),

    /// List recent sessions.
    Sessions {
        /// Maximum number of sessions to print.
        #[arg(long, default_value_t = 20)]
        limit: u32,

        /// Print a JSON array instead of text.
        #[arg(long)]
        json: bool,

        /// Session root; defaults to RAMHARNESS_HOME/ram-events.
        #[arg(long)]
        root: Option<PathBuf>,
    },

    /// Tokens used, by session, day and model, from the session logs.
    Usage {
        /// How many days back to read.
        #[arg(long, default_value_t = 30)]
        days: u32,

        /// Minutes east of UTC, to split days the way the clock on the wall does.
        #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
        utc_offset: i64,

        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,

        /// Session root; defaults to RAMHARNESS_HOME/ram-events.
        #[arg(long)]
        root: Option<PathBuf>,
    },

    /// Find the sessions in which you or the agent said something.
    Search {
        /// The words to look for, in this order.
        #[arg(value_name = "TEXT", required_unless_present = "words")]
        text: Option<String>,

        /// The same, for text that starts with a dash.
        #[arg(
            long = "text",
            value_name = "TEXT",
            id = "words",
            conflicts_with = "text"
        )]
        words: Option<String>,

        /// Maximum number of sessions to print.
        #[arg(long, default_value_t = 30)]
        limit: usize,

        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,

        /// Session root; defaults to RAMHARNESS_HOME/ram-events.
        #[arg(long)]
        root: Option<PathBuf>,
    },

    /// Show everything that happened in one session.
    Log {
        /// Session (thread) id.
        session_id: String,

        /// Print each event's full payload.
        #[arg(long)]
        full: bool,

        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,

        /// Session root; defaults to RAMHARNESS_HOME/ram-events.
        #[arg(long)]
        root: Option<PathBuf>,
    },

    /// Build or search an index of the files here.
    Index(IndexArgs),

    /// Check a file with settings for one model (a variant).
    VariantCheck {
        /// The variant file.
        file: PathBuf,
    },

    /// List the skills a session in this workspace can load.
    Skills(ListArgs),

    /// List the MCP servers a session in this workspace starts, and the
    /// entries it skips.
    Mcp(McpArgs),
    /// The connector directory: well-known MCP servers to add by name.
    Connectors(ConnectorsArgs),

    /// List the hooks a session in this workspace runs.
    Hooks(ListArgs),

    /// List the custom slash commands (`/name` prompts) of this workspace.
    Commands(ListArgs),

    /// List the custom subagent types (`.claude/agents`) of this workspace.
    Agents(ListArgs),

    /// List the plugins sessions load: `--plugin-dir`, ~/.ramharness/plugins
    /// and Claude Code installs enabled in ~/.claude/settings.json. Add more
    /// from a folder or a Git repository.
    Plugins(PluginsArgs),

    /// List the output styles (built-in, user, plugin and workspace) and
    /// which one the settings pick.
    #[command(name = "output-styles")]
    OutputStyles(ListArgs),

    /// List the models each provider with a key (or a running local server)
    /// offers, as `provider:model`.
    Models {
        /// Only this provider.
        provider: Option<String>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },

    /// List the permission rules from settings a session in this workspace
    /// applies.
    Permissions(ListArgs),

    /// Model servers of your own, in the cloud or on this computer. Without an
    /// action, list them.
    Providers {
        #[command(subcommand)]
        action: Option<ProviderAction>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },

    /// The keys of the providers, kept in this computer's credential store and
    /// shared by the terminal, the desktop app and VS Code. Without an action,
    /// list them.
    Keys {
        #[command(subcommand)]
        action: Option<KeyAction>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },

    /// Use your ChatGPT plan: sign in once in the browser, and its models are
    /// `chatgpt:MODEL`. Without an action, show who is signed in.
    #[command(name = "chatgpt")]
    ChatGpt {
        #[command(subcommand)]
        action: Option<ChatGptAction>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, clap::Subcommand)]
enum ChatGptAction {
    /// Sign in with ChatGPT. The tokens stay on this computer, in
    /// ~/.ramharness/secrets.
    Login {
        /// Add another account or workspace.
        #[arg(long)]
        new: bool,
        /// Print the address instead of opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Sign out, here and at OpenAI.
    Logout,
    /// Change to another signed-in account.
    Use {
        /// Its email, or the id `ramharness chatgpt` shows.
        account: String,
    },
}

#[derive(Debug, clap::Subcommand)]
enum KeyAction {
    /// Save a key. It is asked for, or read from a pipe, so it stays out of
    /// the shell's history. A second one takes over when the first is at its
    /// limit.
    Add {
        /// The provider, such as nvidia, gemini, openai or openrouter, or a
        /// search service, such as tinyfish, jina or tavily.
        provider: Option<String>,
    },
    /// List them, as without an action.
    List,
    /// Forget the saved keys of a provider.
    Remove {
        provider: String,
        /// Only the key that ends like this.
        #[arg(long)]
        ending: Option<String>,
    },
}

#[derive(Debug, clap::Subcommand)]
enum ProviderAction {
    /// Add a server, or change the one with that name. Its models are then
    /// `NAME:MODEL`.
    Add {
        /// Small letters, digits and -.
        name: String,
        /// Its address, such as https://api.example.com/v1.
        #[arg(long)]
        url: String,
        /// What the app shows.
        #[arg(long)]
        title: Option<String>,
        /// The environment variable that holds its key
        /// (default: RAMHARNESS_<NAME>_API_KEY).
        #[arg(long)]
        key_env: Option<String>,
        /// A model to offer when the server does not list it. Repeatable;
        /// the first is the default.
        #[arg(long = "model")]
        models: Vec<String>,
    },
    /// Forget a server.
    Remove { name: String },
}

#[derive(Debug, clap::Args)]
struct McpArgs {
    #[command(subcommand)]
    action: Option<McpAction>,
    #[command(flatten)]
    list: ListArgs,
}

#[derive(Debug, clap::Args)]
struct PluginsArgs {
    #[command(subcommand)]
    action: Option<PluginAction>,
    #[command(flatten)]
    list: ListArgs,
}

/// Plugins in ~/.ramharness/plugins. A source is a folder, an https Git
/// address or `owner/repo` on GitHub, with `/path/inside` and
/// `#branch-or-commit` where needed.
#[derive(Debug, clap::Subcommand)]
enum PluginAction {
    /// Show what a source offers and what is inside, without adding it.
    Look {
        source: String,
        /// One plugin of a marketplace.
        #[arg(long)]
        name: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Add a plugin or skill. Its hooks and servers run programs on this
    /// computer: look first.
    Add {
        source: String,
        /// Which plugin of a marketplace.
        #[arg(long)]
        name: Option<String>,
        /// Only if it still is what `look --json` showed (its `seen`).
        #[arg(long)]
        seen: Option<String>,
    },
    /// Get a plugin again from where it was added.
    Update { name: String },
    /// Delete a plugin.
    Remove { name: String },
    /// Load a plugin in new sessions.
    On { name: String },
    /// Keep a plugin, but do not load it.
    Off { name: String },
}

#[derive(Debug, clap::Args)]
struct ConnectorsArgs {
    #[command(subcommand)]
    action: Option<ConnectorAction>,
    #[command(flatten)]
    list: ListArgs,
}

#[derive(Debug, clap::Subcommand)]
enum ConnectorAction {
    /// Show one connector: what it does, how it connects, what it needs.
    Show { name: String },
    /// Add a connector to ~/.ramharness/mcp.json.
    Add {
        name: String,
        /// The folder a connector works on (`filesystem`, `git`).
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Remove a connector from ~/.ramharness/mcp.json.
    Remove { name: String },
}

#[derive(Debug, clap::Subcommand)]
enum McpAction {
    /// Add a server to ~/.ramharness/mcp.json: a stdio command after `--`,
    /// or `--url` for a Streamable HTTP server.
    Add {
        /// Server name: letters, digits, `-` and `_`.
        name: String,
        /// Streamable HTTP endpoint (https, or http://localhost).
        #[arg(long, conflicts_with = "command")]
        url: Option<String>,
        /// HTTP header `Name: value`; write secrets as `${ENV_VAR}`. Repeatable.
        #[arg(long = "header", requires = "url")]
        headers: Vec<String>,
        /// Environment variable `KEY=value` for a stdio server. Repeatable.
        #[arg(long = "env", conflicts_with = "url")]
        env: Vec<String>,
        /// The stdio command and its arguments, after `--`.
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Remove a server from ~/.ramharness/mcp.json.
    Remove { name: String },
    /// Sign in to an HTTP server that asks for OAuth: opens the browser and
    /// keeps the tokens in ~/.ramharness/mcp-auth for later sessions.
    Login {
        name: String,
        /// Print the sign-in address instead of opening a browser.
        #[arg(long)]
        no_browser: bool,
        #[command(flatten)]
        list: ListArgs,
    },
    /// Forget a server's OAuth tokens.
    Logout {
        name: String,
        #[command(flatten)]
        list: ListArgs,
    },
}

#[derive(Debug, clap::Args)]
struct ListArgs {
    /// The workspace (default: the current folder). Its own skills, MCP
    /// servers and hooks are listed as `run` would load them there.
    #[arg(long)]
    workspace: Option<PathBuf>,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, clap::Args)]
struct RunArgs {
    /// What to do, in quotes. Text piped in is added to it, or is it. (`chat`:
    /// an optional first message.)
    prompt: Option<String>,

    #[command(flatten)]
    goal: GoalArgs,

    /// Emit one JSON object per line (NDJSON) instead of text.
    #[arg(long)]
    json: bool,

    /// Session id; generated when absent.
    #[arg(long)]
    session_id: Option<String>,

    /// Resume an existing session instead of starting a new one.
    #[arg(long, requires = "session_id")]
    resume: bool,

    /// Continue the last session `run` used in this workspace.
    #[arg(short = 'c', long = "continue", conflicts_with_all = ["session_id", "resume", "worktree"])]
    continue_last: bool,

    /// Provider: echo, raminfer, nim, openai, chatgpt, openrouter, gemini, ollama,
    /// compatible or one you added. Default: the routing file's `default`, else
    /// the first provider with a key.
    #[arg(long)]
    provider: Option<String>,

    /// Agent profile: standard (file tools), minimal (one shell tool) or chat (no tools).
    #[arg(long, default_value = "standard")]
    profile: String,

    /// The model's context window in tokens (default 128000); older tool
    /// outputs are cleared as the context approaches it.
    #[arg(long)]
    context_window: Option<u64>,

    /// Permission mode: read-only, workspace-write or danger-full-access.
    /// Without it the sandbox is the only boundary; danger-full-access has
    /// no sandbox: any file, any command, and the network. Calls the policy
    /// marks "ask" are asked on the terminal in text mode, otherwise denied.
    #[arg(long)]
    permission_mode: Option<String>,

    /// Do not snapshot the workspace before each turn's first change.
    #[arg(long)]
    no_checkpoints: bool,

    /// Let sandboxed commands, `web_fetch` and `web_search` use the network (off by default).
    #[arg(long)]
    allow_network: bool,

    /// Offer the `computer` tool: screenshots, mouse and keyboard on this
    /// desktop, outside the sandbox (off by default).
    #[arg(long)]
    computer_use: bool,

    /// Offer the `view_image` tool even when the model's name does not say
    /// it takes images.
    #[arg(long)]
    vision: bool,

    /// Plan mode: read the code and reply with a plan; nothing is changed.
    /// Resume the session without `--plan` to carry the plan out.
    #[arg(long)]
    plan: bool,

    /// Model id override for the provider.
    #[arg(short = 'm', long)]
    model: Option<String>,

    #[command(flatten)]
    routing: RoutingArgs,

    #[command(flatten)]
    tools: ToolArgs,

    /// Session root; defaults to RAMHARNESS_HOME/ram-events.
    #[arg(long)]
    root: Option<PathBuf>,

    /// Workspace recorded in diagnostics.
    #[arg(long)]
    workspace: Option<PathBuf>,

    /// Also read and write this folder besides the workspace; repeatable.
    /// Its git internals, `.env` and startup files stay protected.
    #[arg(long = "add-dir", value_name = "DIR")]
    add_dirs: Vec<PathBuf>,

    /// Run the Setup hooks (matcher `init`) before the prompt.
    #[arg(long, conflicts_with = "maintenance")]
    init: bool,

    /// Run the Setup hooks (`init`) and the SessionStart `startup` hooks,
    /// then exit without a prompt.
    #[arg(long, conflicts_with_all = ["init", "maintenance"])]
    init_only: bool,

    /// Run the Setup hooks (matcher `maintenance`) before the prompt.
    #[arg(long)]
    maintenance: bool,

    /// Work in a new git worktree made from HEAD, on branch
    /// `ramharness/<NAME>` (default: the session id). An unchanged worktree is
    /// removed at the end; a changed one is kept and reported.
    #[arg(
        long,
        value_name = "NAME",
        num_args = 0..=1,
        default_missing_value = "",
        conflicts_with = "resume"
    )]
    worktree: Option<String>,

    /// A harness variant: profile changes as data (ADR 0024).
    #[arg(long, value_name = "FILE")]
    variant: Option<PathBuf>,

    /// The provider used when neither --provider nor a routing file names
    /// one (`exec` uses raminfer).
    #[arg(skip)]
    default_provider: Option<&'static str>,
}

/// Flags that turn the prompt into a goal: work goes on until it is done.
#[derive(Debug, Clone, Default, clap::Args)]
struct GoalArgs {
    /// Keep working until this command exits 0 (repeatable) and a second look
    /// at the files finds nothing missing. Runs in the sandbox after each
    /// reply. Exit code 1 when the work could not be finished.
    #[arg(long = "check", value_name = "COMMAND")]
    checks: Vec<String>,

    /// Keep working until this is true, in your own words.
    #[arg(long, value_name = "TEXT")]
    until: Option<String>,

    /// The longest time to work on it, such as 30m, 8h or 2d (default 24h).
    #[arg(long = "for", value_name = "TIME")]
    time: Option<String>,
}

impl GoalArgs {
    /// `prompt` as a `/goal`, when one of the flags is given.
    fn apply(&self, prompt: String) -> anyhow::Result<String> {
        if self.checks.is_empty() && self.until.is_none() && self.time.is_none() {
            return Ok(prompt);
        }
        let mut goal = match ram_agent::goal::Goal::parse(&prompt) {
            Some(typed) => typed.map_err(anyhow::Error::msg)?,
            None => ram_agent::goal::Goal::new(prompt),
        };
        goal.checks.extend(self.checks.iter().cloned());
        goal.until = self.until.clone().or(goal.until);
        if let Some(time) = &self.time {
            goal.limit = ram_agent::goal::duration(time).map_err(anyhow::Error::msg)?;
        }
        Ok(goal.prompt())
    }
}

/// Tool, prompt and step flags shared by `run` and `serve`, in Claude
/// Code's spelling of tool entries (`Bash(git log:*)`, `Read`, `web_fetch`).
#[derive(Debug, Clone, Default, clap::Args)]
pub(crate) struct ToolArgs {
    /// Tools that run without asking: allow rules for this run. Entries are
    /// separated by commas or spaces; repeatable.
    #[arg(long = "allowed-tools", value_name = "ENTRIES")]
    allowed_tools: Vec<String>,

    /// Tools this run may not use. A bare name is taken out of the tool
    /// list; `Bash(rm:*)` denies matching calls.
    #[arg(long = "disallowed-tools", value_name = "ENTRIES")]
    disallowed_tools: Vec<String>,

    /// Text added to the end of the system prompt.
    #[arg(long = "append-system-prompt", value_name = "TEXT")]
    append_system_prompt: Option<String>,

    /// A file whose text is added to the end of the system prompt, after
    /// `--append-system-prompt`; repeatable. For text too long for a command
    /// line (Windows caps one at 32,767 characters).
    #[arg(long = "append-system-prompt-file", value_name = "FILE")]
    append_system_prompt_files: Vec<PathBuf>,

    /// Most model calls in one turn (the profile's step budget).
    #[arg(long = "max-steps", value_name = "N")]
    max_steps: Option<u32>,

    /// The output style (`default`, `explanatory`, `learning` or a style
    /// file's name); overrides the `outputStyle` setting.
    #[arg(long = "output-style", value_name = "NAME")]
    output_style: Option<String>,

    /// How long a reasoning model thinks: off, minimal, low, medium, high, xhigh
    /// or max. A level the model does not take becomes the next lower.
    /// Default: the provider's own.
    #[arg(long, value_name = "LEVEL")]
    effort: Option<String>,

    /// Sampling temperature, 0 to 2. Default: the provider's own.
    #[arg(long, value_name = "NUMBER")]
    temperature: Option<f64>,

    /// Any other setting the provider's API takes, such as `top_p=0.9`;
    /// repeatable. `ramharness models --json` lists them per provider.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    settings: Vec<String>,

    /// `run`: the session ends with this turn's reply.
    #[arg(skip)]
    one_turn: bool,
}

impl ToolArgs {
    /// `--append-system-prompt` and the text of each
    /// `--append-system-prompt-file`, joined by blank lines.
    fn appended_prompt(&self) -> anyhow::Result<Option<String>> {
        let mut parts: Vec<String> = self
            .append_system_prompt
            .iter()
            .filter(|p| !p.trim().is_empty())
            .cloned()
            .collect();
        for path in &self.append_system_prompt_files {
            let text = std::fs::read_to_string(path).map_err(|err| {
                anyhow::anyhow!("--append-system-prompt-file {}: {err}", path.display())
            })?;
            if !text.trim().is_empty() {
                parts.push(text);
            }
        }
        Ok((!parts.is_empty()).then(|| parts.join("\n\n")))
    }

    fn sampling(&self) -> anyhow::Result<ram_agent::sampling::Sampling> {
        let mut given = serde_json::Map::new();
        for entry in &self.settings {
            let (name, value) = entry
                .split_once('=')
                .ok_or_else(|| anyhow::anyhow!("--set {entry}: use NAME=VALUE"))?;
            given.insert(
                name.trim().to_string(),
                ram_agent::sampling::Sampling::typed(value.trim()),
            );
        }
        if let Some(effort) = &self.effort {
            given.insert("effort".to_string(), serde_json::json!(effort));
        }
        if let Some(temperature) = self.temperature {
            given.insert("temperature".to_string(), serde_json::json!(temperature));
        }
        ram_agent::sampling::Sampling::parse(&given).map_err(anyhow::Error::msg)
    }

    fn overrides(&self) -> anyhow::Result<ram_server::provider::SessionOverrides> {
        ram_server::provider::SessionOverrides::from_entries(
            &self.allowed_tools,
            &self.disallowed_tools,
            self.appended_prompt()?,
            self.max_steps,
        )
        .map(|overrides| ram_server::provider::SessionOverrides {
            output_style: self.output_style.clone(),
            one_turn: self.one_turn,
            ..overrides
        })
        .map_err(anyhow::Error::msg)
    }
}

/// Model routing flags shared by `run` and `exec`. A route is `provider`
/// or `provider:model`, such as `openrouter:z-ai/glm-5.3:free`.
#[derive(Debug, Clone, Default, clap::Args)]
pub(crate) struct RoutingArgs {
    /// Model to try when the one before it fails (repeatable, in order).
    #[arg(long = "fallback", value_name = "ROUTE")]
    pub(crate) fallback: Vec<String>,

    /// Model that writes compaction summaries.
    #[arg(long, value_name = "ROUTE")]
    pub(crate) summarizer: Option<String>,

    /// Stronger model a turn moves to after 3 failed tool calls or 12 steps.
    #[arg(long = "escalate-to", value_name = "ROUTE")]
    pub(crate) escalate_to: Option<String>,

    /// Routing file (ADR 0025); default: ~/.ramharness/routing.json when it
    /// exists. Flags win over it.
    #[arg(long = "routing", value_name = "FILE")]
    pub(crate) file: Option<PathBuf>,
}

/// The model a run starts on, its routing and its variant, from the flags,
/// then the routing file, then `default_provider`.
struct Route {
    provider: ProviderSpec,
    routing: ram_server::Routing,
    variant: Option<std::sync::Arc<ram_agent::variant::Variant>>,
}

impl RoutingArgs {
    fn config(&self) -> anyhow::Result<Option<ram_server::RoutingConfig>> {
        let config = match &self.file {
            Some(path) => Some(ram_server::RoutingConfig::load(path)),
            None => ram_server::RoutingConfig::discover().transpose(),
        };
        config.transpose().map_err(|err| anyhow::anyhow!(err))
    }

    fn route(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        variant: Option<&std::path::Path>,
        default_provider: &str,
    ) -> anyhow::Result<Route> {
        let config = self.config()?;
        let parse = |text: &String| ProviderSpec::parse_route(text).map_err(ServerError::from);
        let primary = match (provider, config.as_ref().and_then(|c| c.default.as_ref())) {
            (Some(name), _) => ProviderSpec::parse(name, model),
            (None, Some(route)) => match model {
                Some(model) => ProviderSpec::parse_route(route)
                    .and_then(|spec| ProviderSpec::parse(spec.name(), Some(model))),
                None => ProviderSpec::parse_route(route),
            },
            (None, None) if default_provider.is_empty() => anyhow::bail!(
                "no model is set up. Pick one:\n  \
                 ramharness keys add nvidia          a key from build.nvidia.com; or gemini, openai, openrouter\n  \
                 ramharness chatgpt login            your ChatGPT plan\n  \
                 ramharness providers add            a server of your own\n  \
                 ramharness chat --provider ollama   models on this computer"
            ),
            (None, None) => ProviderSpec::parse(default_provider, model),
        }
        .map_err(ServerError::from)?;
        let empty = ram_server::RoutingConfig::default();
        let file = config.as_ref().unwrap_or(&empty);
        let fallbacks = if self.fallback.is_empty() {
            &file.fallbacks
        } else {
            &self.fallback
        };
        let routing = ram_server::Routing {
            fallbacks: fallbacks.iter().map(parse).collect::<Result<_, _>>()?,
            summarizer: self
                .summarizer
                .as_ref()
                .or(file.summarizer.as_ref())
                .map(parse)
                .transpose()?,
            escalate: self
                .escalate_to
                .as_ref()
                .or(file.escalate_to.as_ref())
                .map(parse)
                .transpose()?,
            models: file
                .models
                .iter()
                .map(|(name, route)| Ok((name.clone(), parse(route)?)))
                .collect::<Result<_, ServerError>>()?,
        };
        let variant_path = variant
            .map(std::path::Path::to_path_buf)
            .or_else(|| file.variant_for(&primary));
        let variant = variant_path
            .as_deref()
            .map(ram_agent::variant::Variant::load)
            .transpose()
            .map_err(|err| anyhow::anyhow!(err))?
            .map(std::sync::Arc::new);
        Ok(Route {
            provider: primary,
            routing,
            variant,
        })
    }
}

#[derive(Debug, clap::Args)]
struct RewindArgs {
    /// Session whose checkpoint to restore.
    #[arg(long)]
    session_id: String,

    /// Checkpoint id from the session's `checkpoint.created` events; the
    /// latest when absent.
    #[arg(long)]
    checkpoint: Option<u64>,

    /// Apply the rewind. Without it, only the plan is printed.
    #[arg(long)]
    yes: bool,

    /// Session root; defaults to RAMHARNESS_HOME/ram-events.
    #[arg(long)]
    root: Option<PathBuf>,

    /// Workspace to restore; defaults to the current directory.
    #[arg(long)]
    workspace: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct ServeArgs {
    /// Serve on stdin/stdout (the default).
    #[arg(long, conflicts_with = "uds")]
    stdio: bool,

    /// Serve on a Unix domain socket (a named pipe path on Windows).
    #[arg(long)]
    uds: Option<PathBuf>,

    /// Provider: echo, raminfer, nim, openai, chatgpt, openrouter, gemini, ollama,
    /// compatible or one you added. Default: the routing file's `default`, else echo.
    #[arg(long)]
    provider: Option<String>,

    /// Agent profile: standard (file tools), minimal (one shell tool) or chat (no tools).
    #[arg(long, default_value = "standard")]
    profile: String,

    /// The model's context window in tokens (default 128000); older tool
    /// outputs are cleared as the context approaches it.
    #[arg(long)]
    context_window: Option<u64>,

    /// Permission mode: read-only, workspace-write or danger-full-access.
    /// Without it the sandbox is the only boundary. Calls the policy marks
    /// "ask" go to connected clients as `approval/request`; unanswered ones
    /// are denied after two minutes. Full access has no sandbox. A client
    /// can only switch a session to a stricter mode than this one, unless
    /// `--any-permission-mode` is given.
    #[arg(long)]
    permission_mode: Option<String>,

    /// Let a client switch a session to any permission mode, full access too:
    /// for an app that starts this server for the person who uses it.
    #[arg(long)]
    any_permission_mode: bool,

    /// The workspace is a folder for chats without a project: in
    /// workspace-write mode, sandboxed commands run without a question as
    /// long as they have no network.
    #[arg(long)]
    no_project: bool,

    /// Do not snapshot the workspace before each turn's first change.
    #[arg(long)]
    no_checkpoints: bool,

    /// Let sandboxed commands, `web_fetch` and `web_search` use the network (off by default).
    #[arg(long)]
    allow_network: bool,

    /// Offer the `computer` tool: screenshots, mouse and keyboard on this
    /// desktop, outside the sandbox (off by default).
    #[arg(long)]
    computer_use: bool,

    /// Offer the `view_image` tool even when the model's name does not say
    /// it takes images.
    #[arg(long)]
    vision: bool,

    /// Plan mode: read the code and reply with a plan; nothing is changed.
    /// Resume the session without `--plan` to carry the plan out.
    #[arg(long)]
    plan: bool,

    /// Trust the workspace: let the agent run commands, hooks, plugins and
    /// MCP servers there. Without it the project's trust is unknown and those
    /// calls are denied. A client passes it once its user trusts the folder.
    #[arg(long)]
    trust_workspace: bool,

    /// Model id override for the provider.
    #[arg(long)]
    model: Option<String>,

    #[command(flatten)]
    routing: RoutingArgs,

    #[command(flatten)]
    tools: ToolArgs,

    /// Session root; defaults to RAMHARNESS_HOME/ram-events.
    #[arg(long)]
    root: Option<PathBuf>,

    /// Workspace recorded in diagnostics.
    #[arg(long)]
    workspace: Option<PathBuf>,

    /// Serve on a TCP socket address (e.g. 127.0.0.1:8765).
    #[arg(long)]
    tcp: Option<std::net::SocketAddr>,

    /// Serve on HTTP, SSE and WebSockets (e.g. 127.0.0.1:8766).
    #[arg(long)]
    http: Option<std::net::SocketAddr>,

    /// Bearer authentication token required for client connections.
    #[arg(long)]
    auth_token: Option<String>,
}

#[derive(Debug, clap::Args)]
struct DoctorArgs {
    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,

    /// Provider to report on; by default the one a session would use.
    #[arg(long)]
    provider: Option<String>,

    /// Model id to report on.
    #[arg(long)]
    model: Option<String>,

    /// Session root; defaults to RAMHARNESS_HOME/ram-events.
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct IndexArgs {
    #[command(subcommand)]
    command: IndexCommand,
}

#[derive(Debug, Subcommand)]
enum IndexCommand {
    /// Index the workspace, updating only changed files.
    Build(IndexBuildArgs),

    /// Print the generation, counters and sizes of an existing index.
    Status(IndexStatusArgs),

    /// Run one hybrid query and print cited results.
    Search(IndexSearchArgs),
}

#[derive(Debug, clap::Args)]
struct IndexCommon {
    /// Workspace root; defaults to the current directory.
    #[arg(long)]
    root: Option<PathBuf>,

    /// Embedding provider: local or nim.
    #[arg(long, default_value = "local")]
    provider: String,

    /// Model id override for the provider.
    #[arg(long)]
    model: Option<String>,

    /// Embedding dimension override for the provider.
    #[arg(long)]
    dimension: Option<usize>,
}

#[derive(Debug, clap::Args)]
struct IndexBuildArgs {
    #[command(flatten)]
    common: IndexCommon,

    /// Largest chunk, in characters.
    #[arg(long, default_value_t = ram_rag::DEFAULT_MAX_CHARS)]
    max_chars: usize,

    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, clap::Args)]
struct IndexStatusArgs {
    #[command(flatten)]
    common: IndexCommon,

    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, clap::Args)]
struct IndexSearchArgs {
    #[command(flatten)]
    common: IndexCommon,

    /// The query text.
    query: String,

    /// Results to return.
    #[arg(long, default_value_t = ram_rag::DEFAULT_LIMIT)]
    limit: usize,

    /// Candidates per retrieval path.
    #[arg(long, default_value_t = ram_rag::DEFAULT_CANDIDATES)]
    candidates: usize,

    /// Restrict to a path prefix, for example `engine/crates/`.
    #[arg(long)]
    path_prefix: Option<String>,

    /// Restrict to a language; repeatable.
    #[arg(long = "language")]
    languages: Vec<String>,

    /// Print one JSON array instead of text.
    #[arg(long)]
    json: bool,
}

/// Stable process exit codes. Documented in `docs/cli.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExitCode {
    Ok = 0,
    Runtime = 1,
    Usage = 2,
    PolicyDenied = 3,
    Cancelled = 4,
    SessionNotFound = 5,
    ProviderUnavailable = 6,
}

/// Adds the command a person leaves out: `ramharness` alone, `ramharness "fix the tests"`,
/// `ramharness -c` and `ramharness --model X "hello"` open the chat, or do the task when this is
/// not a terminal; `-p` always does the task and ends. One plain word stays a command, so that a
/// mistyped one is still named. A script that types nothing gets the help.
fn with_a_command(mut typed: Vec<OsString>, at_a_terminal: bool) -> Vec<OsString> {
    let mut at = 1;
    let text = |at: usize, typed: &[OsString]| {
        typed
            .get(at)
            .map(|word| word.to_string_lossy().into_owned())
    };
    while let Some(word) = text(at, &typed) {
        match word.as_str() {
            "--plugin-dir" => at += 2,
            word if word.starts_with("--plugin-dir=") => at += 1,
            _ => break,
        }
    }
    let command = if at_a_terminal { "chat" } else { "run" };
    match text(at, &typed).as_deref() {
        None if at_a_terminal => typed.push("chat".into()),
        None | Some("-h" | "--help" | "-V" | "--version" | "--") => {}
        Some("-p" | "--print") => typed[at] = "run".into(),
        Some(word) if word.starts_with('-') || word.trim().contains(char::is_whitespace) => {
            typed.insert(at, command.into());
        }
        Some(_) => {}
    }
    typed
}

fn main() -> std::process::ExitCode {
    if let Some(code) = ram_sandbox::door::run_if_asked() {
        return code;
    }
    // clap owns usage errors: help and version print to stdout and exit 0,
    // a malformed command line prints to stderr and exits 2. Both match the
    // documented codes, so parsing happens before the engine starts.
    let at_a_terminal = std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let typed = with_a_command(std::env::args_os().collect(), at_a_terminal);
    let top_cli = match parse_cli(typed) {
        Ok(cli) => cli,
        Err(err) => return clap_exit(&err),
    };
    ram_agent::plugins::set_plugin_dirs(top_cli.plugin_dirs.clone());
    let result = start::run(|| async move {
        match top_cli.command {
            Command::Run(args) => run(args).await?,
            Command::Chat(args) => chat::chat(args).await?,
            Command::Serve(args) => serve(args).await?,
            Command::Version { json } => version(json)?,
            Command::Update { check } => update::run(check).await?,
            Command::Doctor(args) => doctor(args)?,
            Command::Exec(exec_cli) => exec_alias::run(*exec_cli).await?,
            Command::Sessions { limit, json, root } => sessions(limit, json, root).await?,
            Command::Usage {
                days,
                utc_offset,
                json,
                root,
            } => usage::usage(&session_root(root)?, days, utc_offset, json)?,
            Command::Search {
                text,
                words,
                limit,
                json,
                root,
            } => usage::search(
                &session_root(root)?,
                &text.or(words).unwrap_or_default(),
                limit,
                json,
            )?,
            Command::Rewind(args) => rewind(args)?,
            Command::Log {
                session_id,
                full,
                json,
                root,
            } => log(&session_id, full, json, root)?,
            Command::Index(args) => index(args)?,
            Command::VariantCheck { file } => {
                let variant =
                    ram_agent::variant::Variant::load(&file).map_err(|err| anyhow::anyhow!(err))?;
                variant
                    .check_against_host()
                    .map_err(|err| anyhow::anyhow!(err))?;
                println!("{}", serde_json::to_string_pretty(&variant)?);
            }
            Command::Skills(args) => list_skills(&args)?,
            Command::Mcp(args) => match args.action {
                None => list_mcp(&args.list)?,
                Some(McpAction::Login {
                    name,
                    no_browser,
                    list,
                }) => mcp_login(&name, no_browser, &list).await?,
                Some(McpAction::Logout { name, list }) => mcp_logout(&name, &list)?,
                Some(action) => edit_mcp(action)?,
            },
            Command::Connectors(args) => connectors(args)?,
            Command::Hooks(args) => list_hooks(&args)?,
            Command::Commands(args) => list_commands(&args)?,
            Command::Agents(args) => list_agents(&args)?,
            Command::Plugins(args) => match args.action {
                None => list_plugins(&args.list)?,
                Some(action) => edit_plugins(action)?,
            },
            Command::OutputStyles(args) => list_output_styles(&args)?,
            Command::Models { provider, json } => list_models(provider.as_deref(), json).await?,
            Command::Permissions(args) => list_permissions(&args)?,
            Command::Providers { action, json } => providers(action, json)?,
            Command::Keys { action, json } => keys(action, json).await?,
            Command::ChatGpt { action, json } => chatgpt(action, json).await?,
        }
        Ok(())
    });
    match result {
        Ok(()) => std::process::ExitCode::from(ExitCode::Ok as u8),
        Err(err) => {
            eprintln!("ramharness: {err:#}");
            std::process::ExitCode::from(exit_code(&err))
        }
    }
}

/// Parses the command line.
fn parse_cli<I, T>(args: I) -> Result<TopCli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    TopCli::try_parse_from(args)
}

fn clap_exit(err: &clap::Error) -> std::process::ExitCode {
    let code = if err.use_stderr() {
        ExitCode::Usage
    } else {
        ExitCode::Ok
    };
    let _ = err.print();
    std::process::ExitCode::from(code as u8)
}

fn exit_code(err: &anyhow::Error) -> u8 {
    if let Some(server) = err.downcast_ref::<ServerError>() {
        return server_exit_code(server);
    }
    if let Some(core) = err.downcast_ref::<ram_core::CoreError>() {
        return core_exit_code(core);
    }
    if let Some(rag) = err.downcast_ref::<ram_rag::RagError>() {
        return rag_exit_code(rag);
    }
    ExitCode::Runtime as u8
}

fn rag_exit_code(err: &ram_rag::RagError) -> u8 {
    match err {
        ram_rag::RagError::Embedding { .. } | ram_rag::RagError::UnknownProvider(_) => {
            ExitCode::ProviderUnavailable as u8
        }
        _ => ExitCode::Runtime as u8,
    }
}

fn server_exit_code(err: &ServerError) -> u8 {
    match err {
        ServerError::SessionNotFound(_) => ExitCode::SessionNotFound as u8,
        ServerError::ProviderUnavailable { .. } => ExitCode::ProviderUnavailable as u8,
        ServerError::Core(core) => core_exit_code(core),
        _ => ExitCode::Runtime as u8,
    }
}

fn core_exit_code(err: &ram_core::CoreError) -> u8 {
    match err {
        ram_core::CoreError::Cancelled => ExitCode::Cancelled as u8,
        ram_core::CoreError::BudgetExhausted(_) => ExitCode::PolicyDenied as u8,
        _ => ExitCode::Runtime as u8,
    }
}

fn events_root() -> anyhow::Result<PathBuf> {
    Ok(start::home()?.join("ram-events"))
}

fn session_root(override_root: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    match override_root {
        Some(root) => Ok(root),
        None => events_root(),
    }
}

async fn run(mut args: RunArgs) -> anyhow::Result<()> {
    if args.init_only {
        let workspace = match &args.workspace {
            Some(workspace) => workspace.clone(),
            None => std::env::current_dir()?,
        };
        setup_hooks(&args, &workspace).await;
        return Ok(());
    }
    let prompt = exec_alias::prompt(args.prompt.as_deref())?;
    let prompt = std::mem::take(&mut args.goal).apply(prompt)?;
    let is_goal = ram_agent::goal::Goal::parse(&prompt).is_some_and(|goal| goal.is_ok());
    args.prompt = Some(prompt);
    let result = run_turn(args).await?;
    turn_outcome(&result)?;
    let reached = result["message"]
        .as_str()
        .is_some_and(|message| message.contains(ram_agent::goal::DONE));
    if is_goal && !reached {
        anyhow::bail!("the work was not finished; its reply says why");
    }
    Ok(())
}

/// Runs the Setup hooks that `--init`, `--init-only` or `--maintenance`
/// ask for, as Claude Code does: their output is ignored and they cannot
/// stop the run. `--init-only` also runs the SessionStart `startup` hooks.
/// `run` trusts its workspace, so the workspace's hooks run too.
async fn setup_hooks(args: &RunArgs, workspace: &std::path::Path) {
    use ram_agent::hooks::HookEvent;
    let trigger = if args.maintenance {
        "maintenance"
    } else if args.init || args.init_only {
        "init"
    } else {
        return;
    };
    let home = ram_server::provider::user_home();
    let (hooks, notes) = ram_agent::hooks::Hooks::discover(workspace, home.as_deref(), true);
    for note in notes {
        eprintln!("ramharness: hooks: {note}");
    }
    let mut input = json!({ "trigger": trigger });
    if let Some(session_id) = &args.session_id {
        input["session_id"] = json!(session_id);
    }
    if hooks.has(HookEvent::Setup, Some(trigger)) {
        let _ = hooks.run(HookEvent::Setup, Some(trigger), input).await;
        eprintln!("ramharness: Setup hooks ran ({trigger})");
    } else {
        eprintln!("ramharness: no Setup hooks for {trigger}");
    }
    if args.init_only && hooks.has(HookEvent::SessionStart, Some("startup")) {
        let _ = hooks
            .run(
                HookEvent::SessionStart,
                Some("startup"),
                json!({ "source": "startup" }),
            )
            .await;
    }
}

/// Runs one turn through the session actor, prints it and returns the turn's
/// result object. `run` and the `exec` alias share it.
async fn run_turn(mut args: RunArgs) -> anyhow::Result<Value> {
    args.tools.one_turn = true;
    let root = session_root(args.root.take())?;
    let workspace = match args.workspace.take() {
        Some(workspace) => workspace,
        None => std::env::current_dir()?,
    };
    if args.continue_last {
        let last = recent::last(&root, &workspace).ok_or_else(|| {
            anyhow::anyhow!(
                "--continue: no earlier `run` session in {}",
                workspace.display()
            )
        })?;
        args.session_id = Some(last);
        args.resume = true;
    }
    let (recent_root, recent_key) = (root.clone(), workspace.clone());
    let worktree = match &args.worktree {
        Some(name) => {
            let name = if name.is_empty() {
                args.session_id.clone().unwrap_or_else(|| {
                    let millis = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_millis())
                        .unwrap_or_default();
                    format!("run-{millis}")
                })
            } else {
                name.clone()
            };
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                anyhow::bail!("--worktree NAME may hold only letters, digits, '-' and '_'");
            }
            // `run` trusts its workspace, so its hooks may make the worktree.
            let (hooks, _) = ram_agent::hooks::Hooks::discover(
                &workspace,
                ram_server::provider::user_home().as_deref(),
                true,
            );
            let tree = ram_server::worktree::create_with_hooks(
                &hooks,
                workspace.clone(),
                root.join("worktrees"),
                name,
            )
            .await
            .map_err(|err| anyhow::anyhow!("--worktree: {err}"))?;
            if tree.branch.is_empty() {
                eprintln!("ramharness: working in worktree {}", tree.path.display());
            } else {
                eprintln!(
                    "ramharness: working in worktree {} (branch {})",
                    tree.path.display(),
                    tree.branch
                );
            }
            Some((tree, hooks))
        }
        None => None,
    };
    let workspace = worktree
        .as_ref()
        .map_or(workspace, |(tree, _)| tree.workspace.clone());
    setup_hooks(&args, &workspace).await;
    // Ask on the terminal only when someone is there to answer: the
    // permission mode's questions, or an `ask` rule from settings.
    let approver: Option<std::sync::Arc<dyn ram_agent::Approver>> = (!args.json
        && std::io::IsTerminal::is_terminal(&std::io::stdin()))
    .then(|| std::sync::Arc::new(ram_agent::approval::TerminalApprover) as _);
    let server = server_for(&args, root, workspace, approver)?;
    let printer = Printer::new(args.json).with_display(server.config().workspace.as_path());

    let session_id = if args.resume {
        let session_id = args
            .session_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("--resume needs --session-id"))?;
        let info = server
            .handle(
                "session/resume",
                Some(json!({ "session_id": session_id })),
                &printer,
            )
            .await?;
        printer.session(&info, true);
        session_id
    } else {
        let mut params = serde_json::Map::new();
        if let Some(session_id) = &args.session_id {
            params.insert("session_id".to_string(), json!(session_id));
        }
        let info = server
            .handle("session/start", Some(Value::Object(params)), &printer)
            .await?;
        let session_id = info["session_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("server returned no session id"))?
            .to_string();
        printer.session(&info, false);
        session_id
    };

    // A worktree session belongs to its worktree, not the workspace.
    if worktree.is_none()
        && let Err(err) = recent::record(&recent_root, &recent_key, &session_id)
    {
        eprintln!("ramharness: could not note the session for --continue: {err}");
    }
    let outcome = server
        .handle(
            "session/prompt",
            Some(json!({ "session_id": session_id, "prompt": args.prompt.clone().unwrap_or_default() })),
            &printer,
        )
        .await;
    let end = server
        .handle(
            "session/end",
            Some(json!({ "session_id": session_id })),
            &NullNotifier,
        )
        .await;
    server.shutdown().await;
    let mut result = outcome?;
    if let Some((tree, hooks)) = worktree {
        let note = tree.finish_with_hooks(&hooks).await;
        eprintln!("ramharness: {note}");
        if let Some(object) = result.as_object_mut() {
            object.insert("worktree".to_string(), json!(note));
        }
    }
    if end.is_err() {
        // The turn already finished; a failed end only means the actor stopped
        // on its own, which the log records.
        eprintln!("ramharness: session did not end cleanly");
    }
    printer.finish(&result);
    if args.plan && !args.json {
        eprintln!(
            "ramharness: plan mode changed nothing. To carry the plan out: ramharness run --resume --session-id {session_id} \"go ahead\""
        );
    }
    Ok(result)
}

/// The server `run` and `chat` use: the route, permission mode and
/// options from the command line, for a workspace `run` was started in
/// (starting there is the trust decision; see ServerConfig::trust).
fn server_for(
    args: &RunArgs,
    root: PathBuf,
    workspace: PathBuf,
    approver: Option<std::sync::Arc<dyn ram_agent::Approver>>,
) -> anyhow::Result<Server> {
    let Route {
        provider,
        routing,
        variant,
    } = args.routing.route(
        args.provider.as_deref(),
        args.model.as_deref(),
        args.variant.as_deref(),
        match args.default_provider {
            Some(name) => name,
            None => ProviderSpec::first_ready().map_or("", |spec| spec.name()),
        },
    )?;
    let mode = permission_mode(args.permission_mode.as_deref())?;
    let mut config = ServerConfig::new(root, workspace)
        .with_provider(provider)
        .with_profile(args.profile.clone())
        .with_context_window(args.context_window)
        .with_permissions(mode, approver)
        .with_any_permission_mode(true) // the person at this terminal decides
        .with_trust(ram_policy::ProjectTrust::Trusted)
        .with_routing(routing)
        .with_variant(variant)
        .with_checkpoints(!args.no_checkpoints)
        .with_monitors(true)
        .with_network(args.allow_network)
        .with_computer_use(args.computer_use)
        .with_added_dirs(args.add_dirs.clone())
        .with_vision(args.vision)
        .with_sight(sight_store())
        .with_plan_mode(args.plan)
        .with_overrides(args.tools.overrides()?)
        .with_sampling(args.tools.sampling()?);
    if let Some(managed) = load_managed_policy_from_env()? {
        config = config.with_managed_policy(managed);
    }
    Ok(Server::new(config)?)
}

/// Loads a signed managed organization policy when `RAMHARNESS_MANAGED_POLICY`
/// is set. Fails closed if the signing key is missing or verification fails.
fn load_managed_policy_from_env() -> anyhow::Result<Option<ram_policy::VerifiedManagedPolicy>> {
    let Ok(path) = std::env::var("RAMHARNESS_MANAGED_POLICY") else {
        return Ok(None);
    };
    if path.trim().is_empty() {
        return Ok(None);
    }
    let key_b64 = std::env::var("RAMHARNESS_MANAGED_POLICY_KEY").map_err(|_| {
        anyhow::anyhow!(
            "RAMHARNESS_MANAGED_POLICY is set, so RAMHARNESS_MANAGED_POLICY_KEY (base64 Ed25519 public key) is required"
        )
    })?;
    let key_id = std::env::var("RAMHARNESS_MANAGED_POLICY_KEY_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "default".to_string());
    let mut store = ram_policy::ManagedPolicyTrustStore::new();
    store
        .insert_base64(key_id, &key_b64)
        .map_err(|err| anyhow::anyhow!("invalid managed policy key: {err}"))?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    let policy = ram_policy::VerifiedManagedPolicy::load_file(
        std::path::Path::new(&path),
        &store,
        ram_policy::OwnershipPolicy::RequireSystemOwned,
        now_ms,
    )
    .map_err(|err| anyhow::anyhow!("managed policy rejected: {err}"))?;
    Ok(Some(policy))
}

fn list_workspace(args: &ListArgs) -> anyhow::Result<PathBuf> {
    let workspace = match &args.workspace {
        Some(workspace) => workspace.clone(),
        None => std::env::current_dir()?,
    };
    if !workspace.is_dir() {
        anyhow::bail!("workspace {} is not a folder", workspace.display());
    }
    Ok(workspace)
}

/// Up to the first full stop, for a list; `--json` has all of it.
fn first_sentence(text: &str) -> &str {
    text.find(". ").map_or(text, |end| &text[..=end])
}

fn list_skills(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let skills = ram_agent::skills::Skills::discover(&workspace, home.as_deref());
    if args.json {
        let list: Vec<Value> = skills
            .list()
            .iter()
            .map(|skill| {
                json!({
                    "name": skill.name,
                    "description": skill.description,
                    "dir": skill.dir.display().to_string(),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "skills": list }))?
        );
    } else if skills.is_empty() {
        println!(
            "no skills (searched .ramharness/skills, .claude/skills and .agents/skills in the workspace and the home folder)"
        );
    } else {
        for skill in skills.list() {
            println!("{}  {}", skill.name, first_sentence(&skill.description));
            println!("    {}", skill.dir.display());
        }
    }
    Ok(())
}

fn list_mcp(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    // `run` trusts the folder it starts in, so list what it would load.
    let (servers, skipped) = ram_mcp::discover(&workspace, home.as_deref(), true);
    let signed_in = |server: &ram_mcp::ServerConfig, url: &str| {
        (server.auth_dir.as_ref())
            .is_some_and(|dir| ram_mcp::auth::FileStore::new(dir, url).exists())
    };
    if args.json {
        let list: Vec<Value> = servers
            .iter()
            .map(|server| {
                // Values can be secrets: env and headers list names only.
                match &server.url {
                    Some(url) => json!({
                        "name": server.name,
                        "transport": "http",
                        "url": url,
                        "signed_in": signed_in(server, url),
                        "headers": server.headers.keys().collect::<Vec<_>>(),
                        "source": server.source.display().to_string(),
                    }),
                    None => json!({
                        "name": server.name,
                        "transport": "stdio",
                        "command": server.command,
                        "args": server.args,
                        "env": server.env.keys().collect::<Vec<_>>(),
                        "source": server.source.display().to_string(),
                    }),
                }
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "servers": list, "skipped": skipped }))?
        );
        return Ok(());
    }
    if servers.is_empty() && skipped.is_empty() {
        println!(
            "no MCP servers (searched .ramharness/mcp.json and .mcp.json in the workspace, ~/.ramharness/mcp.json)"
        );
    }
    for server in &servers {
        match &server.url {
            Some(url) => {
                println!(
                    "{}  {url} (http{})",
                    server.name,
                    if signed_in(server, url) {
                        ", signed in"
                    } else {
                        ""
                    }
                );
            }
            None => println!(
                "{}  {} {}",
                server.name,
                server.command,
                server.args.join(" ")
            ),
        }
        println!("    from {}", server.source.display());
    }
    for note in &skipped {
        println!("skipped: {note}");
    }
    Ok(())
}

/// The HTTP server `name` as `run` would load it here, and its token folder.
fn http_server(name: &str, args: &ListArgs) -> anyhow::Result<(String, PathBuf)> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let (servers, _) = ram_mcp::discover(&workspace, home.as_deref(), true);
    let server = servers
        .into_iter()
        .find(|server| server.name == name)
        .ok_or_else(|| anyhow::anyhow!("no MCP server named {name} (see `ramharness mcp`)"))?;
    let url = server
        .url
        .ok_or_else(|| anyhow::anyhow!("{name} is a stdio server; only HTTP servers sign in"))?;
    let dir = server
        .auth_dir
        .ok_or_else(|| anyhow::anyhow!("no home folder (set RAMHARNESS_USER_HOME)"))?;
    Ok((url, dir))
}

/// Sends the user to a sign-in page.
fn send_to(name: &str, address: &str, no_browser: bool) {
    eprintln!("Sign in to {name} at:\n\n  {address}\n");
    if !no_browser && webbrowser::open(address).is_err() {
        eprintln!("(could not open a browser; open the address yourself)");
    }
    eprintln!("Waiting for the browser (five minutes)...");
}

async fn mcp_login(name: &str, no_browser: bool, args: &ListArgs) -> anyhow::Result<()> {
    let (url, dir) = http_server(name, args)?;
    let open = |address: &str| send_to(name, address, no_browser);
    match ram_mcp::auth::login(&url, &dir, &open)
        .await
        .map_err(|err| anyhow::anyhow!(err))?
    {
        ram_mcp::auth::LoginOutcome::SignedIn(path) => {
            println!("Signed in to {name}; tokens saved in {}", path.display());
        }
        ram_mcp::auth::LoginOutcome::NotNeeded => {
            println!("{name} does not ask for authorization; nothing to do");
        }
    }
    Ok(())
}

fn mcp_logout(name: &str, args: &ListArgs) -> anyhow::Result<()> {
    let (url, dir) = http_server(name, args)?;
    if ram_mcp::auth::logout(&url, &dir)? {
        println!("Signed out of {name}");
    } else {
        println!("{name} had no saved sign-in");
    }
    Ok(())
}

/// Adds or removes a server in the user's `~/.ramharness/mcp.json`, keeping
/// the file's other entries and fields. Workspace files are never written:
/// they are the project's to edit.
/// Whether `program` is on PATH (with Windows' executable extensions).
fn on_path(program: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let names: Vec<String> = if cfg!(windows) {
        ["", ".exe", ".cmd", ".bat"]
            .iter()
            .map(|ext| format!("{program}{ext}"))
            .collect()
    } else {
        vec![program.to_string()]
    };
    std::env::split_paths(&paths).any(|dir| names.iter().any(|name| dir.join(name).is_file()))
}

fn connectors(args: ConnectorsArgs) -> anyhow::Result<()> {
    use ram_mcp::directory;
    let find = |name: &str| {
        directory::find(name).ok_or_else(|| {
            let names: Vec<String> = directory::catalog().into_iter().map(|c| c.name).collect();
            anyhow::anyhow!(
                "no connector {name:?}; the directory has: {}",
                names.join(", ")
            )
        })
    };
    match args.action {
        None => {
            let workspace = list_workspace(&args.list)?;
            let home = ram_server::provider::user_home();
            let (servers, _) = ram_mcp::discover(&workspace, home.as_deref(), true);
            let added = |name: &str| servers.iter().any(|server| server.name == name);
            let catalog = directory::catalog();
            if args.list.json {
                let list: Vec<Value> = catalog
                    .iter()
                    .map(|c| {
                        json!({
                            "name": c.name, "title": c.title, "category": c.category,
                            "description": c.description, "auth": c.auth,
                            "transport": if c.url.is_some() { "http" } else { "stdio" },
                            "requires": c.requires, "docs": c.docs, "added": added(&c.name),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                for c in &catalog {
                    println!(
                        "{:<12} {:<10} {}{}",
                        c.name,
                        c.category,
                        c.description,
                        if added(&c.name) { "  [added]" } else { "" }
                    );
                }
                println!("\nAdd one with `ramharness connectors add <name>`; details with `show`.");
            }
        }
        Some(ConnectorAction::Show { name }) => {
            let c = find(&name)?;
            println!("{} ({})\n{}", c.title, c.name, c.description);
            match (&c.url, &c.command) {
                (Some(url), _) => println!("connects to: {url} (Streamable HTTP)"),
                (None, Some(command)) => println!("runs: {command} {}", c.args.join(" ")),
                (None, None) => {}
            }
            println!(
                "sign-in: {}",
                if c.auth == "oauth" {
                    "OAuth, with `ramharness mcp login`"
                } else {
                    "none"
                }
            );
            if let Some(program) = &c.requires {
                let found = if on_path(program) {
                    "found"
                } else {
                    "not found on PATH"
                };
                println!("needs: {program} ({found})");
            }
            if let Some(note) = &c.note {
                println!("note: {note}");
            }
            println!("docs: {}", c.docs);
        }
        Some(ConnectorAction::Add { name, path }) => {
            let c = find(&name)?;
            let path = match path {
                Some(path) => Some(
                    std::path::absolute(&path)
                        .map_err(|err| anyhow::anyhow!("--path {}: {err}", path.display()))?,
                ),
                None => None,
            };
            if let Some(path) = &path
                && !path.is_dir()
            {
                anyhow::bail!("--path {} is not a folder", path.display());
            }
            let shown = path.as_ref().map(|p| p.to_string_lossy().into_owned());
            let entry = c
                .entry(shown.as_deref())
                .map_err(|err| anyhow::anyhow!(err))?;
            let command: Vec<String> = match entry.get("command").and_then(Value::as_str) {
                Some(program) => std::iter::once(program.to_string())
                    .chain(
                        entry["args"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string),
                    )
                    .collect(),
                None => Vec::new(),
            };
            edit_mcp(McpAction::Add {
                name: c.name.clone(),
                url: c.url.clone(),
                headers: Vec::new(),
                env: Vec::new(),
                command,
            })?;
            if let Some(program) = &c.requires
                && !on_path(program)
            {
                eprintln!("ramharness: note: {name} runs `{program}`, which is not on PATH yet");
            }
            if c.auth == "oauth" {
                println!("next: sign in with `ramharness mcp login {name}`");
            }
            if let Some(note) = &c.note {
                println!("note: {note}");
            }
        }
        Some(ConnectorAction::Remove { name }) => edit_mcp(McpAction::Remove { name })?,
    }
    Ok(())
}

fn edit_mcp(action: McpAction) -> anyhow::Result<()> {
    let home = ram_server::provider::user_home()
        .ok_or_else(|| anyhow::anyhow!("no home folder (set RAMHARNESS_USER_HOME)"))?;
    let path = home.join(".ramharness").join("mcp.json");
    let mut config: Value = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|err| anyhow::anyhow!("{} is not valid JSON: {err}", path.display()))?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(anyhow::anyhow!("cannot read {}: {err}", path.display())),
    };
    if !config.is_object() {
        anyhow::bail!("{} must hold a JSON object", path.display());
    }
    if !config["mcpServers"].is_object() {
        config["mcpServers"] = json!({});
    }
    let message = match action {
        McpAction::Add {
            name,
            url,
            headers,
            env,
            command,
        } => {
            let entry = match url {
                Some(url) => {
                    let mut map = serde_json::Map::new();
                    for header in headers {
                        let (key, value) = header.split_once(':').ok_or_else(|| {
                            anyhow::anyhow!("--header {header:?}: write it as `Name: value`")
                        })?;
                        map.insert(key.trim().to_string(), json!(value.trim()));
                    }
                    json!({"type": "http", "url": url, "headers": map})
                }
                None => {
                    let Some((program, args)) = command.split_first() else {
                        anyhow::bail!("give the server's command after `--`, or --url");
                    };
                    let mut map = serde_json::Map::new();
                    for pair in env {
                        let (key, value) = pair.split_once('=').ok_or_else(|| {
                            anyhow::anyhow!("--env {pair:?}: write it as KEY=value")
                        })?;
                        map.insert(key.to_string(), json!(value));
                    }
                    json!({"command": program, "args": args, "env": map})
                }
            };
            // The same checks discovery applies, before anything is written.
            let check = json!({"mcpServers": {name.clone(): &entry}});
            let probe = tempfile_dir()?;
            std::fs::create_dir_all(probe.join(".ramharness"))?;
            std::fs::write(
                probe.join(".ramharness").join("mcp.json"),
                check.to_string(),
            )?;
            let (_, skipped) = ram_mcp::discover(&probe.join("none"), Some(&probe), false);
            let _ = std::fs::remove_dir_all(&probe);
            if let Some(reason) = skipped.first() {
                // A variable can be set later, in the shell that runs ramharness.
                if reason.contains("which is not set") {
                    eprintln!("ramharness: note: {reason}; set it before a session starts");
                } else {
                    anyhow::bail!("not added: {reason}");
                }
            }
            let replaced = config["mcpServers"].get(&name).is_some();
            config["mcpServers"][&name] = entry;
            if replaced {
                format!("replaced MCP server {name} in {}", path.display())
            } else {
                format!("added MCP server {name} to {}", path.display())
            }
        }
        McpAction::Remove { name } => {
            let servers = config["mcpServers"]
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("mcpServers is not an object"))?;
            if servers.remove(&name).is_none() {
                anyhow::bail!("no MCP server {name} in {}", path.display());
            }
            format!("removed MCP server {name} from {}", path.display())
        }
        McpAction::Login { .. } | McpAction::Logout { .. } => {
            unreachable!("handled before edit_mcp")
        }
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&config)? + "\n")?;
    println!("{message}");
    Ok(())
}

/// A fresh scratch folder under the system temp folder.
fn tempfile_dir() -> anyhow::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "ramharness-mcp-check-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// `ramharness models`: what each configured provider offers.
async fn list_models(provider: Option<&str>, json: bool) -> anyhow::Result<()> {
    let catalog = ram_server::provider::catalog::catalog(provider)
        .await
        .map_err(ServerError::from)?;
    if json {
        println!("{catalog}");
        return Ok(());
    }
    for entry in catalog["providers"].as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default();
        for end in entry["refused"].as_array().into_iter().flatten() {
            println!(
                "{name}: does not accept the key ending in {}",
                end.as_str().unwrap_or_default()
            );
        }
        if entry["configured"] == false {
            match entry["name"].as_str() {
                Some("chatgpt") => println!("{name}: not signed in (`ramharness chatgpt login`)"),
                Some("nim") => println!("{name}: no key (`ramharness keys add nvidia`)"),
                _ => println!("{name}: no key (`ramharness keys add {name}`)"),
            }
        } else if let Some(error) = entry["error"].as_str() {
            println!("{name}: {error}");
        } else {
            let models = entry["models"].as_array().cloned().unwrap_or_default();
            println!("{name}: {} models", models.len());
            for model in models {
                println!("  {name}:{}", model["id"].as_str().unwrap_or_default());
            }
        }
    }
    Ok(())
}

fn list_output_styles(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let styles = ram_agent::output_style::discover(&workspace, home.as_deref());
    let selected = ram_agent::output_style::selected(&workspace, home.as_deref());
    let active = selected
        .as_deref()
        .and_then(|name| ram_agent::output_style::find(&styles, name))
        .map_or(ram_agent::output_style::DEFAULT_STYLE, |style| {
            style.name.as_str()
        })
        .to_string();
    if args.json {
        let list: Vec<Value> = styles
            .iter()
            .map(|style| {
                json!({
                    "name": style.name,
                    "description": style.description,
                    "keep_coding_instructions": style.keep_coding_instructions,
                    "source": style.source,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({ "styles": list, "selected": active, "setting": selected })
            )?
        );
        return Ok(());
    }
    for style in &styles {
        let mark = if style.name.eq_ignore_ascii_case(&active) {
            "*"
        } else {
            " "
        };
        println!(
            "{mark} {}  {}  ({})",
            style.name, style.description, style.source
        );
    }
    if let Some(name) = selected
        && ram_agent::output_style::find(&styles, &name).is_none()
    {
        println!("the outputStyle setting names {name:?}, which was not found");
    }
    Ok(())
}

fn providers(action: Option<ProviderAction>, json: bool) -> anyhow::Result<()> {
    use ram_server::provider::custom;
    let home = ram_server::provider::user_home()
        .ok_or_else(|| anyhow::anyhow!("no home folder (set RAMHARNESS_USER_HOME)"))?;
    let variable = |name: &str, own: &custom::Custom| {
        own.key_env
            .clone()
            .unwrap_or_else(|| custom::key_variable(name))
    };
    match action {
        Some(ProviderAction::Add {
            name,
            url,
            title,
            key_env,
            models,
        }) => {
            let own = custom::Custom {
                title,
                base_url: url,
                key_env,
                models,
            };
            let key = variable(&name, &own);
            custom::put(&home, &name, own).map_err(anyhow::Error::msg)?;
            println!(
                "added {name}. If it needs a key: `ramharness keys add {name}`, or set {key}. \
                 `ramharness models {name}` lists its models"
            );
        }
        Some(ProviderAction::Remove { name }) => {
            if !custom::remove(&home, &name).map_err(anyhow::Error::msg)? {
                anyhow::bail!("no provider named {name} was added");
            }
            println!("removed {name}");
        }
        None => {
            let all = custom::load(&home).map_err(anyhow::Error::msg)?;
            if json {
                let list: Vec<Value> = all
                    .iter()
                    .map(|(name, own)| {
                        json!({
                            "name": name,
                            "title": own.title.as_deref().unwrap_or(name),
                            "base_url": own.base_url,
                            "key_env": variable(name, own),
                            "models": own.models,
                        })
                    })
                    .collect();
                println!("{}", json!({ "providers": list }));
                return Ok(());
            }
            if all.is_empty() {
                println!("none yet: ramharness providers add NAME --url https://…/v1");
            }
            for (name, own) in &all {
                println!("{name}  {}  (key: {})", own.base_url, variable(name, own));
            }
        }
    }
    Ok(())
}

/// What people call a provider: `nvidia` for `NVIDIA_API_KEY`.
fn known_as(name: &str, variable: &str) -> String {
    match variable.strip_suffix("_API_KEY") {
        Some(word) if !word.contains('_') => word.to_ascii_lowercase(),
        _ => name.to_string(),
    }
}

/// The provider people mean by `text`, and the variable of its key.
fn key_of(text: &str) -> anyhow::Result<(&'static str, &'static str)> {
    use ram_server::web_search::KEYED;
    let all = ram_server::provider::with_keys();
    let said = text.to_ascii_lowercase();
    all.iter()
        .find(|(name, variable)| *name == said || known_as(name, variable) == said)
        .or_else(|| KEYED.iter().find(|(name, _)| *name == said))
        .copied()
        .ok_or_else(|| {
            let names: Vec<String> = all.iter().map(|(name, key)| known_as(name, key)).collect();
            let search: Vec<&str> = KEYED.iter().map(|(name, _)| *name).collect();
            anyhow::anyhow!(
                "no provider {text:?} takes a key; there are {}, and for web search {}",
                names.join(", "),
                search.join(", ")
            )
        })
}

/// A key typed or pasted without showing it, or piped in.
fn ask_key(provider: &str) -> anyhow::Result<String> {
    use crossterm::event::Event;
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEventKind;
    use crossterm::event::KeyModifiers;
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        return Ok(line);
    }
    eprint!("Key for {provider} (paste it; it is not shown): ");
    crossterm::terminal::enable_raw_mode()?;
    let mut key = String::new();
    let typed = loop {
        match crossterm::event::read() {
            Ok(Event::Key(press)) if press.kind != KeyEventKind::Release => match press.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err(anyhow::anyhow!("nothing was saved")),
                KeyCode::Char('c' | 'd') if press.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(anyhow::anyhow!("nothing was saved"));
                }
                KeyCode::Backspace => {
                    key.pop();
                }
                KeyCode::Char(c) => key.push(c),
                _ => {}
            },
            Ok(Event::Paste(text)) => key.push_str(&text),
            Ok(_) => {}
            Err(err) => break Err(err.into()),
        }
    };
    crossterm::terminal::disable_raw_mode()?;
    eprintln!();
    typed.map(|()| key)
}

async fn keys(action: Option<KeyAction>, json: bool) -> anyhow::Result<()> {
    use ram_server::provider::keys;
    use ram_server::web_search::KEYED;
    match action {
        Some(KeyAction::Add { provider }) => {
            let provider = provider.ok_or_else(|| {
                anyhow::anyhow!(
                    "whose key? For example:\n  ramharness keys add nvidia       from build.nvidia.com\n  ramharness keys add gemini       from aistudio.google.com\n  ramharness keys add openai       from platform.openai.com\n  ramharness keys add openrouter   from openrouter.ai\n`ramharness keys` lists them all"
                )
            })?;
            let (name, variable) = key_of(&provider)?;
            let given = ask_key(&provider)?;
            let searches = KEYED.iter().any(|(service, _)| *service == name);
            if !searches {
                let refused = ram_server::provider::catalog::refused_keys(name, &given).await;
                if !refused.is_empty() {
                    anyhow::bail!(
                        "{provider} does not accept this key, so it was not saved. Check that you copied all of it"
                    );
                }
            }
            let count = keys::add(variable, &given).map_err(anyhow::Error::msg)?;
            match count {
                1 if searches => println!("saved. Web search can use {name} now"),
                1 => println!("saved. `ramharness models {name}` lists its models"),
                _ => println!("saved; {provider} has {count} keys now"),
            }
            if keys::in_environment(variable) {
                println!("{variable} is also set in this terminal, and that one is used here");
            }
        }
        Some(KeyAction::Remove { provider, ending }) => {
            let (_, variable) = key_of(&provider)?;
            match keys::remove(variable, ending.as_deref()).map_err(anyhow::Error::msg)? {
                0 => anyhow::bail!("no such key is saved for {provider}"),
                1 => println!("removed the key of {provider}"),
                count => println!("removed {count} keys of {provider}"),
            }
        }
        None | Some(KeyAction::List) => {
            let show = |of: &[(&str, &str)]| -> Vec<Value> {
                of.iter()
                    .map(|(name, variable)| {
                        let saved = keys::saved(variable).unwrap_or_default();
                        let environment = keys::in_environment(variable);
                        let ends: Vec<String> = saved.iter().map(|end| format!("…{end}")).collect();
                        let state = match (environment, ends.is_empty()) {
                            (true, _) => format!("from {variable}"),
                            (false, true) => "none".to_string(),
                            (false, false) => format!("saved: {}", ends.join(", ")),
                        };
                        if !json {
                            println!("{:<12} {state}", known_as(name, variable));
                        }
                        json!({
                            "provider": name,
                            "variable": variable,
                            "saved": saved,
                            "environment": environment,
                        })
                    })
                    .collect()
            };
            let list = show(&ram_server::provider::with_keys());
            if !json {
                println!("\nFor web search, which also works without a key:");
            }
            let search = show(&KEYED);
            if json {
                println!("{}", json!({ "keys": list, "search": search }));
            }
        }
    }
    Ok(())
}

async fn chatgpt(action: Option<ChatGptAction>, json: bool) -> anyhow::Result<()> {
    let home = ram_server::provider::user_home()
        .ok_or_else(|| anyhow::anyhow!("no home folder (set RAMHARNESS_USER_HOME)"))?;
    let chatgpt = ram_server::provider::chatgpt::ChatGpt::new(&home);
    let manage = ram_agent::responses::MANAGE_USAGE;
    match action {
        Some(ChatGptAction::Login { new, no_browser }) => {
            let again = std::sync::atomic::AtomicBool::new(false);
            let open = |address: &str| {
                if again.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    eprintln!("OpenAI refused the first answer. Trying once more:");
                }
                send_to("ChatGPT", address, no_browser);
            };
            let done = chatgpt
                .login(new, &open)
                .await
                .map_err(anyhow::Error::msg)?;
            println!("Signed in to ChatGPT as {}", done.email);
            if done.plan {
                println!(
                    "ramharness now uses your ChatGPT plan for `chatgpt:` models \
                     (`ramharness models chatgpt` lists them). See and limit it at {manage}"
                );
            } else {
                println!(
                    "You did not allow the use of your plan, so its models are off. Run \
                     `ramharness chatgpt login` again to allow it, or use an API key."
                );
            }
        }
        Some(ChatGptAction::Logout) => match chatgpt.logout().await.map_err(anyhow::Error::msg)? {
            None => println!("Signed out of ChatGPT"),
            Some(warning) => println!("{warning}"),
        },
        Some(ChatGptAction::Use { account }) => {
            let email = chatgpt.choose(&account).await.map_err(anyhow::Error::msg)?;
            println!("Using the ChatGPT plan of {email}");
        }
        None => {
            let status = chatgpt.status().map_err(anyhow::Error::msg)?;
            if json {
                println!("{status}");
                return Ok(());
            }
            let accounts = status["accounts"].as_array().cloned().unwrap_or_default();
            if accounts.is_empty() {
                println!("not signed in: ramharness chatgpt login");
            }
            for account in &accounts {
                let state = match (account["signed_in"] == true, account["plan"] == true) {
                    (false, _) => "signed out",
                    (true, false) => "signed in, plan not allowed",
                    (true, true) => "signed in",
                };
                println!(
                    "{} {}  {state}  ({})",
                    if account["active"] == true { "*" } else { " " },
                    account["email"].as_str().unwrap_or_default(),
                    account["id"].as_str().unwrap_or_default(),
                );
            }
            if status["ready"] == true {
                println!("Manage usage: {manage}");
            }
        }
    }
    Ok(())
}

fn edit_plugins(action: PluginAction) -> anyhow::Result<()> {
    let home = ram_server::provider::user_home()
        .ok_or_else(|| anyhow::anyhow!("no home folder (set RAMHARNESS_USER_HOME)"))?;
    let done = match action {
        PluginAction::Look { source, name, json } => {
            let seen = plugin_store::look(&home, &source, name.as_deref())?;
            if json {
                serde_json::to_string_pretty(&seen)?
            } else {
                describe_offers(&seen)
            }
        }
        PluginAction::Add { source, name, seen } => {
            let name = plugin_store::add(&home, &source, name.as_deref(), seen.as_deref())?;
            format!("added {name}; new sessions load it")
        }
        PluginAction::Update { name } => {
            if plugin_store::update(&home, &name)? {
                format!("updated {name}")
            } else {
                format!("{name} is up to date")
            }
        }
        PluginAction::Remove { name } => {
            plugin_store::remove(&home, &name)?;
            format!("removed {name}")
        }
        PluginAction::On { name } => {
            plugin_store::switch(&home, &name, true)?;
            format!("{name} is on for new sessions")
        }
        PluginAction::Off { name } => {
            plugin_store::switch(&home, &name, false)?;
            format!("{name} is off for new sessions")
        }
    };
    println!("{done}");
    Ok(())
}

/// What `plugins look` found, in words.
fn describe_offers(seen: &Value) -> String {
    let mut lines = Vec::new();
    for plugin in seen["plugins"].as_array().into_iter().flatten() {
        lines.push(format!(
            "{}{}  {}",
            plugin["name"].as_str().unwrap_or_default(),
            if plugin["installed"] == true {
                " (added)"
            } else {
                ""
            },
            first_sentence(plugin["description"].as_str().unwrap_or_default()),
        ));
        for (key, what) in [
            ("skills", "skills"),
            ("commands", "commands"),
            ("agents", "subagents"),
            ("hooks", "runs by itself"),
            ("mcp_servers", "servers"),
        ] {
            let names: Vec<&str> = plugin["contents"][key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !names.is_empty() {
                lines.push(format!("    {what}: {}", names.join(", ")));
            }
        }
    }
    lines.join("\n")
}

fn list_plugins(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let (plugins, notes) = ram_agent::plugins::discover_all(home.as_deref());
    let skills = ram_agent::skills::Skills::discover(&workspace, home.as_deref());
    let commands = ram_agent::commands::Commands::discover(&workspace, home.as_deref());
    let agents = ram_agent::agents::discover(&workspace, home.as_deref());
    let (servers, _) = ram_mcp::discover(&workspace, home.as_deref(), false);
    let (monitors, monitor_notes) = ram_agent::monitors::discover(&workspace, home.as_deref());
    let mut notes = notes;
    notes.extend(monitor_notes);
    let list: Vec<Value> = plugins
        .iter()
        .map(|(plugin, on)| {
            let prefix = format!("{}:", plugin.name);
            let server_prefix = format!("plugin_{}_", plugin.name);
            json!({
                "id": plugin.id(),
                "on": on,
                "source": plugin_store::source_of(plugin),
                "name": plugin.name,
                "version": plugin.version,
                "description": plugin.description,
                "root": plugin.root.display().to_string(),
                "skills": skills.list().iter().filter(|s| s.name.starts_with(&prefix)).map(|s| s.name.clone()).collect::<Vec<_>>(),
                "commands": commands.list().iter().filter(|c| c.name.starts_with(&prefix)).map(|c| format!("/{}", c.name)).collect::<Vec<_>>(),
                "agents": agents.iter().filter(|a| a.name.starts_with(&prefix)).map(|a| a.name.clone()).collect::<Vec<_>>(),
                "hooks": plugin.hook_tables().iter().map(|table| table.as_object().map_or(0, serde_json::Map::len)).sum::<usize>(),
                "mcp_servers": servers.iter().filter(|s| s.name.starts_with(&server_prefix)).map(|s| s.name.clone()).collect::<Vec<_>>(),
                "monitors": monitors.iter().filter(|m| m.plugin == plugin.name).map(|m| m.id.clone()).collect::<Vec<_>>(),
                "options": plugin.options.iter().map(|o| (o.key.clone(), Value::String(if o.sensitive { "(set, sensitive)".to_string() } else { o.value.clone() }))).collect::<serde_json::Map<_, _>>(),
            })
        })
        .collect();
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "plugins": list, "skipped": notes }))?
        );
        return Ok(());
    }
    if list.is_empty() {
        println!(
            "no plugins (searched --plugin-dir, ~/.ramharness/plugins and enabledPlugins in ~/.claude/settings.json)"
        );
    }
    for plugin in &list {
        println!(
            "{}{}{}  {}",
            plugin["id"].as_str().unwrap_or_default(),
            plugin["version"]
                .as_str()
                .map(|version| format!(" {version}"))
                .unwrap_or_default(),
            if plugin["on"] == false { " (off)" } else { "" },
            plugin["root"].as_str().unwrap_or_default()
        );
        for key in ["skills", "commands", "agents", "mcp_servers", "monitors"] {
            let names: Vec<&str> = plugin[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !names.is_empty() {
                println!("    {key}: {}", names.join(", "));
            }
        }
        if plugin["hooks"].as_u64().unwrap_or(0) > 0 {
            println!("    hook events: {}", plugin["hooks"]);
        }
        if let Some(options) = plugin["options"].as_object()
            && !options.is_empty()
        {
            let pairs: Vec<String> = options
                .iter()
                .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or_default()))
                .collect();
            println!("    options: {}", pairs.join(", "));
        }
    }
    for note in &notes {
        println!("skipped: {note}");
    }
    Ok(())
}

fn list_agents(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let agents = ram_agent::agents::discover(&workspace, home.as_deref());
    if args.json {
        let list: Vec<Value> = agents
            .iter()
            .map(|agent| {
                json!({
                    "name": agent.name,
                    "description": agent.description,
                    "tools": agent.tools,
                    "disallowed_tools": agent.disallowed_tools,
                    "model": agent.model,
                    "file": agent.file.display().to_string(),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "agents": list }))?
        );
    } else if agents.is_empty() {
        println!(
            "no agents (searched .ramharness/agents and .claude/agents in the workspace and the home folder)"
        );
    } else {
        for agent in &agents {
            let tools = agent
                .tools
                .as_ref()
                .map_or_else(|| "all tools".to_string(), |tools| tools.join(", "));
            println!("{}  {} [{tools}]", agent.name, agent.description);
        }
    }
    Ok(())
}

fn list_commands(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let commands = ram_agent::commands::Commands::discover(&workspace, home.as_deref());
    if args.json {
        let list: Vec<Value> = commands
            .list()
            .iter()
            .map(|command| {
                json!({
                    "name": command.name,
                    "description": command.description,
                    "file": command.file.display().to_string(),
                })
            })
            .chain(
                ram_agent::commands::BUILT_IN
                    .iter()
                    .filter(|built_in| commands.get(built_in.name).is_none())
                    .map(|built_in| {
                        json!({
                            "name": built_in.name,
                            "description": built_in.description,
                            "file": null,
                        })
                    }),
            )
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "commands": list }))?
        );
    } else {
        if commands.list().is_empty() {
            println!(
                "no custom commands (searched .ramharness/commands and .claude/commands in the workspace and the home folder)"
            );
        }
        for command in commands.list() {
            println!("/{}  {}", command.name, command.description);
        }
        for built_in in ram_agent::commands::BUILT_IN {
            if commands.get(built_in.name).is_none() {
                println!("/{}  {} (built-in)", built_in.name, built_in.description);
            }
        }
        println!("/compact [focus]  summarize the conversation so far (built-in)");
    }
    Ok(())
}

fn list_hooks(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let (hooks, notes) = ram_agent::hooks::Hooks::discover(&workspace, home.as_deref(), true);
    let hooks = hooks.describe();
    if args.json {
        let list: Vec<Value> = hooks
            .iter()
            .map(|(event, matcher, command, timeout)| {
                json!({
                    "event": event,
                    "matcher": matcher,
                    "command": command,
                    "timeout_secs": timeout,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "hooks": list, "notes": notes }))?
        );
        return Ok(());
    }
    if hooks.is_empty() && notes.is_empty() {
        println!(
            "no hooks (searched .ramharness/settings.json and settings.local.json in the workspace and the home folder)"
        );
    }
    for (event, matcher, command, timeout) in &hooks {
        let matcher = matcher.as_deref().unwrap_or("*");
        println!("{event} [{matcher}]  {command}  (timeout {timeout}s)");
    }
    for note in &notes {
        println!("note: {note}");
    }
    Ok(())
}

fn list_permissions(args: &ListArgs) -> anyhow::Result<()> {
    let workspace = list_workspace(args)?;
    let home = ram_server::provider::user_home();
    let (rules, notes) = ram_server::provider::permission_rules(&workspace, home.as_deref(), true);
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "rules": rules, "notes": notes }))?
        );
        return Ok(());
    }
    if rules.is_empty() && notes.is_empty() {
        println!(
            "no permission rules (searched .ramharness/settings.json and settings.local.json in the workspace and the home folder)"
        );
    }
    for rule in &rules {
        let mut line = format!(
            "{} {}",
            rule.decision.as_str(),
            rule.tool.as_deref().unwrap_or("*")
        );
        if let Some(tokens) = &rule.command_prefix {
            let tail = if rule.exact { "" } else { " ..." };
            line.push_str(&format!(" `{}{tail}`", tokens.join(" ")));
        }
        if let Some(path) = &rule.path {
            line.push_str(&format!(" {path}"));
        }
        let source = serde_json::to_value(rule.source)?;
        println!("{line}  ({})", source.as_str().unwrap_or("user"));
    }
    for note in &notes {
        println!("note: {note}");
    }
    Ok(())
}

fn turn_outcome(result: &Value) -> anyhow::Result<()> {
    match result["status"].as_str() {
        Some("completed") => Ok(()),
        Some("cancelled") => Err(ServerError::Core(ram_core::CoreError::Cancelled).into()),
        _ => Err(anyhow::anyhow!(
            "turn failed: {}",
            result["error"].as_str().unwrap_or("unknown error")
        )),
    }
}

fn permission_mode(value: Option<&str>) -> anyhow::Result<Option<ram_policy::PermissionMode>> {
    value
        .map(|value| {
            ram_policy::PermissionMode::parse(value).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown permission mode {value:?}; use read-only, workspace-write or danger-full-access"
                )
            })
        })
        .transpose()
}

fn rewind(args: RewindArgs) -> anyhow::Result<()> {
    let root = session_root(args.root)?;
    let workspace = match args.workspace {
        Some(workspace) => workspace,
        None => std::env::current_dir()?,
    };
    let report = ram_server::rewind::rewind(
        &root,
        &workspace,
        &args.session_id,
        args.checkpoint,
        args.yes,
    )
    .map_err(|err| anyhow::anyhow!(err))?;
    println!("checkpoint {}: {}", report.checkpoint_id, report.plan);
    for warning in &report.warnings {
        println!("  cannot undo: {warning}");
    }
    if report.noop {
        println!("nothing to restore: the workspace already matches the checkpoint");
    } else if report.applied {
        println!("restored; the session will see a note about it on its next turn");
    } else {
        println!("not applied; rerun with --yes to restore");
    }
    Ok(())
}

async fn serve(args: ServeArgs) -> anyhow::Result<()> {
    let root = session_root(args.root)?;
    let workspace = match args.workspace {
        Some(workspace) => workspace,
        None => std::env::current_dir()?,
    };
    // It starts without a model too: clients list settings and past sessions.
    let ready = ProviderSpec::first_ready();
    let Route {
        provider,
        routing,
        variant,
    } = args.routing.route(
        args.provider.as_deref(),
        args.model.as_deref(),
        None,
        ready.as_ref().map_or("echo", ProviderSpec::name),
    )?;
    let none = args.provider.is_none() && ready.is_none() && provider == ProviderSpec::Echo;
    let mut config = ServerConfig::new(root, workspace)
        .with_provider(provider)
        .with_no_model(none)
        .with_profile(args.profile.clone())
        .with_context_window(args.context_window)
        .with_permissions(permission_mode(args.permission_mode.as_deref())?, None)
        .with_any_permission_mode(args.any_permission_mode)
        .with_no_project(args.no_project)
        .with_client_approvals(true)
        .with_routing(routing)
        .with_variant(variant)
        .with_checkpoints(!args.no_checkpoints)
        .with_monitors(true)
        .with_network(args.allow_network)
        .with_computer_use(args.computer_use)
        .with_vision(args.vision)
        .with_sight(sight_store())
        .with_plan_mode(args.plan)
        .with_overrides(args.tools.overrides()?)
        .with_sampling(args.tools.sampling()?);
    if args.trust_workspace {
        config = config.with_trust(ram_policy::ProjectTrust::Trusted);
    }
    let auth_token = args
        .auth_token
        .or_else(|| std::env::var("RAMHARNESS_AUTH_TOKEN").ok());
    if let Some(token) = auth_token {
        config = config.with_auth_token(token);
    }
    if let Some(managed) = load_managed_policy_from_env()? {
        config = config.with_managed_policy(managed);
    }
    let server = std::sync::Arc::new(Server::new(config)?);
    // Scheduled jobs outlive the process: their sessions run again here.
    let (resumed, failed) = server.resume_scheduled().await;
    if !resumed.is_empty() {
        eprintln!(
            "ramharness: resumed {} session(s) with scheduled jobs: {}",
            resumed.len(),
            resumed.join(", ")
        );
    }
    for failure in failed {
        eprintln!("ramharness: could not resume a scheduled session: {failure}");
    }
    if let Some(addr) = args.tcp {
        ram_server::transport::serve_tcp_addr(server, addr).await?;
    } else if let Some(addr) = args.http {
        ram_server::transport::serve_http_ws_addr(server, addr).await?;
    } else if let Some(path) = args.uds {
        ram_server::transport::serve_uds(server, path).await?;
    } else {
        ram_server::transport::serve_stdio(server).await?;
    }
    Ok(())
}

fn version(json: bool) -> anyhow::Result<()> {
    if json {
        println!(
            "{}",
            serde_json::to_string(&json!({
                "name": "ramharness",
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL_NAME,
                "schema_version": CURRENT_SCHEMA_VERSION,
                "server": {
                    "name": "ramharness",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }))?
        );
    } else {
        println!("ramharness {}", env!("CARGO_PKG_VERSION"));
        println!("protocol {PROTOCOL_NAME}/{CURRENT_SCHEMA_VERSION}");
        println!("server ramharness {}", env!("CARGO_PKG_VERSION"));
    }
    Ok(())
}

fn doctor(args: DoctorArgs) -> anyhow::Result<()> {
    let root = session_root(args.root)?;
    let workspace = std::env::current_dir()?;
    let routing = RoutingArgs {
        file: None,
        fallback: Vec::new(),
        summarizer: None,
        escalate_to: None,
    };
    let found = routing.route(
        args.provider.as_deref(),
        args.model.as_deref(),
        None,
        ProviderSpec::first_ready().map_or("", |spec| spec.name()),
    );
    // A provider asked for by name has to exist; having none yet is a finding.
    let (provider, none) = match found {
        Ok(route) => (route.provider, None),
        Err(err) if args.provider.is_some() => return Err(err),
        Err(err) => (ProviderSpec::Echo, Some(err.to_string())),
    };
    let config = ServerConfig::new(root, workspace).with_provider(provider);
    let mut report = ram_server::doctor::report(&config, 0);
    if let Some(why) = &none {
        report["provider"] = serde_json::json!({ "configured": false, "error": why });
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "ramharness {} (protocol {}/{})",
        env!("CARGO_PKG_VERSION"),
        PROTOCOL_NAME,
        CURRENT_SCHEMA_VERSION
    );
    println!(
        "sessions {}{}",
        report["paths"]["root"].as_str().unwrap_or("-"),
        if report["paths"]["root_writable"] == true {
            ""
        } else {
            " (cannot be written: sessions are not kept)"
        }
    );
    println!(
        "folder {}",
        report["paths"]["workspace"].as_str().unwrap_or("-")
    );
    match &none {
        Some(why) => println!("model none: {why}"),
        None => println!(
            "model {}:{}{}",
            report["provider"]["name"].as_str().unwrap_or("-"),
            report["provider"]["model"].as_str().unwrap_or("default"),
            if report["provider"]["configured"] == true {
                ""
            } else {
                " (its key is missing)"
            }
        ),
    }
    if let Some(shells) = report["shells"].as_array() {
        for shell in shells {
            // Elsewhere nobody misses the shells of Windows.
            if shell["program"].is_null() && !cfg!(windows) && shell["tool"] != "bash" {
                continue;
            }
            println!(
                "shell {} {}",
                shell["tool"].as_str().unwrap_or("-"),
                shell["program"].as_str().unwrap_or("(not found)")
            );
        }
    }
    println!(
        "sandbox {}{}",
        report["sandbox"]["selected"].as_str().unwrap_or("-"),
        if report["sandbox"]["confined"] == false {
            " (none: commands run with your own rights)"
        } else {
            ""
        }
    );
    Ok(())
}

/// A prompt without the files the desktop app puts after the words.
fn typed_part(prompt: &str) -> &str {
    let end = prompt.find("<attached-file name=");
    prompt[..end.unwrap_or(prompt.len())].trim_end()
}

/// The start of a session's first prompt, on one line: what people know it by.
fn first_prompt(session_dir: &Path) -> Option<String> {
    const SHOWN: usize = 70;
    let replay = replay_session(session_dir, false).ok()?;
    let prompt = replay
        .events
        .iter()
        .filter(|event| event.kind == ram_events::kinds::TURN_STARTED)
        .find_map(|event| (event.payload["typed"].as_str()).or(event.payload["prompt"].as_str()))?;
    let words = typed_part(prompt)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(if words.chars().count() > SHOWN {
        words.chars().take(SHOWN - 1).collect::<String>() + "…"
    } else {
        words
    })
}

/// Where it is kept which models take pictures.
fn sight_store() -> Option<PathBuf> {
    let home = ram_server::provider::user_home()?;
    Some(home.join(".ramharness").join(ram_agent::sight::FILE_NAME))
}

/// `5m ago`, from milliseconds.
fn ago(ms: i64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        ..1 => "now".to_string(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

/// The recent session whose id starts with `start`.
async fn session_named(root: &Path, start: &str) -> anyhow::Result<String> {
    let index = SessionIndex::open(root).await?;
    let rows = index.list_recent(1000).await?;
    index.close().await;
    let mut found = rows
        .into_iter()
        .map(|row| row.session_id)
        .filter(|id| id.starts_with(start));
    let first = found
        .next()
        .ok_or_else(|| anyhow::anyhow!("no session starts with `{start}`"))?;
    if found.next().is_some() {
        anyhow::bail!("more than one session starts with `{start}`; type more of it");
    }
    Ok(first)
}

/// Earlier sessions to go on with, newest first: the id, and when and how
/// each began. Sessions without a prompt are left out.
async fn earlier_sessions(root: &Path, current: &str) -> anyhow::Result<Vec<(String, String)>> {
    let index = SessionIndex::open(root).await?;
    let rows = index.list_recent(200).await?;
    index.close().await;
    let now = chrono::Utc::now().timestamp_millis();
    Ok(rows
        .into_iter()
        .filter(|row| row.session_id != current)
        .filter_map(|row| {
            let title = first_prompt(Path::new(&row.session_dir))?;
            let when = ago(now.saturating_sub(row.updated_at_ms));
            Some((row.session_id, format!("{when:>8}  {title}")))
        })
        .take(50)
        .collect())
}

async fn sessions(limit: u32, json: bool, root: Option<PathBuf>) -> anyhow::Result<()> {
    let root = session_root(root)?;
    if !root.is_dir() {
        if json {
            println!("[]");
        } else {
            println!("no sessions yet ({})", root.display());
        }
        return Ok(());
    }
    let index = SessionIndex::open(&root).await?;
    let mut rows = index.list_recent(limit).await?;
    // A session deleted from the disk has only its row left.
    for row in &rows {
        if !Path::new(&row.session_dir).is_dir() {
            index.delete(&row.session_id).await?;
        }
    }
    index.close().await;
    rows.retain(|row| Path::new(&row.session_dir).is_dir());
    if json {
        let rows: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "session_id": row.session_id,
                    "title": first_prompt(Path::new(&row.session_dir)),
                    "agent_id": row.agent_id,
                    "status": row.status.as_str(),
                    "last_seq": row.last_seq,
                    "event_count": row.event_count,
                    "started_at_ms": row.started_at_ms,
                    "updated_at_ms": row.updated_at_ms,
                    "session_dir": row.session_dir,
                })
            })
            .collect();
        println!("{}", serde_json::to_string(&rows)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!("no sessions yet ({})", root.display());
    }
    let now = chrono::Utc::now().timestamp_millis();
    for row in rows {
        println!(
            "{}  {:>8}  {}",
            row.session_id,
            ago(now.saturating_sub(row.updated_at_ms)),
            first_prompt(Path::new(&row.session_dir)).unwrap_or_else(|| "(no prompt)".to_string()),
        );
    }
    Ok(())
}

fn log(session_id: &str, full: bool, json: bool, root: Option<PathBuf>) -> anyhow::Result<()> {
    validate_session_id(session_id).map_err(|err| anyhow::anyhow!("invalid session id: {err}"))?;
    let root = session_root(root)?;
    let session_dir = root.join(session_id);
    if !session_dir.is_dir() {
        anyhow::bail!(
            "no durable log for session {session_id:?} under {}",
            root.display()
        );
    }
    let replay = replay_session(&session_dir, true)?;
    if json {
        let events: Vec<Value> = replay
            .events
            .iter()
            .map(|event| {
                json!({
                    "seq": event.seq,
                    "kind": event.kind,
                    "recorded_at_ms": event.recorded_at_ms,
                    "payload": event.payload,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string(&json!({
                "session_id": session_id,
                "segments": replay.segments,
                "torn_tail": replay.torn_tail,
                "unclean": replay.was_unclean(),
                "interrupted_items": replay.interrupted_items,
                "interrupted_turns": replay.interrupted_turns,
                "interrupted_tools": replay.interrupted_tools,
                "events": events,
            }))?
        );
        return Ok(());
    }
    println!("session {session_id}");
    println!(
        "events {}  segments {}  torn_tail {}  interrupted_items {}  interrupted_turns {}  interrupted_tools {}",
        replay.events.len(),
        replay.segments,
        replay.torn_tail,
        replay.interrupted_items.len(),
        replay.interrupted_turns.len(),
        replay.interrupted_tools.len()
    );
    for event in &replay.events {
        let payload = if full {
            serde_json::to_string(&event.payload)?
        } else {
            summarize(&event.payload)
        };
        println!("{:>6}  {:<32}  {}", event.seq, event.kind, payload);
    }
    Ok(())
}

fn summarize(payload: &Value) -> String {
    let text = serde_json::to_string(payload).unwrap_or_default();
    if text.chars().count() > 120 {
        let mut short: String = text.chars().take(120).collect();
        short.push_str("...");
        short
    } else {
        text
    }
}

/// Renders engine output for `ramharness run`: streamed text by default, NDJSON
/// with `--json`.
struct Printer {
    json: bool,
    out: Mutex<Box<dyn Write + Send>>,
    streamed: AtomicBool,
    /// The last thing printed was a piece of the answer.
    in_text: AtomicBool,
    /// Since when the model thinks or writes a call, and the second last
    /// shown. Only on a terminal: `None` leaves a log without it.
    busy: Option<Mutex<Option<(std::time::Instant, u64)>>>,
    /// Calls and tokens per `provider:model`, from the `model.call` events.
    models: Mutex<std::collections::BTreeMap<String, (u64, u64)>>,
    /// MessageDisplay hooks for text output (each message once, whole).
    display: Option<std::sync::Arc<chat::display::MessageDisplay>>,
}

impl Printer {
    fn new(json: bool) -> Self {
        Self {
            json,
            out: Mutex::new(Box::new(std::io::stdout())),
            streamed: AtomicBool::new(false),
            in_text: AtomicBool::new(false),
            busy: (!json && std::io::IsTerminal::is_terminal(&std::io::stderr()))
                .then(Mutex::default),
            models: Mutex::default(),
            display: None,
        }
    }

    /// Shows text output through the workspace's MessageDisplay hooks.
    fn with_display(mut self, workspace: &std::path::Path) -> Self {
        if !self.json {
            let home = ram_server::provider::user_home();
            self.display =
                chat::display::MessageDisplay::whole_messages(workspace, home.as_deref(), true);
        }
        self
    }

    fn write_line(&self, value: &Value) {
        let Ok(line) = serde_json::to_string(value) else {
            return;
        };
        let mut out = self
            .out
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }

    fn session(&self, info: &Value, resumed: bool) {
        if !self.json {
            if let Some(notice) = info.get("notice").and_then(Value::as_str) {
                eprintln!("{notice}");
            }
            return;
        }
        let mut line = info.clone();
        line["type"] = json!("session");
        line["resumed"] = json!(resumed);
        self.write_line(&line);
    }

    fn count_model_call(&self, payload: &Value) {
        let model = payload["model"].as_str().unwrap_or("unknown").to_string();
        let tokens = payload["usage"]["total_tokens"].as_u64().unwrap_or(0);
        let mut models = self
            .models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = models.entry(model).or_default();
        entry.0 += 1;
        entry.1 += tokens;
    }

    fn finish(&self, result: &Value) {
        let models = self
            .models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if self.json {
            let mut line = result.clone();
            line["type"] = json!("result");
            if !models.is_empty() {
                line["usage_by_model"] = models
                    .iter()
                    .map(|(model, (calls, tokens))| {
                        (
                            model.clone(),
                            json!({"calls": calls, "total_tokens": tokens}),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>()
                    .into();
            }
            self.write_line(&line);
            return;
        }
        self.clear_busy();
        if self.streamed.load(Ordering::Relaxed) {
            if self.in_text.load(Ordering::Relaxed) {
                println!();
            }
        } else if let Some(message) = result["message"].as_str() {
            println!("{message}");
        }
        // With routing (fallback, escalation) a turn can use several models;
        // say how the tokens split.
        if models.len() > 1 {
            let parts: Vec<String> = models
                .iter()
                .map(|(model, (calls, tokens))| format!("{model} {tokens} tokens in {calls} calls"))
                .collect();
            eprintln!("[tokens] {}", parts.join("; "));
        }
    }
}

impl Notifier for Printer {
    fn send(&self, value: Value) -> NotifyFuture<'_> {
        if self.json {
            self.write_line(&value);
        }
        Box::pin(async { Ok(()) })
    }

    fn notify(&self, method: &str, params: Value) -> NotifyFuture<'_> {
        if method != "event" {
            return Box::pin(async { Ok(()) });
        }
        let session_id = params["session_id"].clone();
        let event = params["event"].clone();
        if let Some(display) = self.display.clone() {
            return Box::pin(async move {
                let id = session_id.as_str().unwrap_or_default().to_string();
                for shown in display.event(&id, event).await {
                    self.show(&session_id, shown);
                }
                Ok(())
            });
        }
        self.show(&session_id, event);
        Box::pin(async { Ok(()) })
    }
}

impl Printer {
    /// Shows that the model is at work, in a line that is written over.
    fn show_busy(&self, what: &str) {
        let Some(busy) = &self.busy else { return };
        let mut busy = busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (since, shown) = busy.get_or_insert_with(|| (std::time::Instant::now(), 0));
        let secs = since.elapsed().as_secs();
        // Two seconds of silence need no word, and a line per second is enough.
        if secs >= 2 && secs != *shown && !self.in_text.load(Ordering::Relaxed) {
            *shown = secs;
            eprint!("\r\x1b[2K  {what}, {secs} s");
        }
    }

    fn clear_busy(&self) {
        let Some(busy) = &self.busy else { return };
        let was = busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if was.is_some_and(|(_, shown)| shown > 0) {
            eprint!("\r\x1b[2K");
        }
    }

    /// Prints one session event: as JSON, or the answer's text on stdout
    /// and tool activity on stderr.
    fn show(&self, session_id: &Value, event: Value) {
        if event["kind"] == ram_events::kinds::MODEL_CALL {
            self.count_model_call(&event["payload"]);
        }
        match event["kind"].as_str().unwrap_or_default() {
            ram_events::kinds::REASONING_DELTA => self.show_busy("Thinking"),
            ram_events::kinds::TOOL_INPUT => self.show_busy("Writing"),
            _ => self.clear_busy(),
        }
        if self.json {
            self.write_line(&json!({
                "type": "event",
                "session_id": session_id,
                "event": event,
            }));
        } else if event["kind"] == ram_events::kinds::ITEM_DELTA
            && let Some(delta) = event["payload"]["delta"].as_str()
        {
            let mut out = self
                .out
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = out.write_all(delta.as_bytes());
            let _ = out.flush();
            self.streamed.store(true, Ordering::Relaxed);
            self.in_text.store(true, Ordering::Relaxed);
        } else if event["kind"] == ram_events::kinds::ITEM_COMPLETED {
            // The next message begins on a line of its own.
            if self.in_text.swap(false, Ordering::Relaxed) {
                let mut out = self
                    .out
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let _ = writeln!(out);
                let _ = out.flush();
            }
        } else if event["kind"] == ram_events::kinds::CONTEXT_NOTE {
            if let Some(said) = chat::ui::goal_note(&event["payload"]) {
                eprintln!("{said}");
            }
        } else if let Some(kind) = event["kind"].as_str()
            && kind.starts_with("tool.")
            && kind != ram_events::kinds::TOOL_INPUT
        {
            // Tool activity goes to stderr so stdout stays the answer.
            let payload = &event["payload"];
            let tool = payload["tool"].as_str().unwrap_or("tool");
            let color = std::io::IsTerminal::is_terminal(&std::io::stderr())
                && std::env::var_os("NO_COLOR").is_none();
            let cols = crossterm::terminal::size().map_or(100, |(cols, _)| usize::from(cols));
            let line = match kind {
                ram_events::kinds::TOOL_STARTED => {
                    let here = std::env::current_dir().unwrap_or_default();
                    let here = here.to_string_lossy();
                    // Text of the answer may stand on the line before.
                    let gap = if self.in_text.swap(false, Ordering::Relaxed) {
                        "\n"
                    } else {
                        ""
                    };
                    let args = &payload["arguments"];
                    let line = chat::ui::tool_line(color, "●", tool, args, &here, cols.max(60));
                    format!("{gap}{line}")
                }
                // That it worked goes without saying.
                ram_events::kinds::TOOL_COMPLETED => return,
                other => {
                    let output = payload["output"].as_str().unwrap_or("");
                    let status = other.trim_start_matches("tool.");
                    let why = chat::ui::tool_summary(tool, output, false).unwrap_or_else(|| {
                        let first = output.lines().next().unwrap_or("");
                        // Outputs often start with their status ("denied: ...").
                        first
                            .strip_prefix(status)
                            .and_then(|rest| rest.strip_prefix(':'))
                            .map_or(first, str::trim_start)
                            .to_string()
                    });
                    format!("  └  {} {status}: {why}", chat::ui::tool_label(tool))
                }
            };
            eprintln!("{line}");
        }
    }
}

fn index(args: IndexArgs) -> anyhow::Result<()> {
    match args.command {
        IndexCommand::Build(args) => index_build(args),
        IndexCommand::Status(args) => index_status(args),
        IndexCommand::Search(args) => index_search(args),
    }
}

fn index_root(root: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    match root {
        Some(root) => Ok(root),
        None => Ok(std::env::current_dir()?),
    }
}

fn index_provider(common: &IndexCommon) -> anyhow::Result<Box<dyn ram_rag::EmbeddingProvider>> {
    Ok(ram_rag::build_provider(
        &common.provider,
        common.model.as_deref(),
        common.dimension,
    )?)
}

fn index_build(args: IndexBuildArgs) -> anyhow::Result<()> {
    let root = index_root(args.common.root.clone())?;
    let provider = index_provider(&args.common)?;
    let mut index = ram_rag::Index::open_or_create(&root, provider.spec())?;
    let loader = ram_rag::Loader::new(&root);
    let report = index.sync(
        &loader,
        provider.as_ref(),
        ram_rag::SyncConfig {
            chunker: ram_rag::ChunkerConfig {
                max_chars: args.max_chars,
                overlap_lines: 0,
            },
            ..ram_rag::SyncConfig::default()
        },
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!("index {} at {}", report.generation, index.path().display());
    println!(
        "files +{} ~{} -{} ={} of {} scanned",
        report.added, report.updated, report.removed, report.unchanged, report.scanned
    );
    println!(
        "chunks {} inserted in {} ms",
        report.inserted_chunks, report.duration_ms
    );
    if !report.skipped.is_empty() {
        println!("skipped {}", report.skipped.len());
        for skipped in report.skipped.iter().take(10) {
            println!("  {} ({})", skipped.path, skipped.reason.as_str());
        }
    }
    Ok(())
}

fn index_status(args: IndexStatusArgs) -> anyhow::Result<()> {
    let root = index_root(args.common.root.clone())?;
    let provider = index_provider(&args.common)?;
    let path = ram_rag::Index::path_for(&root, provider.spec());
    if !path.exists() {
        anyhow::bail!(
            "no index for generation {} at {}; run `ramharness index build`",
            provider.spec().generation(),
            path.display()
        );
    }
    let index = ram_rag::Index::open(&path)?;
    let stats = index.stats()?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&stats)?);
        return Ok(());
    }
    println!("index   {}", stats.path);
    println!("generation {}", stats.generation);
    println!(
        "provider {}:{}:{}",
        stats.provider, stats.model, stats.dimension
    );
    println!("files   {}", stats.files);
    println!("chunks  {}", stats.chunks);
    println!("source  {} bytes", stats.source_bytes);
    println!("database {} bytes", stats.database_bytes);
    Ok(())
}

fn index_search(args: IndexSearchArgs) -> anyhow::Result<()> {
    let root = index_root(args.common.root.clone())?;
    let provider = index_provider(&args.common)?;
    let path = ram_rag::Index::path_for(&root, provider.spec());
    if !path.exists() {
        anyhow::bail!(
            "no index for generation {} at {}; run `ramharness index build`",
            provider.spec().generation(),
            path.display()
        );
    }
    let index = ram_rag::Index::open(&path)?;
    let mut languages = Vec::with_capacity(args.languages.len());
    for name in &args.languages {
        let language = ram_rag::Language::from_name(name)
            .ok_or_else(|| anyhow::anyhow!("unknown language {name:?}"))?;
        languages.push(language);
    }
    let results = index.search(
        provider.as_ref(),
        &args.query,
        &ram_rag::SearchOptions {
            limit: args.limit,
            candidates: args.candidates,
            languages,
            path_prefix: args.path_prefix,
        },
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&results)?);
        return Ok(());
    }
    if results.is_empty() {
        println!("no results");
        return Ok(());
    }
    for result in results {
        println!(
            "{:.4}  {}  {}",
            result.score, result.citation.source, result.citation.hash
        );
        for line in result.text.lines().take(3) {
            println!("    {line}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use pretty_assertions::assert_eq;
    use std::path::Path;

    #[derive(clap::Parser)]
    struct ToolCli {
        #[command(flatten)]
        tools: ToolArgs,
    }

    #[test]
    fn appended_prompt_joins_text_and_files_in_order() {
        use clap::Parser;
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("extra.md");
        std::fs::write(&file, "from the file\n").expect("write");
        let cli = ToolCli::try_parse_from([
            "t".as_ref(),
            "--append-system-prompt".as_ref(),
            "inline".as_ref(),
            "--append-system-prompt-file".as_ref(),
            file.as_os_str(),
        ])
        .expect("parse");
        let joined = cli.tools.appended_prompt().expect("read");
        assert_eq!(
            joined.as_deref().map(str::trim_end),
            Some("inline\n\nfrom the file")
        );

        let none = ToolCli::try_parse_from(["t"]).expect("parse");
        assert_eq!(none.tools.appended_prompt().expect("read"), None);

        let missing = temp.path().join("missing.md");
        let bad = ToolCli::try_parse_from([
            "t".as_ref(),
            "--append-system-prompt-file".as_ref(),
            missing.as_os_str(),
        ])
        .expect("parse");
        assert!(bad.tools.appended_prompt().is_err());
    }

    #[derive(Clone, Default)]
    struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_result_line_splits_tokens_by_model() {
        let captured = Captured::default();
        let printer = Printer {
            json: true,
            out: std::sync::Mutex::new(Box::new(captured.clone())),
            streamed: AtomicBool::new(false),
            in_text: AtomicBool::new(false),
            busy: None,
            models: std::sync::Mutex::default(),
            display: None,
        };
        for (model, tokens) in [("nim:fast", 100), ("nim:strong", 40), ("nim:fast", 20)] {
            let event = json!({"session_id": "s", "event": {"kind": "model.call",
                "payload": {"model": model, "usage": {"total_tokens": tokens}}}});
            // The count is taken when the event arrives; the future is a no-op.
            drop(printer.notify("event", event));
        }
        printer.finish(&json!({"status": "completed", "message": "ok"}));
        let text = String::from_utf8(captured.0.lock().expect("lock").clone()).expect("utf8");
        let result: Value =
            serde_json::from_str(text.lines().last().expect("result line")).expect("json");
        assert_eq!(
            result["usage_by_model"]["nim:fast"],
            json!({"calls": 2, "total_tokens": 120})
        );
        assert_eq!(
            result["usage_by_model"]["nim:strong"],
            json!({"calls": 1, "total_tokens": 40})
        );
    }

    #[test]
    fn parses_the_exec_subcommand() {
        let cli = TopCli::try_parse_from(["ramharness", "exec", "--skip-git-repo-check", "hello"])
            .expect("ramharness exec must parse");
        assert!(matches!(cli.command, Command::Exec(_)));
    }

    #[test]
    fn a_command_left_out_is_added() {
        let typed = |words: &[&str], at_a_terminal| -> String {
            let all = std::iter::once(&"ramharness").chain(words);
            let all = with_a_command(all.map(OsString::from).collect(), at_a_terminal);
            let all: Vec<_> = all[1..].iter().map(|w| w.to_string_lossy()).collect();
            all.join("|")
        };
        for (words, terminal, script) in [
            (&[][..], "chat", ""),
            (
                &["fix the tests"],
                "chat|fix the tests",
                "run|fix the tests",
            ),
            (&["-c", "go on"], "chat|-c|go on", "run|-c|go on"),
            (&["-p", "hello"], "run|hello", "run|hello"),
            (&["-m", "x", "hi"], "chat|-m|x|hi", "run|-m|x|hi"),
            (
                &["--plugin-dir", "a b", "do it"],
                "--plugin-dir|a b|chat|do it",
                "--plugin-dir|a b|run|do it",
            ),
            (&["sesions"], "sesions", "sesions"),
            (&["keys", "add"], "keys|add", "keys|add"),
            (&["--version"], "--version", "--version"),
        ] {
            assert_eq!(typed(words, true), terminal);
            assert_eq!(typed(words, false), script);
        }
        let cli = TopCli::try_parse_from(["ramharness", "run", "-c", "-m", "x", "go on"]);
        assert!(matches!(cli.expect("parses").command, Command::Run(args) if args.continue_last));
    }

    #[test]
    fn parses_run_with_json_and_resume() {
        let cli = TopCli::try_parse_from([
            "ramharness",
            "run",
            "hello",
            "--json",
            "--session-id",
            "s1",
            "--resume",
            "--provider",
            "echo",
        ])
        .expect("ramharness run must parse");
        match cli.command {
            Command::Run(args) => {
                assert_eq!(args.prompt.as_deref(), Some("hello"));
                assert!(args.json);
                assert!(args.resume);
                assert_eq!(args.session_id.as_deref(), Some("s1"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn resume_requires_a_session_id() {
        let err = TopCli::try_parse_from(["ramharness", "run", "hello", "--resume"])
            .expect_err("resume without an id must fail");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn serve_rejects_stdio_and_uds_together() {
        let err = TopCli::try_parse_from([
            "ramharness",
            "serve",
            "--stdio",
            "--uds",
            "C:/temp/ramharness.sock",
        ])
        .expect_err("conflicting transports");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn parses_serve_uds_and_version_json() {
        let cli =
            TopCli::try_parse_from(["ramharness", "serve", "--uds", "C:/temp/ramharness.sock"])
                .expect("serve must parse");
        match cli.command {
            Command::Serve(args) => {
                assert!(!args.stdio);
                assert_eq!(
                    args.uds.as_deref(),
                    Some(Path::new("C:/temp/ramharness.sock"))
                );
            }
            other => panic!("unexpected command: {other:?}"),
        }
        let cli = TopCli::try_parse_from(["ramharness", "version", "--json"]).expect("version");
        assert!(matches!(cli.command, Command::Version { json: true }));
    }

    #[test]
    fn ages_are_short() {
        assert_eq!(ago(30_000), "now");
        assert_eq!(ago(5 * 60_000), "5m ago");
        assert_eq!(ago(3 * 3_600_000), "3h ago");
        assert_eq!(ago(50 * 3_600_000), "2d ago");
    }

    #[test]
    fn parses_doctor_and_sessions() {
        let cli = TopCli::try_parse_from(["ramharness", "doctor", "--json"]).expect("doctor");
        match cli.command {
            Command::Doctor(args) => assert!(args.json),
            other => panic!("unexpected command: {other:?}"),
        }
        let cli = TopCli::try_parse_from(["ramharness", "sessions", "--limit", "5", "--json"])
            .expect("sessions");
        match cli.command {
            Command::Sessions { limit, json, .. } => {
                assert_eq!(limit, 5);
                assert!(json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_log() {
        let cli = TopCli::try_parse_from(["ramharness", "log", "thread-1", "--full", "--json"])
            .expect("ramharness log must parse");
        match cli.command {
            Command::Log {
                session_id,
                full,
                json,
                ..
            } => {
                assert_eq!(session_id, "thread-1");
                assert!(full);
                assert!(json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_the_index_subcommands() {
        let cli = TopCli::try_parse_from([
            "ramharness",
            "index",
            "search",
            "reciprocal rank fusion",
            "--root",
            ".",
            "--provider",
            "local",
            "--limit",
            "5",
            "--language",
            "rust",
            "--json",
        ])
        .expect("ramharness index search must parse");
        match cli.command {
            Command::Index(IndexArgs {
                command: IndexCommand::Search(args),
            }) => {
                assert_eq!(args.query, "reciprocal rank fusion");
                assert_eq!(args.limit, 5);
                assert_eq!(args.languages, vec!["rust".to_string()]);
                assert!(args.json);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TopCli::try_parse_from(["ramharness", "index", "build", "--max-chars", "512"])
            .expect("ramharness index build must parse");
        match cli.command {
            Command::Index(IndexArgs {
                command: IndexCommand::Build(args),
            }) => {
                assert_eq!(args.max_chars, 512);
                assert_eq!(args.common.provider, "local");
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn exit_codes_are_stable() {
        assert_eq!(ExitCode::Ok as u8, 0);
        assert_eq!(ExitCode::Runtime as u8, 1);
        assert_eq!(ExitCode::Usage as u8, 2);
        assert_eq!(ExitCode::PolicyDenied as u8, 3);
        assert_eq!(ExitCode::Cancelled as u8, 4);
        assert_eq!(ExitCode::SessionNotFound as u8, 5);
        assert_eq!(ExitCode::ProviderUnavailable as u8, 6);
    }

    #[test]
    fn server_errors_map_to_documented_exit_codes() {
        let missing = ServerError::SessionNotFound("s".to_string());
        assert_eq!(server_exit_code(&missing), 5);
        let provider = ServerError::ProviderUnavailable {
            provider: "nim".to_string(),
            reason: "no key".to_string(),
        };
        assert_eq!(server_exit_code(&provider), 6);
        let cancelled = ServerError::Core(ram_core::CoreError::Cancelled);
        assert_eq!(server_exit_code(&cancelled), 4);
        let budget = ServerError::Core(ram_core::CoreError::BudgetExhausted("turns"));
        assert_eq!(server_exit_code(&budget), 3);
        let io = ServerError::Io(std::io::Error::other("disk"));
        assert_eq!(server_exit_code(&io), 1);
    }

    #[test]
    fn summarize_truncates_long_payloads() {
        let short = summarize(&json!({"ok": true}));
        assert_eq!(short, "{\"ok\":true}");
        let long = summarize(&json!({"text": "x".repeat(300)}));
        assert!(long.ends_with("..."));
        assert_eq!(long.chars().count(), 123);
    }

    #[test]
    fn version_and_help_use_the_ramharness_name() {
        let mut command = TopCli::command();
        assert_eq!(
            command.render_version(),
            format!("ramharness {}\n", env!("CARGO_PKG_VERSION"))
        );
        let help = command.render_long_help().to_string();
        assert!(help.contains("ramharness"), "help was: {help}");
        assert!(
            !help.to_lowercase().contains("codex") && !help.to_lowercase().contains("openai"),
            "user-facing help leaks a previous brand: {help}"
        );
    }
}
