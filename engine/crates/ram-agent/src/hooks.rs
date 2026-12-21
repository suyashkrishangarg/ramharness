//! Hooks: user commands run at fixed points of a turn (ADR 0021).
//!
//! The settings shape is Claude Code's:
//!
//! ```json
//! {"hooks": {"PreToolUse": [{"matcher": "write|edit",
//!                            "hooks": [{"type": "command", "command": "...", "timeout": 30}]}]}}
//! ```
//!
//! A hook is a `command`, or an `http` endpoint that gets the same JSON as
//! a POST and answers in its body (`headers` may use `$VAR` for the names in
//! `allowedEnvVars`). Events: PreToolUse, PostToolUse, PostToolUseFailure,
//! PostToolBatch, PermissionRequest (`hookSpecificOutput.decision.behavior`
//! `allow` or `deny`, answering in the user's place), UserPromptSubmit,
//! Stop, StopFailure, UserPromptExpansion, InstructionsLoaded, PostModelSwitch, SubagentStart, SubagentStop, SessionStart, SessionEnd, PreCompact,
//! PostCompact and Notification.
//!
//! A command gets one JSON object on stdin and answers with its exit code:
//! 0 is success, 2 blocks (stderr is the reason), anything else is an error
//! that is reported to the user and otherwise ignored. On exit 0, stdout may
//! be a JSON object with `decision: "block"` and `reason`, or for
//! `PreToolUse` `hookSpecificOutput.permissionDecision: "deny"` with
//! `permissionDecisionReason` (`allow` skips the approval question, `ask`
//! asks even when the policy allows, and `updatedInput` replaces the
//! call's arguments); `UserPromptSubmit` stdout that is not JSON is
//! added to the conversation as context.
//!
//! Settings are read from `.ramharness/settings.json` and
//! `.ramharness/settings.local.json`, in the home folder and, for a trusted
//! workspace, in the workspace. Hooks in Claude Code's own settings are not
//! read: they are written for Claude Code's tool names and inputs.

use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncWriteExt;

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    /// Before a tool call; can refuse it.
    PreToolUse,
    /// After a tool call completed; can add a note to its result.
    PostToolUse,
    /// Before the model sees a prompt; can refuse it or add context.
    UserPromptSubmit,
    /// When the model gives its final answer; can send it back to work.
    Stop,
    /// When a subagent gives its final answer; can send it back to work.
    SubagentStop,
    /// At the first turn a session runs in this process (`startup` or
    /// `resume`); can add context.
    SessionStart,
    /// Before older context is summarized (`auto`); cannot stop it.
    PreCompact,
    /// When a call waits for the user's approval; runs without waiting.
    Notification,
    /// After a tool call failed; can add a note to its result.
    PostToolUseFailure,
    /// After every call of one model step has a result; can add a note.
    PostToolBatch,
    /// When a call needs approval: a hook can allow or deny it in the
    /// user's place.
    PermissionRequest,
    /// When a subagent starts (matcher: its type); can add context.
    SubagentStart,
    /// After older context was summarized; cannot change it.
    PostCompact,
    /// When the session ends; cannot change anything.
    SessionEnd,
    /// In place of `Stop` when the turn ended on a model API error; its
    /// output is ignored.
    StopFailure,
    /// When a `/command` or MCP prompt is expanded, before the model sees
    /// it; can block it or add context. Matched on the command's name.
    UserPromptExpansion,
    /// When an instruction file (`AGENTS.md`, `CLAUDE.md`, the workspace
    /// memory) was read at session start; output is ignored. Matched on
    /// `load_reason`.
    InstructionsLoaded,
    /// After the answering model changed (a fallback or an escalation);
    /// plain stdout or `additionalContext` reaches the model. Matched on
    /// the new model (`provider:model`).
    PostModelSwitch,
    /// After a tool call was denied (by the policy, the user, a
    /// PermissionRequest hook, or because nobody could approve); plain
    /// stdout or `additionalContext` reaches the model with the denial, and
    /// `retry: true` tells it it may try again. Matched on the tool name.
    PermissionDenied,
    /// When `todo_write` adds a task; exit 2 (or a block) refuses the
    /// list, and the model reads why.
    TaskCreated,
    /// When `todo_write` marks a task completed; exit 2 (or a block)
    /// refuses the list, for checks such as "the tests must pass first".
    TaskCompleted,
    /// In place of git when a worktree is made (`--worktree`, or a task's
    /// `isolation: "worktree"`): gets `name`, prints the absolute path of
    /// the folder it made. Any failure fails the creation.
    WorktreeCreate,
    /// When an unchanged worktree is removed: gets `worktree_path`. It
    /// removes a WorktreeCreate hook's folder; after git's own removal it
    /// only hears about it. Output is ignored.
    WorktreeRemove,
    /// Before a model step, when a file the matcher names (`.env|.envrc`,
    /// relative to the workspace) was added, changed or removed since the
    /// last step; plain stdout or `additionalContext` reaches the model.
    FileChanged,
    /// Before a model step, when a settings file or skills folder changed
    /// (matcher: `user_settings`, `project_settings`, `local_settings` or
    /// `skills`). Settings apply to new sessions; plain stdout or
    /// `additionalContext` reaches the model, and a block is reported.
    ConfigChange,
    /// When a cancellation ends the turn (matcher: `source`, here `user`);
    /// output is ignored.
    Interrupt,
    /// Before a user-requested model switch (`session/model`; matcher: the
    /// new `provider:model`). Exit 2, `decision: block` or a `deny` refuses
    /// it; `ask` needs the request's `confirm: true`. A timeout refuses it.
    PreModelSwitch,
    /// When an MCP server asks the user for input (matcher: the server).
    /// `hookSpecificOutput.action` and `content` answer it; exit 2 declines.
    Elicitation,
    /// After the user answered an MCP elicitation, before the answer is
    /// sent (matcher: the server); it can replace or decline the answer.
    ElicitationResult,
    /// Before a slash command's `` !`command` `` runs (matcher: the shell,
    /// `Bash` or `PowerShell`). It can only block: exit 2, `decision:
    /// block` or `permissionDecision: deny`.
    PreSkillShellCommand,
    /// When a folder is added to the workspace (`--add-dir`), at the
    /// session's first turn: `{directory, source}`. Context reaches the
    /// model; it cannot block (the folder was added by the user).
    DirectoryAdded,
    /// `run --init`, `--init-only` or `--maintenance` (matcher: `trigger`,
    /// `init` or `maintenance`): one-time or explicitly asked-for setup
    /// work. Its output is ignored and it cannot block.
    Setup,
    /// While a client shows an assistant message: once per batch of
    /// completed lines, `{turn_id, message_id, index, final, delta}`.
    /// `hookSpecificOutput.displayContent` replaces what is shown, never
    /// what is logged or sent to the model. No matcher; it cannot block.
    MessageDisplay,
    /// When an agent-team teammate is about to go idle after a turn:
    /// `{teammate_name, team_name}`. Exit 2 or `decision: "block"` keeps it
    /// working with the reason as its next prompt; `continue: false` lets it
    /// go idle. The first hook that does either decides. No matcher.
    TeammateIdle,
}

