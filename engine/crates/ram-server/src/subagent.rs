//! Subagents: the `task` tool runs a self-contained job in a child session.
//!
//! A child is a full session of its own: its own event log under the same
//! root (`<parent>-task-<n>`), the parent's provider, routing, policy,
//! approver and checkpoints, and a fresh context holding only the task's
//! prompt. The parent's model sees the child's final answer, which the
//! parent's log records as the tool result; the child's own log records
//! everything it did, so nothing it did is invisible to an audit.
//!
//! Children cannot start subagents. Several `task` calls in one step run in
//! parallel.
//!
//! `send_message` (Claude Code's SendMessage) continues a finished child: its
//! session is reopened from its own log, so it keeps everything it read and
//! did, and the message is its next prompt.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::model::ToolSchema;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use ram_tools::ToolClass;
use serde_json::Value;
use serde_json::json;

use crate::provider::AgentOptions;
use crate::provider::ProviderSpec;
use crate::provider::user_home;
use ram_agent::agents::AgentDef;

/// The tool name.
pub const TASK_TOOL: &str = "task";

/// Continues a finished subagent.
pub const SEND_TOOL: &str = "send_message";

/// How a child was started, so a later message runs it the same way.
#[derive(Clone)]
struct Child {
    spec: ProviderSpec,
    options: AgentOptions,
    workspace: PathBuf,
}

/// Opens every child's prompt. Small models otherwise end with "found it"
/// and leave the finding out, and the parent then guesses (ADR 0020).
pub const BRIEF: &str = "You are a subagent. Your final reply is the only thing the agent that \
                         started you will see, so put every finding it needs in that reply, \
                         quoting exact values, names and paths.\n\nTask:\n";

/// How long one subagent may run.
pub const SUBAGENT_TIMEOUT: Duration = Duration::from_secs(900);

/// Starts child sessions for `task` calls.
pub struct Subagents {
    spec: ProviderSpec,
    workspace: PathBuf,
    /// The child's options: the parent's, with subagents off.
    options: AgentOptions,
    root: PathBuf,
    parent: String,
    next: Arc<AtomicU32>,
    /// Custom agent types from `.claude/agents` and `.ramharness/agents`.
    agents: Arc<Vec<AgentDef>>,
    /// The parent's mode: a child starts in the parent's current plan and
    /// permission mode.
    mode: Arc<ram_agent::mode::ModeSwitch>,
    /// Children started by this process, by session id.
    children: Arc<std::sync::Mutex<std::collections::HashMap<String, Child>>>,
    /// The parent's hooks, for `WorktreeCreate` and `WorktreeRemove`.
    hooks: Arc<ram_agent::hooks::Hooks>,
    /// The lead's agent team: `send_message` reaches teammates by name.
    team: Option<Arc<crate::team::Team>>,
}

impl Subagents {
    pub fn new(
        spec: ProviderSpec,
        workspace: PathBuf,
        parent_options: &AgentOptions,
        mode: Arc<ram_agent::mode::ModeSwitch>,
        root: PathBuf,
        parent: String,
        hooks: ram_agent::hooks::Hooks,
    ) -> Self {
        let mut options = parent_options.clone();
        options.subagents = None;
        options.is_subagent = true;
        // A child has its own switch, set from the parent's at each call.
        options.mode = None;
        options.logged_mode = None;
        options.schedules = None;
        options.model_switch = None;
        options.prompt_shell = None;
        options.pages = crate::web::FoundPages::default();
        options.place = None;
        let agents = ram_agent::agents::discover(&workspace, user_home().as_deref());
        Self {
            spec,
            workspace,
            options,
            root,
            parent,
            next: Arc::new(AtomicU32::new(1)),
            agents: Arc::new(agents),
            mode,
            children: Arc::default(),
            hooks: Arc::new(hooks),
            team: None,
        }
    }

    /// `send_message` also reaches this team's teammates.
    pub fn with_team(mut self, team: Arc<crate::team::Team>) -> Self {
        self.team = Some(team);
        self
    }

