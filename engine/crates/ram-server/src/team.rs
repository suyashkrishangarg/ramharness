//! Agent teams (Claude Code's experimental agent teams, ADR 0046).
//!
//! A team is one lead session and up to [`MAX_TEAMMATES`] teammates. Each
//! teammate is a session of its own (`<lead>-team-<name>`, its own log)
//! that keeps running in the background. Members talk with `send_message`
//! and share a task list. Turn it on with `RAMHARNESS_AGENT_TEAMS=1` (or
//! Claude Code's `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`).
//!
//! - The lead gets `spawn_teammate`, `team_wait` and the task tools.
//!   Its `send_message` reaches teammates by name as well as subagents.
//! - A teammate gets `send_message` (to `lead` or a teammate) and the task
//!   tools. Teammates cannot start teammates or subagents.
//! - A teammate whose turn ends runs the lead's `TeammateIdle` hooks. Exit 2
//!   or `decision: "block"` gives it the reason as its next prompt. Otherwise
//!   it goes idle and its final reply reaches the lead. A message wakes it.
//! - Messages reach a member before its next step. A lead with working
//!   teammates waits for them instead of ending its turn (`ram_agent::team`).
//! - The task list is `<root>/teams/<team>/tasks.json`. A task is
//!   `pending`, `in_progress` or `completed`, may wait on other tasks
//!   (`blocked_by`), and is claimed by setting its owner. `TaskCreated` and
//!   `TaskCompleted` hooks may refuse a change.
//! - `<root>/teams/<team>/config.json` lists the members.
//! - Teammates stop when the lead's session closes (an idle one costs
//!   nothing until a message wakes it). They are not restored
//!   when the lead's session is resumed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ram_agent::agents::AgentDef;
use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::hooks::HookEvent;
use ram_agent::hooks::Hooks;
use ram_agent::model::ToolSchema;
use ram_agent::team::Inbox;
use ram_agent::team::TeamLink;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_tools::ToolClass;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::provider::AgentOptions;
use crate::provider::ProviderSpec;

pub const SPAWN_TOOL: &str = "spawn_teammate";
pub const WAIT_TOOL: &str = "team_wait";
pub const TASK_CREATE: &str = "task_create";
pub const TASK_LIST: &str = "task_list";
pub const TASK_GET: &str = "task_get";
pub const TASK_UPDATE: &str = "task_update";

/// The lead's name in messages and task owners.
pub const LEAD: &str = "lead";

/// How many teammates one lead may have at once.
pub const MAX_TEAMMATES: usize = 8;

/// `team_wait`'s default and longest wait.
const WAIT_DEFAULT_SECS: u64 = 600;
const WAIT_MAX_SECS: u64 = 1800;

/// How many times in a row `TeammateIdle` hooks may keep a teammate going.
const MAX_IDLE_BLOCKS: u32 = 5;

/// Whether agent teams are on (the environment, as in Claude Code).
pub fn enabled() -> bool {
    [
        "RAMHARNESS_AGENT_TEAMS",
        "CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS",
    ]
    .iter()
    .any(|name| std::env::var(name).is_ok_and(|value| value.trim() == "1"))
}

/// A teammate's place in the team, carried in its [`AgentOptions`].
#[derive(Clone)]
pub struct TeamSeat {
    pub team: Arc<Team>,
    pub me: String,
    pub inbox: Arc<Inbox>,
}

impl TeamSeat {
    pub fn link(&self) -> TeamLink {
        TeamLink::member(self.inbox.clone())
    }

    pub fn tools(&self) -> Arc<dyn ExternalTools> {
        Arc::new(TeamTools {
            team: self.team.clone(),
            me: self.me.clone(),
        })
    }
}

struct Member {
    session_id: String,
    agent_type: Option<String>,
    inbox: Arc<Inbox>,
    working: Arc<AtomicBool>,
    stop: CancellationToken,
}

/// The teams of a server's sessions, by lead session, so clients can list
/// teammates and message them (`team/list`, `team/message`).
#[derive(Default)]
pub struct TeamDirectory(Mutex<std::collections::HashMap<String, Weak<Team>>>);

impl TeamDirectory {
    pub fn register(&self, lead_session: &str, team: &Arc<Team>) {
        self.lock()
            .insert(lead_session.to_string(), Arc::downgrade(team));
    }