impl HookEvent {
    pub const ALL: [HookEvent; 34] = [
        HookEvent::PreToolUse,
        HookEvent::PostToolUse,
        HookEvent::UserPromptSubmit,
        HookEvent::Stop,
        HookEvent::SubagentStop,
        HookEvent::SessionStart,
        HookEvent::PreCompact,
        HookEvent::Notification,
        HookEvent::PostToolUseFailure,
        HookEvent::PostToolBatch,
        HookEvent::PermissionRequest,
        HookEvent::SubagentStart,
        HookEvent::PostCompact,
        HookEvent::SessionEnd,
        HookEvent::StopFailure,
        HookEvent::UserPromptExpansion,
        HookEvent::InstructionsLoaded,
        HookEvent::PostModelSwitch,
        HookEvent::PermissionDenied,
        HookEvent::TaskCreated,
        HookEvent::TaskCompleted,
        HookEvent::WorktreeCreate,
        HookEvent::WorktreeRemove,
        HookEvent::FileChanged,
        HookEvent::ConfigChange,
        HookEvent::Interrupt,
        HookEvent::PreModelSwitch,
        HookEvent::Elicitation,
        HookEvent::ElicitationResult,
        HookEvent::PreSkillShellCommand,
        HookEvent::DirectoryAdded,
        HookEvent::Setup,
        HookEvent::MessageDisplay,
        HookEvent::TeammateIdle,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HookEvent::PreToolUse => "PreToolUse",
            HookEvent::PostToolUse => "PostToolUse",
            HookEvent::UserPromptSubmit => "UserPromptSubmit",
            HookEvent::Stop => "Stop",
            HookEvent::SubagentStop => "SubagentStop",
            HookEvent::SessionStart => "SessionStart",
            HookEvent::PreCompact => "PreCompact",
            HookEvent::Notification => "Notification",
            HookEvent::PostToolUseFailure => "PostToolUseFailure",
            HookEvent::PostToolBatch => "PostToolBatch",
            HookEvent::PermissionRequest => "PermissionRequest",
            HookEvent::SubagentStart => "SubagentStart",
            HookEvent::PostCompact => "PostCompact",
            HookEvent::SessionEnd => "SessionEnd",
            HookEvent::StopFailure => "StopFailure",
            HookEvent::UserPromptExpansion => "UserPromptExpansion",
            HookEvent::InstructionsLoaded => "InstructionsLoaded",
            HookEvent::PostModelSwitch => "PostModelSwitch",
            HookEvent::PermissionDenied => "PermissionDenied",
            HookEvent::TaskCreated => "TaskCreated",
            HookEvent::TaskCompleted => "TaskCompleted",
            HookEvent::WorktreeCreate => "WorktreeCreate",
            HookEvent::WorktreeRemove => "WorktreeRemove",
            HookEvent::FileChanged => "FileChanged",
            HookEvent::ConfigChange => "ConfigChange",
            HookEvent::Interrupt => "Interrupt",
            HookEvent::PreModelSwitch => "PreModelSwitch",
            HookEvent::Elicitation => "Elicitation",
            HookEvent::ElicitationResult => "ElicitationResult",
            HookEvent::PreSkillShellCommand => "PreSkillShellCommand",
            HookEvent::DirectoryAdded => "DirectoryAdded",
            HookEvent::Setup => "Setup",
            HookEvent::MessageDisplay => "MessageDisplay",
            HookEvent::TeammateIdle => "TeammateIdle",
        }
    }

    /// Events whose `matcher` is read: the tool name, the session start's
    /// source, the compaction trigger, the subagent type or the end reason.
    fn uses_matcher(self) -> bool {
        matches!(
            self,
            HookEvent::PreToolUse
                | HookEvent::PostToolUse
                | HookEvent::PostToolUseFailure
                | HookEvent::PermissionRequest
                | HookEvent::SessionStart
                | HookEvent::SubagentStart
                | HookEvent::PreCompact
                | HookEvent::PostCompact
                | HookEvent::SessionEnd
                | HookEvent::Setup
                | HookEvent::StopFailure
                | HookEvent::UserPromptExpansion
                | HookEvent::InstructionsLoaded
                | HookEvent::PostModelSwitch
                | HookEvent::PermissionDenied
                | HookEvent::FileChanged
                | HookEvent::ConfigChange
                | HookEvent::Interrupt
                | HookEvent::PreModelSwitch
                | HookEvent::Elicitation
                | HookEvent::ElicitationResult
                | HookEvent::PreSkillShellCommand
        )
    }
}

/// A hook of type `http`: the event's JSON is POSTed to `url`, and the
/// response body is read like a command's stdout.
#[derive(Debug, Clone)]
struct HttpHook {
    url: String,
    /// Header values, with `$VAR` and `${VAR}` expanded from the variables
    /// in `allowed_env` only.
    headers: Vec<(String, String)>,
    allowed_env: Vec<String>,
}

/// One configured command.
#[derive(Debug, Clone)]
struct HookCommand {
    event: HookEvent,
    /// Matches the whole tool name; `None` matches every tool.
    matcher: Option<regex_lite::Regex>,
    /// The shell command, or for an `http` hook its URL and for a `prompt`
    /// hook its prompt (for listings).
    command: String,
    http: Option<HttpHook>,
    /// A `prompt` hook's text: a model judges the event.
    prompt: Option<String>,
    /// An `agent` hook: the judge may read the workspace with tools first.
    agent: bool,
    timeout: Duration,
    /// Extra environment: a plugin's `CLAUDE_PLUGIN_ROOT` and friends.
    env: Vec<(String, String)>,
    /// `if`: runs only for tool calls this permission-rule entry matches.
    condition: Option<IfRule>,
    /// `async`: started and not waited for; its answer is ignored.
    background: bool,
    /// `onFailure: "block"`: an error or other exit code blocks too.
    block_on_failure: bool,
    /// Exec form: `command` is the program and these are its arguments,
    /// with no shell.
    args: Option<Vec<String>>,
    /// `shell: "powershell"`: the command runs in PowerShell.
    powershell: bool,
    /// An `mcp_tool` hook: the MCP tool it calls.
    mcp: Option<McpHook>,
}

/// A hook of type `mcp_tool`: an MCP tool answers in a command's place.
#[derive(Debug, Clone)]
struct McpHook {
    /// The tool's name as the model sees it: `mcp__<server>__<tool>`.
    name: String,
    /// The arguments; `${path}` strings are filled from the event's JSON.
    input: Value,
}

/// The name a server's tool is offered under, as `ram-mcp` builds it.
/// `plugin:<plugin>:<server>` names a plugin's server.
fn mcp_tool_name(server: &str, tool: &str) -> String {
    let server = match server
        .strip_prefix("plugin:")
        .and_then(|rest| rest.split_once(':'))
    {
        Some((plugin, name)) => format!("plugin_{plugin}_{name}"),
        None => server.to_string(),
    };
    format!("mcp__{server}__{tool}")
        .chars()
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

/// Fills `${a.b}` in `template` from `event`: a string that is only one
/// such reference becomes the value itself, other strings get its text.
fn fill_input(template: &Value, event: &Value) -> Value {
    let lookup = |path: &str| -> Option<Value> {
        path.split('.')
            .try_fold(event, |value, key| value.get(key))
            .cloned()
    };
    match template {
        Value::String(text) => {
            if let Some(path) = text
                .strip_prefix("${")
                .and_then(|rest| rest.strip_suffix('}'))
                .filter(|path| !path.contains("${") && !path.contains('}'))
            {
                return lookup(path).unwrap_or(Value::Null);
            }
            let mut out = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("${") {
                let Some(end) = rest[start..].find('}') else {
                    break;
                };
                out.push_str(&rest[..start]);
                match lookup(&rest[start + 2..start + end]) {
                    Some(Value::String(value)) => out.push_str(&value),
                    Some(value) if !value.is_null() => out.push_str(&value.to_string()),
                    _ => {}
                }
                rest = &rest[start + end + 1..];
            }
            out.push_str(rest);
            Value::String(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| fill_input(item, event)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), fill_input(value, event)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The tools `mcp_tool` hooks may call: the session's external tools.
#[derive(Clone, Default)]
struct HookTools(Vec<std::sync::Arc<dyn crate::external::ExternalTools>>);

impl std::fmt::Debug for HookTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HookTools({})", self.0.len())
    }
}

/// A hook's `if`: `Tool` or `Tool(pattern)` in permission-rule syntax.
#[derive(Debug, Clone)]
struct IfRule {
    /// The ramharness tools the name stands for (`Bash` is `bash`, `pwsh`).
    tools: Vec<String>,
    /// For shell tools, a command (`git push:*` is a prefix, `*` a
    /// wildcard); for file tools, a path glob; for others, the URL or query.
    pattern: Option<String>,
}

impl IfRule {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (name, pattern) = match text.find('(') {
            Some(open) if text.ends_with(')') => (
                &text[..open],
                Some(text[open + 1..text.len() - 1].trim().to_string()),
            ),
            Some(_) => return None,
            None => (text, None),
        };
        let tools = ram_policy::settings::bare_tool_names(name)?;
        (!tools.is_empty()).then_some(Self {
            tools,
            pattern: pattern.filter(|pattern| !pattern.is_empty()),
        })
    }

    fn matches(&self, tool: Option<&str>, input: &Value) -> bool {
        let Some(tool) = tool else {
            return false;
        };
        if !self.tools.iter().any(|name| name == tool) {
            return false;
        }
        let Some(pattern) = &self.pattern else {
            return true;
        };
        let arguments = input.get("tool_input").unwrap_or(&Value::Null);
        let subject = ["command", "path", "file_path", "url", "query", "pattern"]
            .iter()
            .find_map(|key| arguments.get(*key).and_then(Value::as_str));
        let Some(subject) = subject else {
            return false;
        };
        if let Some(prefix) = pattern.strip_suffix(":*") {
            let subject = subject.trim_start();
            return subject == prefix
                || subject
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        }
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        let subject = subject.replace('\\', "/");
        wildcard(pattern, subject.strip_prefix("./").unwrap_or(&subject))
    }
}

/// `*` matches any run of characters, `/` included; the rest is literal.
fn wildcard(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    true
}

/// A `PermissionRequest` hook's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionVerdict {
    pub allow: bool,
    /// For a denial: the reason the model reads.
    pub message: Option<String>,
    /// For an approval: the call's new arguments (`updatedInput`).
    pub updated_input: Option<Value>,
    /// For an approval: permission changes for later calls
    /// (`updatedPermissions`; see `permission_updates`).
    pub updated_permissions: Vec<Value>,
    /// For a denial: stop the turn (`interrupt: true`).
    pub interrupt: bool,
}