    /// `send_message`: the child's next turn, from its own log.
    fn send(&self, arguments: &Value) -> ExternalCallFuture {
        let text = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let (to, message) = (text("to"), text("message"));
        if let Some(team) = &self.team
            && team.is_member(&to.to_ascii_lowercase())
        {
            let sent = team.deliver(crate::team::LEAD, &to.to_ascii_lowercase(), &message);
            return Box::pin(async move { sent });
        }
        let own = format!("{}-task-", self.parent);
        if message.is_empty() {
            return Box::pin(async { Err("invalid_arguments: `message` is empty.".to_string()) });
        }
        if !to.starts_with(&own) || to.contains(['/', '\\']) || !self.root.join(&to).is_dir() {
            let error = format!(
                "invalid_arguments: no subagent {to:?} of this session.\nRemedy: use the id from \
                 a task result's last line, `[subagent session {own}N]`."
            );
            return Box::pin(async move { Err(error) });
        }
        let known = self
            .children
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&to)
            .cloned();
        let Child {
            spec,
            mut options,
            workspace,
        } = known.unwrap_or_else(|| Child {
            spec: self.spec.clone(),
            options: self.options.clone(),
            workspace: self.workspace.clone(),
        });
        // A worktree the child left unchanged was removed: go on in the workspace.
        let workspace = if workspace.is_dir() {
            workspace
        } else {
            self.workspace.clone()
        };
        let mode = self.mode.mode();
        options.plan = mode.plan;
        options.permission_mode = mode.permission;
        let root = self.root.clone();
        Box::pin(async move {
            let history = {
                let (root, to) = (root.clone(), to.clone());
                tokio::task::spawn_blocking(move || ram_core::history_from_log(&root, &to))
                    .await
                    .map_err(|err| format!("subagent_failed: {err}"))?
                    .map_err(|err| format!("subagent_failed: {err}"))?
            };
            let provider = spec
                .build_for(&workspace, &options)
                .map_err(|err| format!("subagent_failed: {err}"))?;
            let session = SessionActor::spawn(
                SessionConfig::new(&root, provider)
                    .with_session_id(to.clone())
                    .with_agent_id("subagent")
                    .with_log_history(history),
            )
            .map_err(|err| match err {
                ram_core::CoreError::SessionAlreadyOpen(_) => format!(
                    "subagent_busy: {to} is still running.\nRemedy: wait for its result \
                     (job_output for a background task), then send the message."
                ),
                err => format!("subagent_failed: {err}"),
            })?;
            let outcome = run_once(session, message).await;
            tool_result(outcome, &to, "")
        })
    }
}

/// Runs one prompt in a child session, then closes it.
async fn run_once(
    session: ram_core::SessionHandle,
    prompt: String,
) -> Result<ram_core::TurnSummary, ram_core::CoreError> {
    let outcome = match session.prompt(prompt).await {
        Ok(turn) => turn.wait().await,
        Err(err) => Err(err),
    };
    let _ = session.shutdown().await;
    outcome
}

/// A child's outcome as the tool's result, with the footer that names the
/// session (and its worktree).
fn tool_result(
    outcome: Result<ram_core::TurnSummary, ram_core::CoreError>,
    session_id: &str,
    tree_note: &str,
) -> Result<String, String> {
    let summary = outcome.map_err(|err| format!("subagent_failed: {err}{tree_note}"))?;
    let footer = format!("\n\n[subagent session {session_id}{tree_note}]");
    match summary.status {
        TurnStatus::Completed => Ok(format!("{}{footer}", summary.message)),
        status => Err(format!(
            "subagent_failed: the subagent's turn ended as {status:?}: {}{footer}",
            summary.message
        )),
    }
}