    /// The lead session's team, while it lives.
    pub fn get(&self, lead_session: &str) -> Option<Arc<Team>> {
        self.lock().get(lead_session).and_then(Weak::upgrade)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Weak<Team>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// One shared task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Task {
    pub id: u32,
    pub subject: String,
    #[serde(default)]
    pub description: String,
    pub status: String,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub blocked_by: Vec<u32>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Board {
    next: u32,
    tasks: Vec<Task>,
}

impl Board {
    /// The tasks `task` still waits for.
    fn waiting_on(&self, task: &Task) -> Vec<u32> {
        task.blocked_by
            .iter()
            .copied()
            .filter(|id| {
                self.tasks
                    .iter()
                    .any(|other| other.id == *id && other.status != "completed")
            })
            .collect()
    }

    fn line(&self, task: &Task) -> String {
        let mut line = format!("#{} [{}] {}", task.id, task.status, task.subject);
        if let Some(owner) = &task.owner {
            line.push_str(&format!(" (owner {owner})"));
        }
        let waiting = self.waiting_on(task);
        if !waiting.is_empty() {
            let ids: Vec<String> = waiting.iter().map(|id| format!("#{id}")).collect();
            line.push_str(&format!(" blocked by {}", ids.join(", ")));
        }
        line
    }
}

/// How the team starts teammates: the lead's provider and options.
pub struct TeamParts {
    pub spec: ProviderSpec,
    pub workspace: PathBuf,
    /// The lead's options, made into a teammate's by [`Team::new`].
    pub options: AgentOptions,
    pub root: PathBuf,
    pub lead_session: String,
    pub mode: Arc<ram_agent::mode::ModeSwitch>,
    pub hooks: Arc<Hooks>,
    pub agents: Arc<Vec<AgentDef>>,
}

/// One lead's team.
pub struct Team {
    name: String,
    dir: PathBuf,
    parts: TeamParts,
    lead_inbox: Arc<Inbox>,
    members: Mutex<BTreeMap<String, Member>>,
    board: Mutex<Board>,
    me: Weak<Team>,
}

impl Team {
    pub fn new(mut parts: TeamParts) -> Arc<Self> {
        let options = &mut parts.options;
        options.subagents = None;
        options.is_subagent = true;
        options.mode = None;
        options.logged_mode = None;
        options.schedules = None;
        options.model_switch = None;
        options.prompt_shell = None;
        options.pages = crate::web::FoundPages::default();
        options.team = None;
        options.monitors = false;
        let short: String = parts.lead_session.chars().take(8).collect();
        let name = format!("session-{short}");
        let dir = parts.root.join("teams").join(&name);
        let board = std::fs::read_to_string(dir.join("tasks.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Arc::new_cyclic(|me| Self {
            name,
            dir,
            parts,
            lead_inbox: Arc::new(Inbox::default()),
            members: Mutex::new(BTreeMap::new()),
            board: Mutex::new(board),
            me: me.clone(),
        })
    }

    /// The lead's link: its messages, and the teammates it waits for.
    pub fn lead_link(self: &Arc<Self>) -> TeamLink {
        let team = Arc::downgrade(self);
        TeamLink {
            inbox: self.lead_inbox.clone(),
            working: Arc::new(move || {
                team.upgrade()
                    .map(|team| team.working())
                    .unwrap_or_default()
            }),
        }
    }

    /// The lead's tools. Dropping them (the lead's session closing) stops
    /// every teammate.
    pub fn lead_tools(self: &Arc<Self>) -> Arc<dyn ExternalTools> {
        Arc::new(LeadTools {
            tools: TeamTools {
                team: self.clone(),
                me: LEAD.to_string(),
            },
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The team's name and its teammates, for clients (`team/list`).
    pub fn roster(&self) -> Value {
        let members: Vec<Value> = self
            .members()
            .iter()
            .map(|(name, member)| {
                json!({
                    "name": name,
                    "session_id": member.session_id,
                    "agent_type": member.agent_type,
                    "working": member.working.load(Ordering::SeqCst),
                })
            })
            .collect();
        json!({ "team": self.name, "members": members })
    }

    fn members(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Member>> {
        self.members
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn board(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The teammates whose turn is running.
    fn working(&self) -> Vec<String> {
        self.members()
            .iter()
            .filter(|(_, member)| member.working.load(Ordering::SeqCst))
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub fn is_member(&self, name: &str) -> bool {
        self.members().contains_key(name)
    }

    /// Leaves `text` from `from` for `to` (`lead` or a teammate).
    pub fn deliver(&self, from: &str, to: &str, text: &str) -> Result<String, String> {
        if text.trim().is_empty() {
            return Err("invalid_arguments: `message` is empty.".to_string());
        }
        if to == from {
            return Err("invalid_arguments: that is you.".to_string());
        }
        if to == LEAD {
            self.lead_inbox.push(from, text);
            return Ok("sent to lead".to_string());
        }
        let inbox = self.members().get(to).map(|member| member.inbox.clone());
        match inbox {
            Some(inbox) => {
                inbox.push(from, text);
                Ok(format!("sent to {to}"))
            }
            None => {
                let mut names: Vec<String> = self.members().keys().cloned().collect();
                if from != LEAD {
                    names.insert(0, LEAD.to_string());
                }
                names.retain(|name| name != from);
                Err(format!(
                    "invalid_arguments: no teammate {to:?}.\nRemedy: send to one of: {}.",
                    if names.is_empty() {
                        "nobody yet".to_string()
                    } else {
                        names.join(", ")
                    }
                ))
            }
        }
    }

    fn write_config(&self) {
        let members: Vec<Value> = self
            .members()
            .iter()
            .map(|(name, member)| {
                json!({
                    "name": name,
                    "agent_id": member.session_id,
                    "agent_type": member.agent_type.clone().unwrap_or_else(|| "teammate".to_string()),
                })
            })
            .collect();
        let mut all = vec![json!({
            "name": LEAD,
            "agent_id": self.parts.lead_session,
            "agent_type": "team-lead",
        })];
        all.extend(members);
        let config = json!({"name": self.name, "members": all});
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(
            self.dir.join("config.json"),
            serde_json::to_string_pretty(&config).unwrap_or_default() + "\n",
        );
    }

    fn save_board(&self, board: &Board) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir)
            .and_then(|()| {
                std::fs::write(
                    self.dir.join("tasks.json"),
                    serde_json::to_string_pretty(board).unwrap_or_default() + "\n",
                )
            })
            .map_err(|err| format!("io: the task list was not saved: {err}"))
    }

    /// Stops every teammate.
    fn stop_all(&self) {
        for member in self.members().values() {
            member.stop.cancel();
        }
    }

    /// Starts teammate `name` on `prompt`.
    async fn spawn(&self, arguments: &Value) -> Result<String, String> {
        let text = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let (name, prompt) = (text("name").to_ascii_lowercase(), text("prompt"));
        let valid = name.len() <= 32
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !valid || name == LEAD {
            return Err(format!(
                "invalid_arguments: name {name:?} must be 1 to 32 lowercase letters, digits, - or _, start with a letter, and not be \"lead\"."
            ));
        }
        if prompt.is_empty() {
            return Err("invalid_arguments: `prompt` is required.".to_string());
        }
        {
            let members = self.members();
            if members.contains_key(&name) {
                return Err(format!(
                    "invalid_arguments: {name} is already on the team.\nRemedy: send_message to it, or choose another name."
                ));
            }
            if members.len() >= MAX_TEAMMATES {
                return Err(format!(
                    "team_full: a team has at most {MAX_TEAMMATES} teammates.\nRemedy: give more work to an idle teammate with send_message."
                ));
            }
        }
        let team = self
            .me
            .upgrade()
            .ok_or_else(|| "team_closed: the lead's session closed.".to_string())?;
        let agent_type = arguments
            .get("subagent_type")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "general-purpose")
            .map(str::to_string);
        let (mut spec, mut options) = (self.parts.spec.clone(), self.parts.options.clone());
        if let Some(wanted) = &agent_type {
            let Some(agent) = self.parts.agents.iter().find(|agent| &agent.name == wanted) else {
                return Err(format!(
                    "invalid_arguments: unknown subagent_type {wanted:?}."
                ));
            };
            let trusted = !agent.file.starts_with(&self.parts.workspace);
            if let Some(route) = crate::subagent::route_for(
                &self.parts.spec,
                &self.parts.options.routing.models,
                agent,
                trusted,
            )? {
                spec = route;
                options.variant = None;
            }
            options = crate::subagent::options_for(&options, agent);
        }
        options.subagent_type = agent_type.clone();
        let mode = self.parts.mode.mode();
        options.plan = mode.plan;
        options.permission_mode = mode.permission;
        let inbox = Arc::new(Inbox::default());
        options.team = Some(TeamSeat {
            team: team.clone(),
            me: name.clone(),
            inbox: inbox.clone(),
        });
        let session_id = {
            let base = format!("{}-team-{name}", self.parts.lead_session);
            let mut id = base.clone();
            let mut n = 2;
            while self.parts.root.join(&id).exists() {
                id = format!("{base}-{n}");
                n += 1;
            }
            id
        };
        let provider = spec
            .build_for(&self.parts.workspace, &options)
            .map_err(|err| format!("teammate_failed: {err}"))?;
        let session = SessionActor::spawn(
            SessionConfig::new(&self.parts.root, provider)
                .with_session_id(session_id.clone())
                .with_agent_id("teammate"),
        )
        .map_err(|err| format!("teammate_failed: {err}"))?;
        let working = Arc::new(AtomicBool::new(true));
        let stop = CancellationToken::new();
        self.members().insert(
            name.clone(),
            Member {
                session_id: session_id.clone(),
                agent_type,
                inbox: inbox.clone(),
                working: working.clone(),
                stop: stop.clone(),
            },
        );
        self.write_config();
        let others: Vec<String> = self
            .members()
            .keys()
            .filter(|other| **other != name)
            .cloned()
            .collect();
        let brief = format!(
            "You are {name}, a teammate in an agent team. The lead is `lead`{}. Use task_list, \
             task_update and task_create for the shared task list (claim a task by setting \
             yourself as owner), and send_message to reach the lead or a teammate. When you are \
             done, reply with your result: the lead gets your final reply. A message to you \
             starts your next turn.\n\nTask:\n{prompt}",
            if others.is_empty() {
                String::new()
            } else {
                format!("; the other teammates are {}", others.join(", "))
            }
        );
        tokio::spawn(drive(
            team,
            name.clone(),
            session,
            brief,
            inbox,
            working,
            stop,
        ));
        Ok(format!(
            "{name} started (session {session_id}). It works in the background. Its messages, \
             and its final reply when it goes idle, reach you as notes. To wait for them, call \
             team_wait (or reply without a tool call); do not run commands to wait."
        ))
    }

    /// `team_wait`: the lead's messages, waiting up to `timeout_secs` for
    /// one while teammates work.
    async fn wait(&self, arguments: &Value) -> String {
        let secs = arguments
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(WAIT_DEFAULT_SECS)
            .clamp(1, WAIT_MAX_SECS);
        if self.lead_inbox.is_empty() && self.working().is_empty() {
            return "no messages, and no teammate is working.".to_string();
        }
        let never = CancellationToken::new();
        self.lead_inbox
            .wait(&never, Duration::from_secs(secs))
            .await;
        match self.lead_inbox.take() {
            Some(text) => {
                let working = self.working();
                if working.is_empty() {
                    format!("{text}\n\n[team] No teammate is working now.")
                } else {
                    format!("{text}\n\n[team] Still working: {}.", working.join(", "))
                }
            }
            None => format!(
                "no message in {secs} s. Still working: {}.",
                self.working().join(", ")
            ),
        }
    }

    async fn task_create(&self, me: &str, arguments: &Value) -> Result<String, String> {
        let subject = arguments
            .get("subject")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if subject.is_empty() {
            return Err("invalid_arguments: `subject` is required.".to_string());
        }
        let description = arguments
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let blocked_by: Vec<u32> = arguments
            .get("blocked_by")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_u64)
                    .filter_map(|id| u32::try_from(id).ok())
                    .collect()
            })
            .unwrap_or_default();
        let id = {
            let mut board = self.board();
            if let Some(missing) = blocked_by
                .iter()
                .find(|id| !board.tasks.iter().any(|task| task.id == **id))
            {
                return Err(format!("invalid_arguments: there is no task #{missing}."));
            }
            board.next = board
                .next
                .max(board.tasks.iter().map(|t| t.id).max().unwrap_or(0))
                + 1;
            board.next
        };
        if let Some(reason) = self
            .task_hook(HookEvent::TaskCreated, me, id, &subject, &description)
            .await
        {
            return Err(format!(
                "task_blocked: a TaskCreated hook refused it: {reason}\nThe task was not created."
            ));
        }
        let mut board = self.board();
        let task = Task {
            id,
            subject,
            description,
            status: "pending".to_string(),
            owner: None,
            blocked_by,
        };
        let line = board.line(&task);
        board.tasks.push(task);
        self.save_board(&board)?;
        Ok(format!("created {line}"))
    }

    fn task_list(&self) -> String {
        let board = self.board();
        if board.tasks.is_empty() {
            return "no tasks".to_string();
        }
        board
            .tasks
            .iter()
            .map(|task| board.line(task))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn task_get(&self, arguments: &Value) -> Result<String, String> {
        let id = task_id(arguments)?;
        let board = self.board();
        let task = board
            .tasks
            .iter()
            .find(|task| task.id == id)
            .ok_or_else(|| format!("invalid_arguments: there is no task #{id}."))?;
        let mut shown = serde_json::to_value(task).unwrap_or_default();
        shown["waiting_on"] = json!(board.waiting_on(task));
        Ok(serde_json::to_string_pretty(&shown).unwrap_or_default())
    }

    async fn task_update(&self, me: &str, arguments: &Value) -> Result<String, String> {
        let id = task_id(arguments)?;
        let status = arguments
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(status) = &status
            && !["pending", "in_progress", "completed"].contains(&status.as_str())
        {
            return Err(format!(
                "invalid_arguments: status {status:?} must be pending, in_progress or completed."
            ));
        }
        let owner =
            arguments
                .get("owner")
                .and_then(Value::as_str)
                .map(|owner| match owner.trim() {
                    "me" => me.to_string(),
                    other => other.to_ascii_lowercase(),
                });
        let (task, waiting) = {
            let board = self.board();
            let task = board
                .tasks
                .iter()
                .find(|task| task.id == id)
                .cloned()
                .ok_or_else(|| format!("invalid_arguments: there is no task #{id}."))?;
            let waiting = board.waiting_on(&task);
            (task, waiting)
        };
        let mut next = task.clone();
        if let Some(owner) = &owner {
            if owner.is_empty() {
                next.owner = None;
            } else {
                if owner != LEAD && owner != me && !self.is_member(owner) {
                    return Err(format!("invalid_arguments: no teammate {owner:?}."));
                }
                if let Some(current) = &task.owner
                    && current != owner
                    && me != LEAD
                {
                    return Err(format!(
                        "task_taken: #{id} belongs to {current}.\nRemedy: choose another task, or ask {current} or the lead."
                    ));
                }
                next.owner = Some(owner.clone());
            }
        }
        if let Some(status) = &status {
            if status == "in_progress" && !waiting.is_empty() {
                let ids: Vec<String> = waiting.iter().map(|id| format!("#{id}")).collect();
                return Err(format!(
                    "task_blocked: #{id} waits for {} to be completed.",
                    ids.join(", ")
                ));
            }
            if status == "in_progress" && next.owner.is_none() {
                next.owner = Some(me.to_string());
            }
            next.status = status.clone();
        }
        if next.status == "completed"
            && task.status != "completed"
            && let Some(reason) = self
                .task_hook(
                    HookEvent::TaskCompleted,
                    me,
                    id,
                    &task.subject,
                    &task.description,
                )
                .await
        {
            return Err(format!(
                "task_blocked: a TaskCompleted hook kept #{id} open: {reason}"
            ));
        }
        let mut board = self.board();
        let Some(slot) = board.tasks.iter_mut().find(|task| task.id == id) else {
            return Err(format!("invalid_arguments: there is no task #{id}."));
        };
        *slot = next.clone();
        let line = board.line(&next);
        self.save_board(&board)?;
        Ok(format!("updated {line}"))
    }

    async fn task_hook(
        &self,
        event: HookEvent,
        me: &str,
        id: u32,
        subject: &str,
        description: &str,
    ) -> Option<String> {
        if !self.parts.hooks.has(event, None) {
            return None;
        }
        self.parts
            .hooks
            .run(
                event,
                None,
                json!({
                    "task_id": id.to_string(),
                    "task_subject": subject,
                    "task_description": description,
                    "teammate_name": me,
                    "team_name": self.name,
                }),
            )
            .await
            .blocked
    }
}

fn task_id(arguments: &Value) -> Result<u32, String> {
    arguments
        .get("id")
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .ok_or_else(|| "invalid_arguments: `id` (a task number) is required.".to_string())
}

/// Runs one teammate: a turn per prompt, idle in between.
async fn drive(
    team: Arc<Team>,
    name: String,
    session: ram_core::SessionHandle,
    first: String,
    inbox: Arc<Inbox>,
    working: Arc<AtomicBool>,
    stop: CancellationToken,
) {
    let mut prompt = first;
    let mut blocks = 0;
    loop {
        working.store(true, Ordering::SeqCst);
        let turn = async {
            match session.prompt(prompt.clone()).await {
                Ok(turn) => turn.wait().await,
                Err(err) => Err(err),
            }
        };
        let outcome = tokio::select! {
            outcome = turn => outcome,
            () = stop.cancelled() => {
                let _ = session.cancel().await;
                break;
            }
        };
        let reply = match outcome {
            Ok(summary) if summary.status == ram_core::TurnStatus::Completed => summary.message,
            Ok(summary) => format!("(turn ended {:?}) {}", summary.status, summary.message),
            Err(err) => format!("(turn failed) {err}"),
        };
        let hooks = &team.parts.hooks;
        if blocks < MAX_IDLE_BLOCKS && hooks.has(HookEvent::TeammateIdle, None) {
            let outcome = hooks
                .run(
                    HookEvent::TeammateIdle,
                    None,
                    json!({
                        "teammate_name": name,
                        "team_name": team.name,
                        "last_assistant_message": reply,
                    }),
                )
                .await;
            if !outcome.stop
                && let Some(reason) = outcome.blocked
            {
                blocks += 1;
                prompt = format!("[TeammateIdle hook] {reason}");
                continue;
            }
        }
        blocks = 0;
        working.store(false, Ordering::SeqCst);
        team.lead_inbox
            .push(&name, &format!("[idle; its final reply] {reply}"));
        if !inbox
            .wait(&stop, Duration::from_secs(u64::from(u32::MAX)))
            .await
        {
            break;
        }
        prompt = inbox.take().unwrap_or_default();
    }
    // A stopped teammate no longer holds the lead's turn.
    working.store(false, Ordering::SeqCst);
    let _ = session.shutdown().await;
}

/// The team's tools for one member.
struct TeamTools {
    team: Arc<Team>,
    me: String,
}

/// The lead's: dropped with the lead's session, which stops the team.
struct LeadTools {
    tools: TeamTools,
}

impl Drop for LeadTools {
    fn drop(&mut self) {
        self.tools.team.stop_all();
    }
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn task_schemas() -> Vec<ToolSchema> {
    vec![
        ToolSchema {
            name: TASK_CREATE.to_string(),
            description: "Add a task to the team's shared task list. `blocked_by` lists tasks \
                          that must be completed first."
                .to_string(),
            parameters: object(
                json!({
                    "subject": {"type": "string", "description": "A short title."},
                    "description": {"type": "string", "description": "What done looks like."},
                    "blocked_by": {"type": "array", "items": {"type": "integer"}, "description": "Task numbers this one waits for."}
                }),
                &["subject"],
            ),
        },
        ToolSchema {
            name: TASK_LIST.to_string(),
            description: "List the team's tasks: number, status, owner and what each waits for."
                .to_string(),
            parameters: object(json!({}), &[]),
        },
        ToolSchema {
            name: TASK_GET.to_string(),
            description: "Show one task in full.".to_string(),
            parameters: object(json!({"id": {"type": "integer"}}), &["id"]),
        },
        ToolSchema {
            name: TASK_UPDATE.to_string(),
            description: "Claim, start or finish a task. Set `owner` to \"me\" to claim it (a \
                          task someone else owns cannot be taken), `status` to in_progress when \
                          you start (a blocked task cannot start) and completed when done."
                .to_string(),
            parameters: object(
                json!({
                    "id": {"type": "integer"},
                    "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]},
                    "owner": {"type": "string", "description": "\"me\", a teammate's name, or \"\" for nobody."}
                }),
                &["id"],
            ),
        },
    ]
}

/// The lead's `send_message` description, for the subagent tool.
pub const LEAD_SEND_NOTE: &str = " `to` may also be a teammate's name: the message reaches it \
                                  before its next step, or starts its next turn if it is idle.";

fn send_schema() -> ToolSchema {
    ToolSchema {
        name: crate::subagent::SEND_TOOL.to_string(),
        description: "Send a message to `lead` or a teammate by name. It reaches them before \
                      their next step, or starts their next turn if they are idle."
            .to_string(),
        parameters: object(
            json!({
                "to": {"type": "string"},
                "message": {"type": "string"}
            }),
            &["to", "message"],
        ),
    }
}

impl TeamTools {
    fn names(&self) -> Vec<&'static str> {
        let mut names = vec![TASK_CREATE, TASK_LIST, TASK_GET, TASK_UPDATE];
        if self.me == LEAD {
            names.extend([SPAWN_TOOL, WAIT_TOOL]);
        } else {
            names.push(crate::subagent::SEND_TOOL);
        }
        names
    }

    fn schemas(&self) -> Vec<ToolSchema> {
        let mut schemas = task_schemas();
        if self.me == LEAD {
            let mut names = String::new();
            for agent in self.team.parts.agents.iter() {
                names.push_str(&format!("\n- {}: {}", agent.name, agent.description));
            }
            schemas.push(ToolSchema {
                name: SPAWN_TOOL.to_string(),
                description: format!(
                    "Start a teammate: an agent with its own session that works in the \
                     background on `prompt`, shares the task list, and messages you and the \
                     others with send_message. Use teammates for parallel, independent work; \
                     give each its whole task. At most {MAX_TEAMMATES} at once. Wait for their \
                     results with team_wait.{}",
                    if names.is_empty() {
                        String::new()
                    } else {
                        format!("\n\nAgent types for `subagent_type`:{names}")
                    }
                ),
                parameters: object(
                    json!({
                        "name": {"type": "string", "description": "A short lowercase name, such as researcher."},
                        "prompt": {"type": "string", "description": "The teammate's whole task."},
                        "subagent_type": {"type": "string", "description": "A defined agent type to use."}
                    }),
                    &["name", "prompt"],
                ),
            });
            schemas.push(ToolSchema {
                name: WAIT_TOOL.to_string(),
                description: format!(
                    "Wait for your teammates: returns their messages and final replies as soon as \
                     one arrives (or after timeout_secs, default {WAIT_DEFAULT_SECS}, at most \
                     {WAIT_MAX_SECS}), and who is still working. Use it instead of running \
                     commands to wait."
                ),
                parameters: object(json!({"timeout_secs": {"type": "integer"}}), &[]),
            });
        } else {
            schemas.push(send_schema());
        }
        schemas
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let (team, me, name) = (self.team.clone(), self.me.clone(), name.to_string());
        Box::pin(async move {
            match name.as_str() {
                SPAWN_TOOL => team.spawn(&arguments).await,
                WAIT_TOOL => Ok(team.wait(&arguments).await),
                TASK_CREATE => team.task_create(&me, &arguments).await,
                TASK_LIST => Ok(team.task_list()),
                TASK_GET => team.task_get(&arguments),
                TASK_UPDATE => team.task_update(&me, &arguments).await,
                _ => {
                    let field = |key: &str| {
                        arguments
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or_default()
                            .to_string()
                    };
                    team.deliver(&me, &field("to").to_ascii_lowercase(), &field("message"))
                }
            }
        })
    }
}

impl ExternalTools for TeamTools {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let schemas = TeamTools::schemas(self);
        Box::pin(async move { schemas })
    }

    fn handles(&self, name: &str) -> bool {
        self.names().contains(&name)
    }

    /// A teammate's own calls go through the policy; these change only the
    /// team's state.
    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        None
    }

    fn timeout(&self, _name: &str) -> Duration {
        Duration::from_secs(120)
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        TeamTools::call(self, name, arguments)
    }
}

impl ExternalTools for LeadTools {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let schemas = self.tools.schemas();
        Box::pin(async move { schemas })
    }

    fn handles(&self, name: &str) -> bool {
        self.tools.names().contains(&name)
    }

    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        None
    }