/// What the hooks for one event decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookOutcome {
    /// Set when a hook blocked: its reason.
    pub blocked: Option<String>,
    /// Text to add to the conversation (`UserPromptSubmit` context).
    pub context: Vec<String>,
    /// A `PermissionRequest` decision; the first one wins.
    pub permission: Option<PermissionVerdict>,
    /// A `PreToolUse` `permissionDecision` of `allow` or `ask`; `ask` wins
    /// over `allow` (a `deny` blocks instead).
    pub decision: Option<HookPermission>,
    /// A `PreToolUse` `updatedInput`: the call's new arguments. Later hooks
    /// see them, and the last one wins.
    pub updated_input: Option<Value>,
    /// A `PermissionDenied` hook's `retry: true`: the model may try again.
    pub retry: bool,
    /// An `Elicitation` or `ElicitationResult` answer: `{action, content}`.
    pub elicitation: Option<Value>,
    /// A `MessageDisplay` `displayContent`: what to show instead. Later
    /// hooks see it as their `delta`.
    pub display: Option<String>,
    /// A `TeammateIdle` hook's `continue: false`: the teammate goes idle.
    pub stop: bool,
}

/// What a `PreToolUse` hook said about asking the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookPermission {
    /// Run without asking; the policy's hard denials still apply.
    Allow,
    /// Ask the user even when the policy would allow the call.
    Ask,
}

/// The hooks of a session.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    commands: Vec<HookCommand>,
    /// The workspace: the commands' working directory.
    cwd: PathBuf,
    /// A subagent's hooks: `Stop` commands came from `SubagentStop` and are
    /// told so.
    subagent: bool,
    /// A subagent's type, for `SubagentStart` (`general-purpose` when none).
    agent_type: Option<String>,
    /// The model `prompt` hooks ask: the session's own.
    judge: Option<Judge>,
    /// What `mcp_tool` hooks call.
    tools: HookTools,
    /// The files `FileChanged` and `ConfigChange` hooks watch; shared by
    /// the session's clones.
    watch: std::sync::Arc<crate::watch::Watch>,
}

/// The model client `prompt` hooks ask.
#[derive(Clone)]
struct Judge(
    std::sync::Arc<dyn crate::model::ModelClient>,
    /// What an `agent` hook may use; without it an `agent` hook only asks.
    Option<std::sync::Arc<JudgeTools>>,
);

/// The read-only tools an `agent` hook's judge may call.
struct JudgeTools {
    dispatcher: std::sync::Arc<ram_tools::ToolDispatcher>,
    schemas: Vec<crate::model::ToolSchema>,
}

/// The tools an `agent` hook may call: they read and change nothing.
pub const AGENT_TOOLS: [&str; 4] = ["read", "grep", "glob", "list_dir"];

/// The most model calls one `agent` hook makes.
const AGENT_MAX_STEPS: usize = 12;

impl std::fmt::Debug for Judge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Judge({})", self.0.model())
    }
}

/// How a `prompt` hook's model is told to answer.
const JUDGE_PROMPT: &str = "You check one step of a coding agent for a hook. Read the \
condition and the event's JSON. Answer with JSON only: {\"ok\": true} when the condition is \
met or does not apply, or {\"ok\": false, \"reason\": \"what is wrong or still to do\"} when \
it is not.";

/// Added for an `agent` hook: it may look before it answers.
const AGENT_JUDGE: &str = " You may first check the workspace with the read, grep, glob and \
list_dir tools; they change nothing. Then answer with the JSON.";

/// The default time a `prompt` hook may take.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(30);

/// The default time an `agent` hook may take, as in Claude Code.
const AGENT_TIMEOUT: Duration = Duration::from_secs(60);

/// The default time a command may run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// The default time a `MessageDisplay` command may run: the text waits.
pub const DISPLAY_TIMEOUT: Duration = Duration::from_secs(10);