/// The child's options for an agent type: its prompt added, its tools only.
pub(crate) fn options_for(options: &AgentOptions, agent: &AgentDef) -> AgentOptions {
    let mut options = options.clone();
    if !agent.prompt.is_empty() {
        let prompt = match options.overrides.append_system_prompt.take() {
            Some(before) => format!("{before}\n\n{}", agent.prompt),
            None => agent.prompt.clone(),
        };
        options.overrides.append_system_prompt = Some(prompt);
    }
    if let Some(tools) = &agent.tools {
        let mut names: Vec<String> = Vec::new();
        for tool in tools {
            for name in ram_policy::settings::bare_tool_names(tool).unwrap_or_default() {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        options.overrides.only_tools = Some(names);
    }
    let home = crate::provider::user_home();
    for entry in &agent.disallowed_tools {
        match ram_policy::settings::rules_from_entries(
            std::slice::from_ref(entry),
            ram_policy::Decision::Deny,
            home.as_deref(),
        ) {
            Ok(rules) => options.overrides.rules.extend(rules),
            Err(err) => {
                ram_events::notice!("agent {}: disallowedTools {entry}: {err}", agent.name)
            }
        }
        (options.overrides.removed_tools)
            .extend(ram_policy::settings::bare_tool_names(entry).unwrap_or_default());
    }
    options
}

/// Claude Code's model names. Unless the routing file's `models` maps one,
/// an agent that names it runs on the parent's route.
const CLAUDE_MODEL_NAMES: &[&str] = &["sonnet", "opus", "haiku", "fable"];

/// The route an agent's `model:` line asks for; `None` keeps the parent's.
///
/// In order: no line or `inherit` keeps the parent's route; a name in the
/// routing file's `models` is that route; a Claude Code name (`haiku`) not
/// mapped there keeps the parent's; `provider:model` with a known provider
/// is that route; anything else is a model of the parent's provider (Ollama
/// tags contain `:`). Choosing another provider sends the workspace's code
/// there, so only an agent from the home folder may (`trusted`); a
/// workspace's agent may change only the model, as the routing file is
/// never read from a workspace (ADR 0025).
pub(crate) fn route_for(
    parent: &ProviderSpec,
    models: &std::collections::BTreeMap<String, ProviderSpec>,
    agent: &AgentDef,
    trusted: bool,
) -> Result<Option<ProviderSpec>, String> {
    let Some(model) = agent.model.as_deref().map(str::trim) else {
        return Ok(None);
    };
    if model.is_empty() || model.eq_ignore_ascii_case("inherit") {
        return Ok(None);
    }
    if let Some(route) = models.get(model) {
        return Ok(Some(route.clone()));
    }
    if CLAUDE_MODEL_NAMES.contains(&model.to_ascii_lowercase().as_str()) {
        return Ok(None);
    }
    let named = model
        .split_once(':')
        .filter(|(name, rest)| !rest.is_empty() && ProviderSpec::names().contains(name))
        .and_then(|_| ProviderSpec::parse_route(model).ok());
    let route = match named {
        Some(route) if route.name() != parent.name() && !trusted => {
            return Err(format!(
                "policy_denied: agent {:?} names provider {:?}, and only agents in the home \
                 folder may choose a provider.\nRemedy: map a name to that route in the \
                 routing file's `models` and use the name, or move the agent to the home folder.",
                agent.name,
                route.name()
            ));
        }
        Some(route) if route.name() != parent.name() => route,
        // The parent's provider: keep its endpoint and key, change the model.
        Some(route) => with_model(parent, route.model().unwrap_or(model)),
        None => with_model(parent, model),
    };
    Ok((route != *parent).then_some(route))
}

/// The parent's route with another model.
fn with_model(parent: &ProviderSpec, model: &str) -> ProviderSpec {
    match parent {
        ProviderSpec::Echo => ProviderSpec::Echo,
        ProviderSpec::Chat {
            name,
            base_url,
            key_env,
            key_required,
            ..
        } => ProviderSpec::Chat {
            name,
            base_url: base_url.clone(),
            model: model.to_string(),
            key_env: *key_env,
            key_required: *key_required,
        },
    }
}

fn schema(agents: &[AgentDef]) -> ToolSchema {
    let mut description = "Hand a self-contained task to a subagent: a fresh agent with the same \
                      tools and workspace but none of this conversation. It returns only its \
                      final answer, so it pays off for large or independent work whose details \
                      you do not need to see. Do not send one to look around before you start: \
                      you would have to read the same files again to work on them. Do what a \
                      few searches or reads would settle yourself. Put everything the \
                      subagent needs in `prompt`. Several task calls in one step run in \
                      parallel; give them work that does not touch the same files, or use \
                      isolation \"worktree\" so each works on its own copy of the repository."
        .to_string();
    let mut properties = json!({
        "description": {"type": "string", "description": "A few words naming the task."},
        "prompt": {"type": "string", "description": "The complete task for the subagent."},
        "isolation": {"type": "string", "enum": ["worktree"], "description": "worktree: the subagent works in a new git worktree made from the last commit (uncommitted changes are not in it). A worktree with changes is kept and its path and branch are returned; an unchanged one is removed."}
    });
    if !agents.is_empty() {
        description.push_str(
            "\n\nSpecialized agent types (set `subagent_type`; leave it out for a general agent):",
        );
        for agent in agents {
            description.push_str(&format!("\n- {}: {}", agent.name, agent.description));
        }
        let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
        properties["subagent_type"] = json!({
            "type": "string",
            "enum": names,
            "description": "The specialized agent to use; omit for a general agent."
        });
    }
    let schema = ToolSchema {
        name: TASK_TOOL.to_string(),
        description,
        parameters: json!({
            "type": "object",
            "properties": properties,
            "required": ["prompt"],
            "additionalProperties": false
        }),
    };
    ram_agent::jobs::with_background(schema, "subagent")
}

/// The `send_message` schema.
fn send_schema() -> ToolSchema {
    ToolSchema {
        name: SEND_TOOL.to_string(),
        description: "Continue a subagent that finished: it keeps everything it read and did, \
                      and `message` is its next instruction. Use it for a follow-up on the same \
                      work (a correction, the next step, a question about its result) instead of \
                      starting a new task that would begin from nothing. `to` is the id on the \
                      last line of the task result."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "to": {"type": "string", "description": "The subagent session id, as `[subagent session ID]` gave it."},
                "message": {"type": "string", "description": "The next instruction or question."}
            },
            "required": ["to", "message"],
            "additionalProperties": false
        }),
    }
}