    fn timeout(&self, name: &str) -> Duration {
        if name == WAIT_TOOL {
            Duration::from_secs(WAIT_MAX_SECS + 30)
        } else {
            Duration::from_secs(120)
        }
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        self.tools.call(name, arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(dir: &std::path::Path, settings: &Value) -> Arc<Team> {
        let (hooks, notes) = Hooks::from_settings(dir, settings);
        assert!(notes.is_empty(), "{notes:?}");
        let team = Team::new(TeamParts {
            spec: ProviderSpec::Echo,
            workspace: dir.to_path_buf(),
            options: AgentOptions::default(),
            root: dir.join("root"),
            lead_session: "abcdefghijk".to_string(),
            mode: Arc::new(ram_agent::mode::ModeSwitch::new(
                ram_agent::mode::Mode::default(),
                None,
            )),
            hooks: Arc::new(hooks),
            agents: Arc::new(Vec::new()),
        });
        for name in ["alice", "bob"] {
            team.members().insert(
                name.to_string(),
                Member {
                    session_id: format!("s-{name}"),
                    agent_type: None,
                    inbox: Arc::new(Inbox::default()),
                    working: Arc::new(AtomicBool::new(false)),
                    stop: CancellationToken::new(),
                },
            );
        }
        team
    }

    #[tokio::test]
    async fn tasks_are_claimed_once_and_wait_for_what_blocks_them() {
        let dir = tempfile::tempdir().expect("dir");
        let python = if cfg!(windows) { "python" } else { "python3" };
        let settings = json!({"hooks": {"TaskCreated": [{"hooks": [{"type": "command",
            "command": python, "args": ["-c",
            "import json,sys; e=json.load(sys.stdin); sys.stderr.write('not that one'); sys.exit(2 if 'forbidden' in e['task_subject'] else 0)"]}]}]}});
        let team = team(dir.path(), &settings);
        assert_eq!(team.name(), "session-abcdefgh");
        let first = team
            .task_create(LEAD, &json!({"subject": "design"}))
            .await
            .expect("create");
        assert_eq!(first, "created #1 [pending] design");
        let second = team
            .task_create(LEAD, &json!({"subject": "build", "blocked_by": [1]}))
            .await
            .expect("create");
        assert_eq!(second, "created #2 [pending] build blocked by #1");
        let refused = team
            .task_create("alice", &json!({"subject": "forbidden thing"}))
            .await
            .expect_err("hook");
        assert!(
            refused.contains("TaskCreated hook refused it: not that one"),
            "{refused}"
        );
        let missing = team
            .task_create(LEAD, &json!({"subject": "x", "blocked_by": [9]}))
            .await
            .expect_err("missing");
        assert!(missing.contains("no task #9"), "{missing}");

        // Starting an unowned task claims it; nobody else may take it.
        let started = team
            .task_update("alice", &json!({"id": 1, "status": "in_progress"}))
            .await
            .expect("start");
        assert_eq!(started, "updated #1 [in_progress] design (owner alice)");
        let taken = team
            .task_update("bob", &json!({"id": 1, "owner": "me"}))
            .await
            .expect_err("taken");
        assert!(taken.contains("belongs to alice"), "{taken}");
        // The lead may reassign.
        team.task_update(LEAD, &json!({"id": 1, "owner": "bob"}))
            .await
            .expect("reassign");
        team.task_update(LEAD, &json!({"id": 1, "owner": "alice"}))
            .await
            .expect("back");

        // #2 waits for #1, then may start.
        let blocked = team
            .task_update("bob", &json!({"id": 2, "status": "in_progress"}))
            .await
            .expect_err("blocked");
        assert!(blocked.contains("waits for #1"), "{blocked}");
        team.task_update("alice", &json!({"id": 1, "status": "completed"}))
            .await
            .expect("done");
        team.task_update("bob", &json!({"id": 2, "status": "in_progress"}))
            .await
            .expect("unblocked");
        assert_eq!(
            team.task_list(),
            "#1 [completed] design (owner alice)\n#2 [in_progress] build (owner bob)"
        );
        let bad = team
            .task_update("bob", &json!({"id": 2, "status": "done"}))
            .await
            .expect_err("status");
        assert!(bad.contains("must be pending"), "{bad}");

        // The list is kept on disk; a new team for the session reads it.
        let again = team_again(dir.path());
        assert_eq!(again.task_list(), team.task_list());
    }

    fn team_again(dir: &std::path::Path) -> Arc<Team> {
        team(dir, &json!({}))
    }

    #[tokio::test]
    async fn team_wait_returns_messages_as_they_come() {
        let dir = tempfile::tempdir().expect("dir");
        let team = team(dir.path(), &json!({}));
        assert_eq!(
            team.wait(&json!({})).await,
            "no messages, and no teammate is working."
        );
        let alice = team
            .members()
            .get("alice")
            .map(|m| m.working.clone())
            .expect("alice");
        alice.store(true, Ordering::SeqCst);
        let later = {
            let team = team.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                team.deliver("bob", LEAD, "half done").expect("deliver");
            })
        };
        assert_eq!(
            team.wait(&json!({"timeout_secs": 30})).await,
            "[message from bob] half done\n\n[team] Still working: alice."
        );
        later.await.expect("join");
        assert_eq!(
            team.wait(&json!({"timeout_secs": 1})).await,
            "no message in 1 s. Still working: alice."
        );
    }

    #[test]
    fn messages_go_to_the_named_member() {
        let dir = tempfile::tempdir().expect("dir");
        let team = team(dir.path(), &json!({}));
        assert_eq!(
            team.deliver("alice", "bob", "hi").as_deref(),
            Ok("sent to bob")
        );
        assert_eq!(
            team.deliver("bob", LEAD, "done").as_deref(),
            Ok("sent to lead")
        );
        let bob = team
            .members()
            .get("bob")
            .map(|m| m.inbox.clone())
            .expect("bob");
        assert_eq!(bob.take().as_deref(), Some("[message from alice] hi"));
        assert_eq!(
            team.lead_inbox.take().as_deref(),
            Some("[message from bob] done")
        );
        let unknown = team.deliver("alice", "carol", "hi").expect_err("unknown");
        assert!(unknown.contains("send to one of: lead, bob"), "{unknown}");
        assert!(team.deliver("alice", "alice", "hi").is_err());
        assert!(team.deliver("alice", "bob", "  ").is_err());
    }
}