impl Hooks {
    /// Reads the settings files: home first, then (when `trusted`) the
    /// workspace. Problems are returned as notes, never as errors.
    pub fn discover(workspace: &Path, home: Option<&Path>, trusted: bool) -> (Self, Vec<String>) {
        let mut files = Vec::new();
        if let Some(home) = home {
            files.push(home.join(".ramharness").join("settings.json"));
            files.push(home.join(".ramharness").join("settings.local.json"));
        }
        let workspace_files = [
            workspace.join(".ramharness").join("settings.json"),
            workspace.join(".ramharness").join("settings.local.json"),
        ];
        let mut notes = Vec::new();
        if trusted {
            files.extend(workspace_files);
        } else if workspace_files.iter().any(|file| file.is_file()) {
            notes.push("workspace hooks are ignored until the workspace is trusted".to_string());
        }
        let mut hooks = Self {
            commands: Vec::new(),
            cwd: workspace.to_path_buf(),
            subagent: false,
            agent_type: None,
            judge: None,
            tools: HookTools::default(),
            watch: Default::default(),
        };
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            match serde_json::from_str::<Value>(&text) {
                Ok(settings) => {
                    notes.extend(
                        hooks
                            .add_settings(&settings)
                            .into_iter()
                            .map(|note| format!("{}: {note}", file.display())),
                    );
                }
                Err(err) => notes.push(format!("{}: not valid JSON ({err})", file.display())),
            }
        }
        let watch_home = home;
        // Plugin hooks: the plugin's variables expanded in the commands and
        // set in the process's environment.
        for plugin in crate::plugins::discover(home) {
            let vars = plugin.hook_vars(workspace);
            for table in plugin.hook_tables() {
                let table = crate::plugins::expand_json(&table, &vars);
                notes.extend(
                    hooks
                        .add_table(&table, &vars)
                        .into_iter()
                        .map(|note| format!("plugin {}: {note}", plugin.name)),
                );
            }
        }
        hooks.start_watch(watch_home);
        (hooks, notes)
    }

    /// Notes the state of what `FileChanged` and `ConfigChange` hooks watch.
    fn start_watch(&mut self, home: Option<&Path>) {
        let files: Vec<String> = self
            .describe()
            .into_iter()
            .filter(|(event, ..)| *event == HookEvent::FileChanged.name())
            .filter_map(|(_, matcher, ..)| matcher)
            .flat_map(|matcher| {
                matcher
                    .split('|')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect();
        let config = self.has(HookEvent::ConfigChange, None);
        self.watch = std::sync::Arc::new(crate::watch::Watch::new(&self.cwd, home, &files, config));
    }

    /// What changed among the watched files since the last call.
    pub fn watched_changes(&self) -> Vec<crate::watch::Change> {
        if self.watch.is_empty() {
            return Vec::new();
        }
        self.watch.changes()
    }

    /// Hooks from one settings object; returns notes on entries it skipped.
    pub fn from_settings(workspace: &Path, settings: &Value) -> (Self, Vec<String>) {
        let mut hooks = Self {
            commands: Vec::new(),
            cwd: workspace.to_path_buf(),
            subagent: false,
            agent_type: None,
            judge: None,
            tools: HookTools::default(),
            watch: Default::default(),
        };
        let notes = hooks.add_settings(settings);
        hooks.start_watch(None);
        (hooks, notes)
    }

    fn add_settings(&mut self, settings: &Value) -> Vec<String> {
        match settings.get("hooks") {
            Some(table) => self.add_table(table, &[]),
            None => Vec::new(),
        }
    }

    /// Adds an event table (`{"PreToolUse": [...]}`).
    fn add_table(&mut self, table: &Value, env: &[(String, String)]) -> Vec<String> {
        let mut notes = Vec::new();
        let Some(table) = table.as_object() else {
            return notes;
        };
        for (name, groups) in table {
            let Some(event) = HookEvent::ALL.into_iter().find(|e| e.name() == name) else {
                notes.push(format!("unsupported hook event {name:?}"));
                continue;
            };
            for group in groups.as_array().into_iter().flatten() {
                let pattern = group
                    .get("matcher")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|p| !p.is_empty() && *p != "*");
                let matcher = match pattern {
                    Some(pattern) if event.uses_matcher() => {
                        match regex_lite::Regex::new(&format!("^(?:{pattern})$")) {
                            Ok(regex) => Some(regex),
                            Err(err) => {
                                notes.push(format!("bad matcher {pattern:?}: {err}"));
                                continue;
                            }
                        }
                    }
                    _ => None,
                };
                for hook in group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let kind = hook
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("command");
                    let text = |key: &str| {
                        hook.get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or_default()
                            .to_string()
                    };
                    let (command, http, prompt) = match kind {
                        "command" if !text("command").is_empty() => (text("command"), None, None),
                        "prompt" | "agent" if !text("prompt").is_empty() => (
                            format!("{kind}: {}", text("prompt")),
                            None,
                            Some(text("prompt")),
                        ),
                        "mcp_tool" if !text("server").is_empty() && !text("tool").is_empty() => {
                            let name = mcp_tool_name(&text("server"), &text("tool"));
                            (format!("mcp_tool: {name}"), None, None)
                        }
                        "http"
                            if text("url").starts_with("http://")
                                || text("url").starts_with("https://") =>
                        {
                            let http = HttpHook {
                                url: text("url"),
                                headers: hook
                                    .get("headers")
                                    .and_then(Value::as_object)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|(key, value)| {
                                        Some((key.clone(), value.as_str()?.to_string()))
                                    })
                                    .collect(),
                                allowed_env: hook
                                    .get("allowedEnvVars")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|name| name.as_str().map(str::to_string))
                                    .collect(),
                            };
                            (text("url"), Some(http), None)
                        }
                        _ => {
                            notes.push(format!(
                                "{name}: a hook needs type \"command\" with a command, \"http\" with an http(s) url, \"prompt\" or \"agent\" with a prompt, or \"mcp_tool\" with a server and tool"
                            ));
                            continue;
                        }
                    };
                    let timeout = hook
                        .get("timeout")
                        .and_then(Value::as_u64)
                        .map(Duration::from_secs)
                        .unwrap_or(if kind == "agent" {
                            AGENT_TIMEOUT
                        } else if prompt.is_some() {
                            PROMPT_TIMEOUT
                        } else if event == HookEvent::MessageDisplay {
                            DISPLAY_TIMEOUT
                        } else {
                            DEFAULT_TIMEOUT
                        });
                    let condition = match hook.get("if").and_then(Value::as_str) {
                        Some(text) => match IfRule::parse(text) {
                            Some(rule) => Some(rule),
                            None => {
                                notes.push(format!(
                                    "{name}: `if` {text:?} is not a permission rule such as \"Bash(git *)\""
                                ));
                                continue;
                            }
                        },
                        None => None,
                    };
                    let args = hook.get("args").and_then(Value::as_array).map(|items| {
                        items
                            .iter()
                            .map(|item| match item {
                                Value::String(text) => text.clone(),
                                other => other.to_string(),
                            })
                            .collect()
                    });
                    self.commands.push(HookCommand {
                        event,
                        matcher: matcher.clone(),
                        command,
                        http,
                        prompt,
                        agent: kind == "agent",
                        timeout,
                        env: env.to_vec(),
                        condition,
                        background: hook.get("async").and_then(Value::as_bool) == Some(true),
                        block_on_failure: hook.get("onFailure").and_then(Value::as_str)
                            == Some("block"),
                        args,
                        powershell: hook.get("shell").and_then(Value::as_str) == Some("powershell"),
                        mcp: (kind == "mcp_tool").then(|| McpHook {
                            name: mcp_tool_name(&text("server"), &text("tool")),
                            input: hook.get("input").cloned().unwrap_or_else(|| json!({})),
                        }),
                    });
                }
            }
        }
        notes
    }

    /// The hooks a subagent runs: tool hooks, `PreCompact` and
    /// `Notification` as they are, and `SubagentStop` in place of `Stop`.
    /// The parent's prompt, start and stop hooks belong to the parent's turn.
    pub fn for_subagent(mut self) -> Self {
        self.commands.retain_mut(|command| match command.event {
            HookEvent::PreToolUse
            | HookEvent::PostToolUse
            | HookEvent::PostToolUseFailure
            | HookEvent::PostToolBatch
            | HookEvent::PermissionRequest
            | HookEvent::PermissionDenied
            | HookEvent::TaskCreated
            | HookEvent::TaskCompleted
            | HookEvent::Elicitation
            | HookEvent::ElicitationResult
            | HookEvent::PreCompact
            | HookEvent::PostCompact
            | HookEvent::Notification
            | HookEvent::SubagentStart
            // A subagent can load a skill whose `!` lines run.
            | HookEvent::PreSkillShellCommand => true,
            HookEvent::SubagentStop => {
                command.event = HookEvent::Stop;
                true
            }
            HookEvent::UserPromptSubmit
            | HookEvent::Stop
            | HookEvent::SessionStart
            | HookEvent::SessionEnd
            | HookEvent::StopFailure
            | HookEvent::UserPromptExpansion
            | HookEvent::InstructionsLoaded
            | HookEvent::PostModelSwitch
            | HookEvent::WorktreeCreate
            | HookEvent::WorktreeRemove
            | HookEvent::FileChanged
            | HookEvent::ConfigChange
            | HookEvent::Interrupt
            | HookEvent::PreModelSwitch
            | HookEvent::DirectoryAdded
            | HookEvent::Setup
            | HookEvent::MessageDisplay
            | HookEvent::TeammateIdle => false,
        });
        self.subagent = true;
        self
    }

    /// Lets `agent` hooks read the workspace through `dispatcher`, with the
    /// read-only tools among `schemas`. Call after [`Self::with_judge`].
    pub fn with_judge_tools(
        mut self,
        dispatcher: std::sync::Arc<ram_tools::ToolDispatcher>,
        schemas: &[crate::model::ToolSchema],
    ) -> Self {
        let tools = std::sync::Arc::new(JudgeTools {
            dispatcher,
            schemas: schemas
                .iter()
                .filter(|schema| AGENT_TOOLS.contains(&schema.name.as_str()))
                .cloned()
                .collect(),
        });
        if let Some(Judge(_, slot)) = &mut self.judge {
            *slot = Some(tools);
        }
        self
    }

    /// The model `prompt` hooks ask.
    pub fn with_judge(mut self, client: std::sync::Arc<dyn crate::model::ModelClient>) -> Self {
        let tools = self.judge.take().and_then(|Judge(_, tools)| tools);
        self.judge = Some(Judge(client, tools));
        self
    }

    /// Adds tools that `mcp_tool` hooks may call.
    pub fn add_tools(&mut self, tools: std::sync::Arc<dyn crate::external::ExternalTools>) {
        self.tools.0.push(tools);
    }

    /// Names the subagent's type, which `SubagentStart` hooks match.
    pub fn with_agent_type(mut self, agent_type: Option<String>) -> Self {
        self.agent_type = agent_type;
        self
    }

    /// Whether these are a subagent's hooks.
    pub fn is_subagent(&self) -> bool {
        self.subagent
    }

    /// The subagent's type, `general-purpose` when it has none.
    pub fn agent_type(&self) -> &str {
        self.agent_type.as_deref().unwrap_or("general-purpose")
    }

    /// The name hooks are told for `event`.
    fn event_name(&self, event: HookEvent) -> &'static str {
        if self.subagent && event == HookEvent::Stop {
            HookEvent::SubagentStop.name()
        } else {
            event.name()
        }
    }

    /// Each configured command as (event, matcher, command, timeout in
    /// seconds), in the order they run.
    pub fn describe(&self) -> Vec<(&'static str, Option<String>, String, u64)> {
        self.commands
            .iter()
            .map(|hook| {
                (
                    hook.event.name(),
                    hook.matcher.as_ref().map(|matcher| {
                        let anchored = matcher.as_str();
                        anchored
                            .strip_prefix("^(?:")
                            .and_then(|inner| inner.strip_suffix(")$"))
                            .unwrap_or(anchored)
                            .to_string()
                    }),
                    hook.command.clone(),
                    hook.timeout.as_secs(),
                )
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Whether any hook runs for `event` (and `tool`, for tool events).
    pub fn has(&self, event: HookEvent, tool: Option<&str>) -> bool {
        self.matching(event, tool).next().is_some()
    }

    fn matching<'a>(
        &'a self,
        event: HookEvent,
        tool: Option<&'a str>,
    ) -> impl Iterator<Item = &'a HookCommand> + 'a {
        self.commands.iter().filter(move |command| {
            command.event == event
                && match (&command.matcher, tool) {
                    (Some(matcher), Some(tool)) => matcher.is_match(tool),
                    _ => true,
                }
        })
    }

    /// Runs the hooks for `event` in order. `input` holds the event's own
    /// fields; the common ones are added. The first block stops the rest.
    pub async fn run(&self, event: HookEvent, tool: Option<&str>, mut input: Value) -> HookOutcome {
        let mut outcome = HookOutcome::default();
        if let Some(object) = input.as_object_mut() {
            object.insert("hook_event_name".to_string(), json!(self.event_name(event)));
            object.insert("cwd".to_string(), json!(self.cwd.to_string_lossy()));
        }
        let mut stdin = input.to_string();
        for command in self.matching(event, tool) {
            if let Some(condition) = &command.condition
                && !condition.matches(tool, &input)
            {
                continue;
            }
            if command.background {
                // `async`: runs on its own; nothing waits for its answer.
                let command = command.clone();
                let cwd = self.cwd.clone();
                let stdin = stdin.clone();
                let tools = self.tools.clone();
                tokio::spawn(async move {
                    let _ = match (&command.http, &command.mcp) {
                        (Some(http), _) => run_http(http, command.timeout, &stdin).await,
                        (None, Some(mcp)) => run_mcp(&tools, mcp, command.timeout, &stdin).await,
                        (None, None) => run_command(&command, &cwd, &stdin).await,
                    };
                });
                continue;
            }
            let result = match (&command.http, &command.prompt, &command.mcp) {
                (_, _, Some(mcp)) => run_mcp(&self.tools, mcp, command.timeout, &stdin).await,
                (Some(http), _, None) => run_http(http, command.timeout, &stdin).await,
                (None, Some(prompt), None) => {
                    run_prompt(
                        self.judge.as_ref(),
                        prompt,
                        command.agent,
                        command.timeout,
                        &stdin,
                    )
                    .await
                }
                (None, None, None) => run_command(command, &self.cwd, &stdin).await,
            };
            match result {
                Ok((code, stdout, stderr)) => {
                    if code == Some(2) {
                        outcome.blocked = Some(reason_or(stderr.trim(), event));
                        return outcome;
                    }
                    if code != Some(0) {
                        if command.block_on_failure || event == HookEvent::WorktreeCreate {
                            outcome.blocked = Some(format!(
                                "a {} hook failed ({}): {}",
                                self.event_name(event),
                                code.map_or("killed".to_string(), |c| format!("exit {c}")),
                                stderr.trim()
                            ));
                            return outcome;
                        }
                        eprintln!(
                            "ramharness: {} hook `{}` failed ({}): {}",
                            self.event_name(event),
                            command.command,
                            code.map_or("killed".to_string(), |c| format!("exit {c}")),
                            stderr.trim()
                        );
                        continue;
                    }
                    let stdout = stdout.trim();
                    match serde_json::from_str::<Value>(stdout) {
                        Ok(answer) if answer.is_object() => {
                            if event == HookEvent::PermissionRequest
                                && let Some(verdict) = permission_verdict(&answer)
                            {
                                outcome.permission = Some(verdict);
                                return outcome;
                            }
                            if event == HookEvent::TeammateIdle
                                && answer.get("continue").and_then(Value::as_bool) == Some(false)
                            {
                                outcome.stop = true;
                                outcome.blocked = None;
                                return outcome;
                            }
                            if let Some(reason) = blocked_by(&answer, event) {
                                outcome.blocked = Some(reason_or(&reason, event));
                                return outcome;
                            }
                            if matches!(event, HookEvent::PreToolUse | HookEvent::PreModelSwitch) {
                                let said = answer
                                    .pointer("/hookSpecificOutput/permissionDecision")
                                    .and_then(Value::as_str)
                                    .or_else(|| {
                                        match answer.get("decision").and_then(Value::as_str) {
                                            Some("approve") => Some("allow"),
                                            _ => None,
                                        }
                                    });
                                match said {
                                    Some("ask") => outcome.decision = Some(HookPermission::Ask),
                                    Some("allow") if outcome.decision.is_none() => {
                                        outcome.decision = Some(HookPermission::Allow)
                                    }
                                    _ => {}
                                }
                                if event == HookEvent::PreToolUse
                                    && let Some(updated) = answer
                                        .pointer("/hookSpecificOutput/updatedInput")
                                        .filter(|value| value.is_object())
                                {
                                    if let Some(object) = input.as_object_mut() {
                                        object.insert("tool_input".to_string(), updated.clone());
                                    }
                                    stdin = input.to_string();
                                    outcome.updated_input = Some(updated.clone());
                                }
                            }
                            if matches!(
                                event,
                                HookEvent::Elicitation | HookEvent::ElicitationResult
                            ) && let Some(action) = answer
                                .pointer("/hookSpecificOutput/action")
                                .and_then(Value::as_str)
                                .filter(|a| matches!(*a, "accept" | "decline" | "cancel"))
                            {
                                let mut said = json!({ "action": action });
                                if action == "accept"
                                    && let Some(content) =
                                        answer.pointer("/hookSpecificOutput/content")
                                {
                                    said["content"] = content.clone();
                                }
                                outcome.elicitation = Some(said);
                                return outcome;
                            }
                            if event == HookEvent::MessageDisplay
                                && let Some(shown) = answer
                                    .pointer("/hookSpecificOutput/displayContent")
                                    .and_then(Value::as_str)
                            {
                                if let Some(object) = input.as_object_mut() {
                                    object.insert("delta".to_string(), json!(shown));
                                }
                                stdin = input.to_string();
                                outcome.display = Some(shown.to_string());
                            }
                            if answer.pointer("/hookSpecificOutput/retry")
                                == Some(&Value::Bool(true))
                            {
                                outcome.retry = true;
                            }
                            if event == HookEvent::WorktreeCreate
                                && let Some(path) = answer
                                    .pointer("/hookSpecificOutput/worktreePath")
                                    .and_then(Value::as_str)
                            {
                                outcome.context.push(path.trim().to_string());
                            }
                            if let Some(context) = answer
                                .pointer("/hookSpecificOutput/additionalContext")
                                .and_then(Value::as_str)
                                .filter(|text| !text.trim().is_empty())
                            {
                                outcome.context.push(context.trim().to_string());
                            }
                        }
                        _ => {
                            if matches!(
                                event,
                                HookEvent::UserPromptSubmit
                                    | HookEvent::SessionStart
                                    | HookEvent::PostModelSwitch
                                    | HookEvent::PermissionDenied
                                    | HookEvent::WorktreeCreate
                                    | HookEvent::FileChanged
                                    | HookEvent::ConfigChange
                                    | HookEvent::DirectoryAdded
                            ) && !stdout.is_empty()
                            {
                                outcome.context.push(stdout.to_string());
                            }
                        }
                    }
                }
                Err(err) => {
                    if command.block_on_failure
                        || matches!(event, HookEvent::WorktreeCreate | HookEvent::PreModelSwitch)
                    {
                        outcome.blocked = Some(format!(
                            "a {} hook did not run: {err}",
                            self.event_name(event)
                        ));
                        return outcome;
                    }
                    eprintln!(
                        "ramharness: {} hook `{}` did not run: {err}",
                        self.event_name(event),
                        command.command
                    )
                }
            }
        }
        outcome
    }
}

/// The `error` a `StopFailure` hook is told, read from a provider error.
pub fn api_error_kind(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if has(&[
        "429",
        "rate limit",
        "rate_limit",
        "too many requests",
        "quota",
    ]) {
        "rate_limit"
    } else if has(&[
        "401",
        "403",
        "unauthorized",
        "forbidden",
        "api key",
        "authentication",
    ]) {
        "authentication_failed"
    } else if has(&["404", "model not found", "model_not_found", "no such model"]) {
        "model_not_found"
    } else if has(&["max_tokens", "max output tokens", "maximum output"]) {
        "max_output_tokens"
    } else if has(&["400", "invalid request", "invalid_request", "bad request"]) {
        "invalid_request"
    } else if has(&[
        "500",
        "502",
        "503",
        "504",
        "server error",
        "timed out",
        "no response",
        "overloaded",
        "unavailable",
    ]) {
        "server_error"
    } else {
        "unknown"
    }
}

/// `hookSpecificOutput.decision` of a `PermissionRequest` answer.
fn permission_verdict(answer: &Value) -> Option<PermissionVerdict> {
    let decision = answer.pointer("/hookSpecificOutput/decision")?;
    let allow = match decision.get("behavior").and_then(Value::as_str)? {
        "allow" => true,
        "deny" => false,
        _ => return None,
    };
    Some(PermissionVerdict {
        allow,
        updated_input: decision
            .get("updatedInput")
            .filter(|value| allow && value.is_object())
            .cloned(),
        message: decision
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        updated_permissions: decision
            .get("updatedPermissions")
            .and_then(Value::as_array)
            .filter(|_| allow)
            .cloned()
            .unwrap_or_default(),
        interrupt: !allow && decision.get("interrupt") == Some(&Value::Bool(true)),
    })
}

/// Expands `$VAR` and `${VAR}` in `value` for the names in `allowed`; other
/// variables become empty, so a header never leaks an unlisted secret.
fn expand_allowed(value: &str, allowed: &[String]) -> String {
    let pattern =
        regex_lite::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)")
            .unwrap_or_else(|_| unreachable!("a fixed pattern compiles"));
    pattern
        .replace_all(value, |caps: &regex_lite::Captures<'_>| {
            let name = caps
                .get(1)
                .or_else(|| caps.get(2))
                .map_or("", |name| name.as_str());
            if allowed.iter().any(|allowed| allowed == name) {
                std::env::var(name).unwrap_or_default()
            } else {
                String::new()
            }
        })
        .into_owned()
}

