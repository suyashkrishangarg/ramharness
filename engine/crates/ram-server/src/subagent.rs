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
}

impl Subagents {
    pub fn new(
        spec: ProviderSpec,
        workspace: PathBuf,
        parent_options: &AgentOptions,
        mode: Arc<ram_agent::mode::ModeSwitch>,
        root: PathBuf,
        parent: String,
    ) -> Self {
        let mut options = parent_options.clone();
        options.subagents = None;
        options.is_subagent = true;
        // A child has its own switch, set from the parent's at each call.
        options.mode = None;
        options.logged_mode = None;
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
        }
    }
}

/// The child's options for an agent type: its prompt added, its tools only.
fn options_for(options: &AgentOptions, agent: &AgentDef) -> AgentOptions {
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
    options
}

fn schema(agents: &[AgentDef]) -> ToolSchema {
    let mut description = "Hand a self-contained task to a subagent: a fresh agent with the same \
                      tools and workspace but none of this conversation. It returns only its \
                      final answer, so use it for work whose details you do not need to see, \
                      such as a broad search or an independent change. Put everything the \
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

impl ExternalTools for Subagents {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let schema = schema(&self.agents);
        Box::pin(async move { vec![schema] })
    }

    fn handles(&self, name: &str) -> bool {
        name == TASK_TOOL
    }

    /// The child's own calls go through the policy; the delegation itself
    /// changes nothing.
    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        None
    }

    fn timeout(&self, _name: &str) -> Duration {
        SUBAGENT_TIMEOUT
    }

    fn call(&self, _name: &str, arguments: Value) -> ExternalCallFuture {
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
        let mut options = match agent_type {
            None => self.options.clone(),
            Some(name) => match self.agents.iter().find(|agent| agent.name == name) {
                Some(agent) => options_for(&self.options, agent),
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
        let mode = self.mode.mode();
        options.plan = mode.plan;
        options.permission_mode = mode.permission;
        let spec = self.spec.clone();
        let workspace = self.workspace.clone();
        let root = self.root.clone();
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
                    let made = tokio::task::spawn_blocking(move || {
                        crate::worktree::create(&workspace, &parent, &name)
                    })
                    .await
                    .map_err(|err| format!("subagent_failed: {err}"))?;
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
            let session = SessionActor::spawn(
                SessionConfig::new(&root, provider)
                    .with_session_id(session_id.clone())
                    .with_agent_id("subagent"),
            )
            .map_err(|err| format!("subagent_failed: {err}"))?;
            let outcome = match session.prompt(format!("{BRIEF}{prompt}")).await {
                Ok(turn) => turn.wait().await,
                Err(err) => Err(err),
            };
            let _ = session.shutdown().await;
            let tree_note = match worktree {
                Some(tree) => tokio::task::spawn_blocking(move || tree.finish())
                    .await
                    .map(|note| format!("; {note}"))
                    .unwrap_or_default(),
                None => String::new(),
            };
            let summary = outcome.map_err(|err| format!("subagent_failed: {err}{tree_note}"))?;
            let footer = format!("\n\n[subagent session {session_id}{tree_note}]");
            match summary.status {
                TurnStatus::Completed => Ok(format!("{}{footer}", summary.message)),
                status => Err(format!(
                    "subagent_failed: the subagent's turn ended as {status:?}: {}{footer}",
                    summary.message
                )),
            }
        })
    }
}