impl ExternalTools for Subagents {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let mut send = send_schema();
        if self.team.is_some() {
            send.description.push_str(crate::team::LEAD_SEND_NOTE);
        }
        let schemas = vec![schema(&self.agents), send];
        Box::pin(async move { schemas })
    }

    fn handles(&self, name: &str) -> bool {
        name == TASK_TOOL || name == SEND_TOOL
    }

    /// The child's own calls go through the policy; the delegation itself
    /// changes nothing.
    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        None
    }

    fn timeout(&self, _name: &str) -> Duration {
        SUBAGENT_TIMEOUT
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        if name == SEND_TOOL {
            return self.send(&arguments);
        }
        let prompt = arguments
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        // A resumed parent starts counting again: skip ids already on disk.
        let session_id = loop {
            let number = self.next.fetch_add(1, Ordering::Relaxed);
            let id = format!("{}-task-{number}", self.parent);
            if !self.root.join(&id).exists() {
                break id;
            }
        };
        let isolation = arguments
            .get("isolation")
            .and_then(Value::as_str)
            .map(str::to_string);
        let agent_type = arguments
            .get("subagent_type")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "general-purpose");
        let mut spec = self.spec.clone();
        let mut options = match agent_type {
            None => self.options.clone(),
            Some(name) => match self.agents.iter().find(|agent| agent.name == name) {
                Some(agent) => {
                    let trusted = !agent.file.starts_with(&self.workspace);
                    match route_for(&self.spec, &self.options.routing.models, agent, trusted) {
                        Ok(Some(route)) => {
                            spec = route;
                            let mut options = options_for(&self.options, agent);
                            // A variant tunes the parent's route, not this one.
                            options.variant = None;
                            options
                        }
                        Ok(None) => options_for(&self.options, agent),
                        Err(error) => return Box::pin(async move { Err(error) }),
                    }
                }
                None => {
                    let known: Vec<&str> = self
                        .agents
                        .iter()
                        .map(|agent| agent.name.as_str())
                        .collect();
                    let error = format!(
                        "invalid_arguments: unknown subagent_type {name:?}.\nRemedy: use one of: {}, or leave it out.",
                        if known.is_empty() {
                            "none defined".to_string()
                        } else {
                            known.join(", ")
                        }
                    );
                    return Box::pin(async move { Err(error) });
                }
            },
        };
        options.subagent_type = agent_type.map(str::to_string);
        let mode = self.mode.mode();
        options.plan = mode.plan;
        options.permission_mode = mode.permission;
        let workspace = self.workspace.clone();
        let root = self.root.clone();
        let children = self.children.clone();
        let hooks = self.hooks.clone();
        Box::pin(async move {
            if prompt.is_empty() {
                return Err("invalid_arguments: `prompt` is required.".to_string());
            }
            let worktree = match isolation.as_deref() {
                None => None,
                Some("worktree") => {
                    let (workspace, parent, name) = (
                        workspace.clone(),
                        root.join("worktrees"),
                        session_id.clone(),
                    );
                    let made =
                        crate::worktree::create_with_hooks(&hooks, workspace, parent, name).await;
                    Some(made.map_err(|err| {
                        format!("worktree_failed: {err}.\nRemedy: run the task without isolation.")
                    })?)
                }
                Some(other) => {
                    return Err(format!(
                        "invalid_arguments: unknown isolation {other:?}; use \"worktree\"."
                    ));
                }
            };
            let child_workspace = worktree
                .as_ref()
                .map_or(workspace, |tree| tree.workspace.clone());
            let provider = spec
                .build_for(&child_workspace, &options)
                .map_err(|err| format!("subagent_failed: {err}"))?;
            children
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(
                    session_id.clone(),
                    Child {
                        spec: spec.clone(),
                        options: options.clone(),
                        workspace: child_workspace.clone(),
                    },
                );
            let session = SessionActor::spawn(
                SessionConfig::new(&root, provider)
                    .with_session_id(session_id.clone())
                    .with_agent_id("subagent"),
            )
            .map_err(|err| format!("subagent_failed: {err}"))?;
            let outcome = run_once(session, format!("{BRIEF}{prompt}")).await;
            let tree_note = match worktree {
                Some(tree) => format!("; {}", tree.finish_with_hooks(&hooks).await),
                None => String::new(),
            };
            tool_result(outcome, &session_id, &tree_note)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn route(text: &str) -> ProviderSpec {
        ProviderSpec::parse_route(text).unwrap_or_else(|err| panic!("{text}: {err}"))
    }

    fn agent(model: Option<&str>) -> AgentDef {
        AgentDef {
            name: "reviewer".to_string(),
            description: "Reviews".to_string(),
            tools: None,
            disallowed_tools: Vec::new(),
            model: model.map(str::to_string),
            prompt: String::new(),
            file: PathBuf::from("reviewer.md"),
        }
    }

    #[test]
    fn an_agents_disallowed_tools_are_taken_away() {
        let mut reviewer = agent(None);
        reviewer.disallowed_tools = vec!["Write".to_string(), "Bash(git push:*)".to_string()];
        let options = options_for(&AgentOptions::default(), &reviewer);
        let removed = &options.overrides.removed_tools;
        assert!(removed.contains(&"write".to_string()), "{removed:?}");
        assert!(!removed.contains(&"bash".to_string()), "{removed:?}");
        let denied = |tool: &str| {
            (options.overrides.rules.iter()).any(|rule| {
                rule.tool.as_deref() == Some(tool) && rule.decision == ram_policy::Decision::Deny
            })
        };
        assert!(denied("write") && denied("bash"));
    }

    #[test]
    fn an_agents_model_line_picks_its_route() {
        let parent = route("nim:qwen/qwen4-35b-a3b");
        let mut models = BTreeMap::new();
        models.insert(
            "haiku".to_string(),
            route("nim:nvidia/nemotron-3.5-bolt-e4b"),
        );
        let pick = |model: Option<&str>, trusted: bool| {
            route_for(&parent, &models, &agent(model), trusted)
        };
        // No line, inherit, the parent's own route, or an unmapped Claude name.
        for model in [
            None,
            Some("inherit"),
            Some("nim:qwen/qwen4-35b-a3b"),
            Some("opus"),
        ] {
            assert_eq!(pick(model, false), Ok(None), "{model:?}");
        }
        // A mapped name, even from a workspace agent.
        assert_eq!(
            pick(Some("haiku"), false),
            Ok(Some(route("nim:nvidia/nemotron-3.5-bolt-e4b")))
        );
        // A bare model stays on the parent's provider, `:` and all.
        assert_eq!(
            pick(Some("qwen3:8b"), false),
            Ok(Some(route("nim:qwen3:8b")))
        );
        // Another provider: only from the home folder.
        assert_eq!(
            pick(Some("gemini:gemini-3.5-flash-lite"), true),
            Ok(Some(route("gemini:gemini-3.5-flash-lite")))
        );
        let refused = pick(Some("gemini:gemini-3.5-flash-lite"), false)
            .err()
            .unwrap_or_default();
        assert!(refused.starts_with("policy_denied:"), "{refused}");
        // The same provider with another model is fine from a workspace.
        assert_eq!(
            pick(Some("nim:nvidia/nemotron-3.5-bolt-e4b"), false),
            Ok(Some(route("nim:nvidia/nemotron-3.5-bolt-e4b")))
        );
    }
}