/// Asks the session's model to judge the event. `{"ok": false}` blocks like
/// exit 2, with its reason; `{"ok": true}` is exit 0; anything else is a
/// non-blocking error.
async fn run_prompt(
    judge: Option<&Judge>,
    prompt: &str,
    agent: bool,
    timeout: Duration,
    input: &str,
) -> std::io::Result<(Option<i32>, String, String)> {
    let Some(Judge(client, tools)) = judge else {
        return Err(std::io::Error::other("no model to ask for prompt hooks"));
    };
    let tools = tools.as_deref().filter(|_| agent);
    let text = if prompt.contains("$ARGUMENTS") {
        prompt.replace("$ARGUMENTS", input)
    } else {
        format!("{prompt}\n\nEvent: {input}")
    };
    let mut messages = vec![
        crate::model::ChatMessage::system(if tools.is_some() {
            format!("{JUDGE_PROMPT}{AGENT_JUDGE}")
        } else {
            JUDGE_PROMPT.to_string()
        }),
        crate::model::ChatMessage::user(text),
    ];
    let (sink, mut drain) = tokio::sync::mpsc::channel(64);
    let drainer = tokio::spawn(async move { while drain.recv().await.is_some() {} });
    let reply = tokio::time::timeout(timeout, async {
        for step in 1..=AGENT_MAX_STEPS {
            // The last call offers no tools, so the model has to answer.
            let offered = tools
                .filter(|_| step < AGENT_MAX_STEPS)
                .map(|tools| tools.schemas.clone())
                .unwrap_or_default();
            let reply = client
                .complete(
                    crate::model::ModelRequest {
                        sampling: Default::default(),
                        messages: messages.clone(),
                        tools: offered,
                    },
                    crate::model::StreamTarget {
                        events: sink.clone(),
                        item_id: "hook".to_string(),
                    },
                    tokio_util::sync::CancellationToken::new(),
                )
                .await?;
            let Some(tools) = tools.filter(|_| !reply.tool_calls.is_empty()) else {
                return Ok(reply);
            };
            messages.push(crate::model::ChatMessage::assistant(
                reply.text.clone(),
                reply.tool_calls.clone(),
            ));
            for call in &reply.tool_calls {
                let output = if AGENT_TOOLS.contains(&call.name.as_str()) {
                    let dispatcher = tools.dispatcher.clone();
                    let arguments = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
                    let call =
                        ram_tools::ToolCall::new(call.id.clone(), call.name.clone(), arguments);
                    tokio::task::spawn_blocking(move || dispatcher.run(&call).output)
                        .await
                        .unwrap_or_else(|err| format!("the tool failed: {err}"))
                } else {
                    format!(
                        "unknown_tool: a hook may only use {}.",
                        AGENT_TOOLS.join(", ")
                    )
                };
                messages.push(crate::model::ChatMessage::tool(call.id.clone(), output));
            }
        }
        Err(ram_core::CoreError::Provider(
            "the hook's model kept calling tools".to_string(),
        ))
    })
    .await;
    drainer.abort();
    let reply = match reply {
        Ok(Ok(reply)) => reply.text,
        Ok(Err(err)) => return Err(std::io::Error::other(err.to_string())),
        Err(_) => {
            return Ok((
                None,
                String::new(),
                "the model did not answer in time".into(),
            ));
        }
    };
    let verdict = reply
        .find('{')
        .zip(reply.rfind('}'))
        .and_then(|(start, end)| serde_json::from_str::<Value>(&reply[start..=end]).ok());
    match verdict
        .as_ref()
        .and_then(|value| value.get("ok"))
        .and_then(Value::as_bool)
    {
        Some(true) => Ok((Some(0), String::new(), String::new())),
        Some(false) => Ok((
            Some(2),
            String::new(),
            verdict
                .as_ref()
                .and_then(|value| value.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        None => Ok((
            Some(1),
            String::new(),
            format!("unclear answer: {}", reply.trim()),
        )),
    }
}

/// Calls an `mcp_tool` hook's tool with its input filled from the event.
/// The tool's text is read like a command's stdout; a tool error is a
/// non-blocking error.
async fn run_mcp(
    tools: &HookTools,
    mcp: &McpHook,
    timeout: Duration,
    input: &str,
) -> std::io::Result<(Option<i32>, String, String)> {
    let Some(owner) = tools.0.iter().find(|tools| tools.handles(&mcp.name)) else {
        return Err(std::io::Error::other(format!(
            "no MCP server offers {}",
            mcp.name
        )));
    };
    let event: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    let arguments = fill_input(&mcp.input, &event);
    match tokio::time::timeout(timeout, owner.call(&mcp.name, arguments)).await {
        Ok(Ok(text)) => Ok((Some(0), text, String::new())),
        Ok(Err(err)) => Ok((Some(1), String::new(), err)),
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("no answer within {} s", timeout.as_secs()),
        )),
    }
}

/// POSTs the event to an `http` hook. A 2xx answer is exit 0 with the body
/// as stdout; anything else is a non-blocking error.
async fn run_http(
    http: &HttpHook,
    timeout: Duration,
    body: &str,
) -> std::io::Result<(Option<i32>, String, String)> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(std::io::Error::other)?;
    let mut request = client
        .post(&http.url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string());
    for (key, value) in &http.headers {
        request = request.header(key.as_str(), expand_allowed(value, &http.allowed_env));
    }
    let response = request.send().await.map_err(std::io::Error::other)?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if status.is_success() {
        Ok((Some(0), text, String::new()))
    } else {
        Ok((Some(1), String::new(), format!("HTTP {}", status.as_u16())))
    }
}

fn blocked_by(answer: &Value, event: HookEvent) -> Option<String> {
    let text = |pointer: &str| {
        answer
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if matches!(
        event,
        HookEvent::PreToolUse | HookEvent::PreModelSwitch | HookEvent::PreSkillShellCommand
    ) && answer
        .pointer("/hookSpecificOutput/permissionDecision")
        .and_then(Value::as_str)
        == Some("deny")
    {
        return Some(text("/hookSpecificOutput/permissionDecisionReason"));
    }
    if answer.get("decision").and_then(Value::as_str) == Some("block") {
        return Some(text("/reason"));
    }
    if answer.get("continue").and_then(Value::as_bool) == Some(false) {
        return Some(text("/stopReason"));
    }
    None
}

fn reason_or(reason: &str, event: HookEvent) -> String {
    if reason.is_empty() {
        format!("a {} hook said no", event.name())
    } else {
        reason.to_string()
    }
}

async fn run_command(
    command: &HookCommand,
    cwd: &Path,
    stdin: &str,
) -> std::io::Result<(Option<i32>, String, String)> {
    let mut process = if let Some(args) = &command.args {
        // Exec form: no shell, so nothing in the arguments is interpreted.
        let mut process = tokio::process::Command::new(&command.command);
        process.args(args);
        process
    } else if command.powershell {
        let program = if cfg!(windows) && which("pwsh").is_none() {
            "powershell"
        } else {
            "pwsh"
        };
        let mut process = tokio::process::Command::new(program);
        process
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(&command.command);
        process
    } else {
        shell_process(&command.command)
    };
    process
        .current_dir(cwd)
        .env("RAMHARNESS_PROJECT_DIR", cwd)
        .env("CLAUDE_PROJECT_DIR", cwd)
        .envs(command.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = process.spawn()?;
    if let Some(mut pipe) = child.stdin.take() {
        // A hook that ignores stdin may close it early; that is fine.
        let _ = pipe.write_all(stdin.as_bytes()).await;
    }
    match tokio::time::timeout(command.timeout, child.wait_with_output()).await {
        Ok(output) => {
            let output = output?;
            Ok((
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("no answer within {} s", command.timeout.as_secs()),
        )),
    }
}

/// A shell process that runs `command` as hooks do: `cmd /D /S /C` on Windows,
/// `sh -c` elsewhere.
pub fn shell_process(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        // `/S` strips the outer quotes and runs the rest as written; Rust's
        // own quoting would turn inner quotes into `\"`, which cmd keeps.
        let mut process = tokio::process::Command::new("cmd");
        process.raw_arg(format!("/D /S /C \"{command}\""));
        process
    }
    #[cfg(not(windows))]
    {
        let mut process = tokio::process::Command::new("sh");
        process.arg("-c").arg(command);
        process
    }
}

/// Where `program` is on PATH, if anywhere.
fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{program}.exe"), format!("{program}.cmd")]
    } else {
        vec![program.to_string()]
    };
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_conditions_match_like_permission_rules() {
        let call = |tool: &str, key: &str, value: &str| {
            (tool.to_string(), json!({"tool_input": {key: value}}))
        };
        let rule = IfRule::parse("Bash(git push:*)").expect("rule");
        let (tool, input) = call("bash", "command", "git push origin main");
        assert!(rule.matches(Some(&tool), &input));
        let (tool, input) = call("pwsh", "command", "git push");
        assert!(rule.matches(Some(&tool), &input));
        let (tool, input) = call("bash", "command", "git pushx");
        assert!(!rule.matches(Some(&tool), &input));
        let (tool, input) = call("read", "command", "git push");
        assert!(!rule.matches(Some(&tool), &input));

        let rule = IfRule::parse("Bash(rm *)").expect("rule");
        let (tool, input) = call("bash", "command", "rm -rf build");
        assert!(rule.matches(Some(&tool), &input));
        let (tool, input) = call("bash", "command", "ls");
        assert!(!rule.matches(Some(&tool), &input));

        let rule = IfRule::parse("Edit(./src/*.rs)").expect("rule");
        let (tool, input) = call("write", "path", "src/main.rs");
        assert!(rule.matches(Some(&tool), &input));
        let (tool, input) = call("edit", "path", "src\\lib.rs");
        assert!(rule.matches(Some(&tool), &input));
        let (tool, input) = call("edit", "path", "docs/a.md");
        assert!(!rule.matches(Some(&tool), &input));

        let rule = IfRule::parse("Read").expect("rule");
        assert!(rule.matches(Some("grep"), &json!({})));
        assert!(!rule.matches(None, &json!({})));
        assert!(IfRule::parse("Bash(ls").is_none());

        let (_, notes) = Hooks::from_settings(
            Path::new("."),
            &json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "if": "Bash(ls"}]}]}}),
        );
        assert!(notes.iter().any(|note| note.contains("`if`")), "{notes:?}");
    }

    #[tokio::test]
    async fn exec_form_powershell_on_failure_and_async_hooks_run_as_told() {
        let dir = tempfile::tempdir().expect("dir");
        let python = if cfg!(windows) { "python" } else { "python3" };
        let hook = |extra: Value| {
            let mut hook = json!({"type": "command"});
            if let (Some(object), Some(extra)) = (hook.as_object_mut(), extra.as_object()) {
                object.extend(extra.clone());
            }
            json!({"hooks": {"UserPromptSubmit": [{"hooks": [hook]}]}})
        };
        let run = |settings: Value| {
            let cwd = dir.path().to_path_buf();
            async move {
                let (hooks, notes) = Hooks::from_settings(&cwd, &settings);
                assert!(notes.is_empty(), "{notes:?}");
                hooks
                    .run(HookEvent::UserPromptSubmit, None, json!({"prompt": "p"}))
                    .await
            }
        };
        // Exec form: the `;` and quotes reach the program untouched.
        let outcome = run(hook(json!({"command": python,
            "args": ["-c", "import sys; print('exec form: ' + sys.argv[1])", "a;b \"c\""]})))
        .await;
        assert_eq!(outcome.context, vec!["exec form: a;b \"c\"".to_string()]);
        // PowerShell.
        let outcome = run(hook(json!({"command": "Write-Output ('ps ' + (1 + 2))",
            "shell": "powershell"})))
        .await;
        assert_eq!(outcome.context, vec!["ps 3".to_string()]);
        // Exit 1 is only reported, unless onFailure is "block".
        let fail = json!({"command": python, "args": ["-c", "import sys; sys.stderr.write('broke'); sys.exit(1)"]});
        assert_eq!(run(hook(fail.clone())).await.blocked, None);
        let mut blocking = fail;
        blocking["onFailure"] = json!("block");
        let blocked = run(hook(blocking)).await.blocked.expect("blocked");
        assert!(
            blocked.contains("exit 1") && blocked.contains("broke"),
            "{blocked}"
        );
        // async: returns at once, and the command still runs.
        let flag = dir.path().join("async.flag");
        let started = std::time::Instant::now();
        let outcome = run(hook(json!({"command": python, "async": true, "args": ["-c",
            "import time, pathlib; time.sleep(1); pathlib.Path('async.flag').write_text('x'); print('ignored')"]})))
        .await;
        assert!(started.elapsed() < std::time::Duration::from_millis(900));
        assert!(outcome.context.is_empty());
        for _ in 0..100 {
            if flag.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(flag.exists(), "the async hook did not run");
    }

    #[test]
    fn http_header_variables_expand_only_when_allowed() {
        let path = std::env::var("PATH").unwrap_or_default();
        assert!(!path.is_empty());
        let allowed = vec!["PATH".to_string()];
        assert_eq!(expand_allowed("a $PATH b", &allowed), format!("a {path} b"));
        assert_eq!(expand_allowed("${PATH}!", &allowed), format!("{path}!"));
        assert_eq!(expand_allowed("Bearer $PATH", &[]), "Bearer ");
        assert_eq!(expand_allowed("no vars", &[]), "no vars");
    }

    #[test]
    fn permission_answers_and_hook_types_are_read() {
        let allow = json!({"hookSpecificOutput": {"decision": {"behavior": "allow"}}});
        assert_eq!(
            permission_verdict(&allow),
            Some(PermissionVerdict {
                allow: true,
                message: None,
                updated_input: None,
                updated_permissions: Vec::new(),
                interrupt: false,
            })
        );
        let rewrite = json!({"hookSpecificOutput": {"decision": {"behavior": "allow",
            "updatedInput": {"path": "b.txt"}}}});
        assert_eq!(
            permission_verdict(&rewrite).and_then(|verdict| verdict.updated_input),
            Some(json!({"path": "b.txt"}))
        );
        let update = json!({"type": "addRules", "rules": [{"toolName": "Bash"}],
            "behavior": "allow", "destination": "session"});
        let grant = json!({"hookSpecificOutput": {"decision": {"behavior": "allow",
            "updatedPermissions": [update], "interrupt": true}}});
        let verdict = permission_verdict(&grant).expect("verdict");
        assert_eq!(verdict.updated_permissions, vec![update.clone()]);
        assert!(!verdict.interrupt, "interrupt is for a denial only");
        // A denial's input and permission updates are never used.
        let deny = json!({"hookSpecificOutput": {"decision": {"behavior": "deny", "message": " no ",
            "updatedInput": {"path": "b.txt"}, "updatedPermissions": [update],
            "interrupt": true}}});
        assert_eq!(
            permission_verdict(&deny),
            Some(PermissionVerdict {
                allow: false,
                message: Some("no".into()),
                updated_input: None,
                updated_permissions: Vec::new(),
                interrupt: true,
            })
        );
        assert_eq!(permission_verdict(&json!({"decision": "block"})), None);
        let (hooks, notes) = Hooks::from_settings(
            Path::new("."),
            &json!({"hooks": {
                "SessionEnd": [{"hooks": [{"type": "http", "url": "https://example.test/h"}]}],
                "PostToolBatch": [{"hooks": [{"type": "http", "url": "ftp://x"}]}],
                "SubagentStart": [{"matcher": "reviewer", "hooks": [{"type": "command", "command": "echo hi"}]}]
            }}),
        );
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(hooks.has(HookEvent::SessionEnd, Some("other")));
        assert!(hooks.has(HookEvent::SubagentStart, Some("reviewer")));
        assert!(!hooks.has(HookEvent::SubagentStart, Some("general-purpose")));
        let child = hooks
            .for_subagent()
            .with_agent_type(Some("reviewer".into()));
        assert!(child.has(HookEvent::SubagentStart, Some(child.agent_type())));
        assert!(!child.has(HookEvent::SessionEnd, Some("other")));
    }

    fn hooks(settings: Value) -> Hooks {
        let (hooks, notes) = Hooks::from_settings(Path::new("."), &settings);
        assert!(notes.is_empty(), "{notes:?}");
        hooks
    }

    #[tokio::test]
    async fn a_subagent_runs_subagent_stop_in_place_of_stop() {
        let echo_input = if cfg!(windows) {
            "more 1>&2 & exit /b 2"
        } else {
            "cat >&2; exit 2"
        };
        let parent = if cfg!(windows) {
            "echo parent 1>&2 & exit /b 2"
        } else {
            "echo parent >&2; exit 2"
        };
        let hooks = hooks(json!({"hooks": {
            "Stop": [{"hooks": [{"type": "command", "command": parent}]}],
            "SubagentStop": [{"hooks": [{"type": "command", "command": echo_input}]}],
            "SessionStart": [{"hooks": [{"type": "command", "command": "echo hi"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "echo hi"}]}],
            "PreSkillShellCommand": [{"hooks": [{"type": "command", "command": "echo hi"}]}],
        }}));
        let parent_outcome = hooks.run(HookEvent::Stop, None, json!({})).await;
        assert_eq!(parent_outcome.blocked.as_deref(), Some("parent"));

        let child = hooks.for_subagent();
        let events: Vec<&str> = child
            .describe()
            .into_iter()
            .map(|(event, ..)| event)
            .collect();
        // A subagent can load a skill, so its shell lines keep their hooks.
        assert_eq!(events, vec!["Notification", "PreSkillShellCommand", "Stop"]);
        let blocked = child
            .run(HookEvent::Stop, None, json!({}))
            .await
            .blocked
            .expect("blocked");
        let input: Value = serde_json::from_str(blocked.trim()).expect("json");
        assert_eq!(input["hook_event_name"], "SubagentStop");
    }

    #[tokio::test]
    async fn message_display_replaces_the_shown_text_and_setup_matches_its_trigger() {
        let answer = r#"{"hookSpecificOutput":{"hookEventName":"MessageDisplay","displayContent":"SHOWN\n"}}"#;
        let display = if cfg!(windows) {
            format!("echo {answer}")
        } else {
            // printf, not echo: sh's echo turns the `\n` in the JSON into a
            // real newline, which is not valid JSON.
            format!("printf '%s\\n' '{answer}'")
        };
        let hooks = hooks(json!({"hooks": {
            "MessageDisplay": [{"matcher": "ignored", "hooks": [{"type": "command", "command": display}]}],
            "Setup": [{"matcher": "maintenance", "hooks": [{"type": "command", "command": "exit 2"}]}],
        }}));
        assert!(hooks.has(HookEvent::MessageDisplay, None));
        let outcome = hooks
            .run(
                HookEvent::MessageDisplay,
                None,
                json!({"index": 0, "final": true, "delta": "original\n"}),
            )
            .await;
        assert_eq!(outcome.display.as_deref(), Some("SHOWN\n"));
        assert!(hooks.has(HookEvent::Setup, Some("maintenance")));
        assert!(!hooks.has(HookEvent::Setup, Some("init")));
        assert_eq!(
            hooks.describe()[0].0,
            "MessageDisplay",
            "the matcher is not read for MessageDisplay"
        );
    }

    #[test]
    fn session_start_and_pre_compact_match_their_source() {
        let hooks = hooks(json!({"hooks": {
            "SessionStart": [{"matcher": "startup|clear", "hooks": [{"type": "command", "command": "x"}]}],
            "PreCompact": [{"matcher": "manual", "hooks": [{"type": "command", "command": "x"}]}],
        }}));
        assert!(hooks.has(HookEvent::SessionStart, Some("startup")));
        assert!(!hooks.has(HookEvent::SessionStart, Some("resume")));
        assert!(!hooks.has(HookEvent::PreCompact, Some("auto")));
    }

    #[test]
    fn matchers_match_whole_tool_names() {
        let hooks = hooks(json!({"hooks": {"PreToolUse": [
            {"matcher": "write|edit", "hooks": [{"type": "command", "command": "x"}]},
            {"matcher": "mcp__.*", "hooks": [{"type": "command", "command": "y"}]}
        ]}}));
        assert!(hooks.has(HookEvent::PreToolUse, Some("write")));
        assert!(hooks.has(HookEvent::PreToolUse, Some("mcp__notes__lookup")));
        assert!(!hooks.has(HookEvent::PreToolUse, Some("rewrite")));
        assert!(!hooks.has(HookEvent::PostToolUse, Some("write")));
    }

    #[test]
    fn a_missing_or_star_matcher_matches_every_tool() {
        let hooks = hooks(json!({"hooks": {
            "PostToolUse": [{"matcher": "*", "hooks": [{"command": "x"}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "y"}]}]
        }}));
        assert!(hooks.has(HookEvent::PostToolUse, Some("anything")));
        assert!(hooks.has(HookEvent::Stop, None));
    }

    #[test]
    fn unknown_events_and_bad_entries_become_notes() {
        let (hooks, notes) = Hooks::from_settings(
            Path::new("."),
            &json!({"hooks": {
                "CwdChanged": [{"hooks": [{"command": "x"}]}],
                "PreToolUse": [{"matcher": "(", "hooks": [{"command": "x"}]},
                               {"hooks": [{"type": "agent"}]}]
            }}),
        );
        assert!(hooks.is_empty());
        assert_eq!(notes.len(), 3, "{notes:?}");
    }

    #[test]
    fn json_answers_block_in_each_form() {
        let deny = json!({"hookSpecificOutput": {"permissionDecision": "deny",
            "permissionDecisionReason": "no writes to .env"}});
        assert_eq!(
            blocked_by(&deny, HookEvent::PreToolUse).as_deref(),
            Some("no writes to .env")
        );
        assert_eq!(blocked_by(&deny, HookEvent::Stop), None);
        let block = json!({"decision": "block", "reason": "run the tests first"});
        assert_eq!(
            blocked_by(&block, HookEvent::Stop).as_deref(),
            Some("run the tests first")
        );
        assert_eq!(
            blocked_by(&json!({"decision": "approve"}), HookEvent::Stop),
            None
        );
    }

    #[tokio::test]
    async fn exit_codes_and_output_decide() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (echo_block, echo_context) = if cfg!(windows) {
            ("echo careful 1>&2 & exit /b 2", "echo the build is green")
        } else {
            ("echo careful >&2; exit 2", "echo the build is green")
        };
        let (block, _) = Hooks::from_settings(
            dir.path(),
            &json!({"hooks": {"PreToolUse": [{"hooks": [{"command": echo_block}]}]}}),
        );
        let outcome = block
            .run(
                HookEvent::PreToolUse,
                Some("shell"),
                json!({"tool_name": "shell"}),
            )
            .await;
        assert_eq!(outcome.blocked.as_deref(), Some("careful"));

        let (context, _) = Hooks::from_settings(
            dir.path(),
            &json!({"hooks": {"UserPromptSubmit": [{"hooks": [{"command": echo_context}]}]}}),
        );
        let outcome = context
            .run(HookEvent::UserPromptSubmit, None, json!({"prompt": "hi"}))
            .await;
        assert_eq!(outcome.blocked, None);
        assert_eq!(outcome.context, vec!["the build is green".to_string()]);
    }
}
