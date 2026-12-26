//! The tool loop, as a [`TurnProvider`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use ram_checkpoint::CheckpointStore;
use ram_core::ContextChange;
use ram_core::CoreError;
use ram_core::DurableAck;
use ram_core::ProviderFuture;
use ram_core::SHORT_OUTPUT;
use ram_core::TokenUsage;
use ram_core::ToolStatus;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnMessage;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use ram_core::TurnRole;
use ram_core::TurnToolCall;
use ram_core::cleared_stub;
use ram_core::cut_input;
use ram_policy::PolicyEngine;
use ram_policy::PolicyRequest;
use ram_sandbox::CancelToken;
use ram_tools::ToolAction;
use ram_tools::ToolCall;
use ram_tools::ToolClass;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::ToolResult;
use ram_tools::scheduler;
use ram_tools::scheduler::ScheduleOptions;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::approval::Approver;
use crate::compact;
use crate::guard::RepeatGuard;
use crate::guard::Steer;
use crate::hooks::HookEvent;
use crate::hooks::HookPermission;
use crate::hooks::Hooks;
use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ModelClient;
use crate::model::ModelReply;
use crate::model::ModelRequest;
use crate::model::ModelToolCall;
use crate::model::StreamTarget;
use crate::model::Thought;
use crate::profile::FORGET_TOOL;
use crate::profile::Profile;

/// What `EditFeedback::after_edit` returns.
pub type FeedbackFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + 'a>>;

/// Checks files after an edit tool changed them, such as a language
/// server's diagnostics. The text, when any, is added to the tool result.
pub trait EditFeedback: Send + Sync {
    fn after_edit(&self, files: Vec<String>) -> FeedbackFuture<'_>;
}

/// The files an edit tool's call changed, as its arguments name them.
pub fn edited_files(tool: &str, arguments: &Value) -> Vec<String> {
    let field = |key: &str| {
        arguments
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .into_iter()
            .collect()
    };
    match tool {
        "edit" | "write" => field("path"),
        "notebook_edit" => field("notebook_path"),
        "apply_patch" => arguments
            .get("patch")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                ["*** Add File: ", "*** Update File: ", "*** Move to: "]
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
            })
            .map(|path| path.trim().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// A model client, a profile and a dispatcher, run as one turn provider.
#[derive(Clone)]
pub struct AgentLoop {
    client: Arc<dyn ModelClient>,
    dispatcher: Arc<ToolDispatcher>,
    profile: Profile,
    schedule: ScheduleOptions,
    checkpoints: Option<Arc<CheckpointStore>>,
    policy: Option<Arc<PolicyEngine>>,
    approver: Option<Arc<dyn Approver>>,
    /// Writes compaction summaries; the main client when `None`.
    summarizer: Option<Arc<dyn ModelClient>>,
    /// Auto-routing: the stronger model a troubled turn moves to.
    escalation: Option<crate::route::Escalation>,
    /// Tools served outside the dispatcher (MCP servers).
    external: Vec<Arc<dyn crate::external::ExternalTools>>,
    edit_feedback: Option<Arc<dyn EditFeedback>>,
    /// Plugin monitors whose output the model reads.
    monitors: Option<Arc<crate::monitors::Monitors>>,
    /// This session's place in an agent team: its messages, and for the
    /// lead, the teammates it waits for (ADR 0046).
    team: Option<crate::team::TeamLink>,
    /// Set by a tool that ends the turn after its step (`enter_worktree`).
    turn_end: Option<Arc<crate::turn_end::TurnEnd>>,
    /// The `computer` tool, when desktop use is on (ADR 0048).
    computer: Option<Arc<crate::computer::Computer>>,
    /// Messages the user sends while a turn runs (ADR 0049).
    steering: Option<Arc<crate::steer::Steering>>,
    /// User commands run at fixed points of the turn (ADR 0021).
    hooks: Option<Arc<Hooks>>,
    /// Background jobs; shared by the clones that run each turn, so they
    /// belong to the session (ADR 0022).
    jobs: Arc<crate::jobs::Jobs>,
    /// Set once SessionStart hooks have run; shared like `jobs`.
    session_started: Arc<std::sync::atomic::AtomicBool>,
    /// The model that answered last (`provider:model`), and context
    /// `PostModelSwitch` hooks added for the next step.
    model_state: Arc<std::sync::Mutex<ModelState>>,
    /// The tools of full access, outside the sandbox; `None` keeps every
    /// mode inside it.
    open_dispatcher: Option<Arc<ToolDispatcher>>,
    /// The running turn's sandboxed tools, to return to from full access.
    confined: Option<Arc<ToolDispatcher>>,
    /// The permission mode the running turn is in.
    permission: Option<ram_policy::PermissionMode>,
    /// The session's switchable mode (plan, permissions); read as each
    /// turn starts.
    mode: Option<Arc<crate::mode::ModeSwitch>>,
    /// A user-requested model (`session/model`), read as each turn starts.
    model_switch: Option<Arc<crate::model_switch::ModelSwitch>>,
    /// Smaller windows that models turned out to have, by `provider:model`.
    windows: Arc<std::sync::Mutex<HashMap<String, u64>>>,
    /// Images go to every model, whatever its name says (`--vision`).
    vision_always: bool,
    /// Where it is kept which models take pictures; `None` asks no model.
    sight: Option<std::path::PathBuf>,
    /// Reasoning effort and temperature, read at every model call.
    sampling: Arc<crate::sampling::SharedSampling>,
    /// Slash commands' `` !`command` `` lines, handed over by the server.
    prompt_shell: Option<Arc<crate::prompt_shell::PromptShell>>,
    /// Folders added during the session (`/add-dir`).
    session_dirs: Option<Arc<crate::added_dirs::AddedDirs>>,
    /// The mode note this turn logs first, when the mode changed.
    mode_note: Option<(crate::mode::Mode, String)>,
    /// The turn's profile without plan mode, kept while plan mode is on so
    /// an approved `exit_plan_mode` gives the editing tools back mid-turn.
    unplanned: Option<Box<Profile>>,
}

/// How often in a row a reply that stops in the middle is continued.
const MAX_CUT_REPLIES: u32 = 3;

/// `(call id, model text)` in call order, and `(tool, picture)` for the
/// pictures external tools returned.
type ToolAnswers = (Vec<(String, String)>, Vec<(String, String)>);

/// The call before a compaction, whose input the provider still has.
struct LastCall<'a> {
    client: &'a dyn ModelClient,
    tools: Vec<crate::model::ToolSchema>,
}

/// What a plan-mode session answers to a call that would change something.
const PLAN_MODE_DENIAL: &str = "denied: plan mode only reads; this call would change files or \
run a command that is not read-only.\nRemedy: put the change in your plan. Read-only commands \
(one simple command such as `git diff`, `ls` or `rg pattern`, no pipes or redirection) still run.";

/// Whether a prepared call only reads: a read tool, or a shell command the
/// read-only classifier passed (it claims a read of its folder).
fn only_reads(plan: &ram_tools::ToolPlan) -> bool {
    match plan.class {
        ToolClass::ReadOnly => true,
        ToolClass::Exec => {
            !plan.resources.is_empty()
                && plan.resources.iter().all(|resource| {
                    matches!(
                        resource,
                        ram_tools::Resource::Path {
                            access: ram_tools::ResourceAccess::Read,
                            ..
                        }
                    )
                })
        }
        _ => false,
    }
}

/// How many times Stop hooks may send one turn back to work.
pub const MAX_STOP_HOOK_CONTINUES: u32 = 3;

impl std::fmt::Debug for AgentLoop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentLoop")
            .field("client", &self.client.name())
            .field("model", &self.client.model())
            .field("profile", &self.profile.kind)
            .finish_non_exhaustive()
    }
}

impl AgentLoop {
    pub fn new(
        client: Arc<dyn ModelClient>,
        dispatcher: Arc<ToolDispatcher>,
        profile: Profile,
    ) -> Self {
        Self {
            client,
            dispatcher,
            profile,
            schedule: ScheduleOptions::default(),
            checkpoints: None,
            policy: None,
            approver: None,
            summarizer: None,
            escalation: None,
            external: Vec::new(),
            edit_feedback: None,
            monitors: None,
            team: None,
            turn_end: None,
            computer: None,
            steering: None,
            hooks: None,
            jobs: Arc::new(crate::jobs::Jobs::default()),
            session_started: Arc::default(),
            model_state: Arc::default(),
            mode: None,
            model_switch: None,
            windows: Arc::default(),
            vision_always: false,
            sight: None,
            open_dispatcher: None,
            confined: None,
            permission: None,
            sampling: Arc::default(),
            prompt_shell: None,
            session_dirs: None,
            mode_note: None,
            unplanned: None,
        }
    }

    /// The tools to use while the session is in full access
    /// ([`ToolDispatcher::unconfined`]).
    pub fn with_open_dispatcher(mut self, dispatcher: Arc<ToolDispatcher>) -> Self {
        self.open_dispatcher = Some(dispatcher);
        self
    }

    /// Uses the tools `mode` allows: full access works outside the sandbox,
    /// except while planning, which changes nothing.
    fn enter(&mut self, mode: crate::mode::Mode) {
        self.permission = mode.permission;
        let confined = self
            .confined
            .get_or_insert_with(|| self.dispatcher.clone())
            .clone();
        self.dispatcher = match &self.open_dispatcher {
            Some(open) if mode.is_full_access() => open.clone(),
            _ => confined,
        };
    }

    /// Takes plan mode and the policy from `switch` at the start of each
    /// turn, so a client can change them between turns. The profile is
    /// built without plan mode; the switch adds it.
    pub fn with_mode(mut self, switch: Arc<crate::mode::ModeSwitch>) -> Self {
        self.mode = Some(switch);
        self
    }

    /// Runs the user's hooks; an empty set is dropped.
    pub fn with_hooks(mut self, hooks: Hooks) -> Self {
        let mut hooks = hooks
            .with_judge(self.client.clone())
            .with_judge_tools(self.dispatcher.clone(), &self.profile.tools);
        for tools in &self.external {
            hooks.add_tools(tools.clone());
        }
        self.hooks = (!hooks.is_empty()).then(|| Arc::new(hooks));
        self
    }

    /// The session's hooks, when it has any.
    pub fn hooks(&self) -> Option<Arc<Hooks>> {
        self.hooks.clone()
    }

    /// Adds a file the prompt mentions (`@path`) as a logged note: text
    /// inline, an image as a picture when the model sees images. A mention
    /// that is not a workspace file is left alone (it may be a handle or a
    /// word); one the policy denies gets a note saying so.
    async fn attach_mention(
        &self,
        index: usize,
        raw: &str,
        messages: &mut Vec<ChatMessage>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let workspace = self.dispatcher.workspace();
        let Ok(path) = workspace.resolve_existing(raw) else {
            return Ok(());
        };
        if !path.is_file() {
            return Ok(());
        }
        let call = ModelToolCall {
            id: format!("mention-{index}"),
            name: "read".to_string(),
            arguments: serde_json::json!({ "path": raw }).to_string(),
            extra: None,
        };
        let request =
            PolicyRequest::new(call.id.clone(), "read", ToolClass::ReadOnly).with_resources(vec![
                ram_tools::Resource::path(path.clone(), ram_tools::ResourceAccess::Read),
            ]);
        if let Some(denial) = self
            .check_policy(&call, request, None, &mut None, events, cancel)
            .await?
        {
            let first = denial.lines().next().unwrap_or("denied");
            return note(
                "mention",
                format!("[file @{raw} not attached: {first}]"),
                messages,
                events,
                cancel,
            )
            .await;
        }
        if self.profile.sees_images
            && let Ok(image) = crate::image::load(&path)
        {
            return note_with_images(
                "mention",
                format!("[image @{raw}]"),
                vec![image.data_url],
                messages,
                events,
                cancel,
            )
            .await;
        }
        let total = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        let mut bytes = Vec::new();
        if let Ok(file) = std::fs::File::open(&path) {
            use std::io::Read as _;
            let _ = file
                .take(crate::mention::MAX_TEXT_BYTES as u64)
                .read_to_end(&mut bytes);
        }
        let text = crate::mention::text_note(raw, &bytes, total)
            .unwrap_or_else(|| format!("[file @{raw} is not text; not attached]"));
        note("mention", text, messages, events, cancel).await
    }

    /// Adds a small file the prompt names without `@`, as `read` shows it.
    /// Nobody asked for it to be attached, so one that is large, not text,
    /// not in the workspace or not plainly allowed is left to the model.
    async fn attach_named(
        &self,
        raw: &str,
        messages: &mut Vec<ChatMessage>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<bool, CoreError> {
        let Ok(path) = self.dispatcher.workspace().resolve_existing(raw) else {
            return Ok(false);
        };
        let id = format!("named-{raw}");
        let request =
            PolicyRequest::new(id.clone(), "read", ToolClass::ReadOnly).with_resources(vec![
                ram_tools::Resource::path(path.clone(), ram_tools::ResourceAccess::Read),
            ]);
        let head = format!("[`read` of {raw}, done for you: whole and current. Work from it.]\n");
        if !path.is_file()
            || crate::image::load(&path).is_ok()
            || messages
                .iter()
                .any(|message| message.content.starts_with(&head))
            || (self.policy.as_ref()).is_some_and(|policy| !policy.evaluate(&request).is_allowed())
        {
            return Ok(false);
        }
        let dispatcher = self.dispatcher.clone();
        // With a limit it is the text, never the outline of a long file.
        let whole = serde_json::json!({ "path": raw, "limit": 2000 });
        let call = ToolCall::new(id, "read", whole);
        let read = tokio::task::spawn_blocking(move || dispatcher.run(&call))
            .await
            .map_err(|err| CoreError::Provider(err.to_string()))?;
        // Never more than about an eighth of what the model can hold.
        let most = crate::mention::MAX_NAMED_BYTES
            .min(usize::try_from(self.profile.context_window / 2).unwrap_or(usize::MAX));
        if !read.ok || read.output.len() > most {
            return Ok(false);
        }
        note("mention", head + &read.output, messages, events, cancel).await?;
        Ok(true)
    }

    /// Resolves, checks and reads the image a `view_image` call names. The
    /// inner error is the model-visible answer.
    async fn view_image(
        &self,
        call: &ModelToolCall,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Result<(String, crate::image::LoadedImage), String>, CoreError> {
        let raw = match crate::image::path_argument(&call.arguments) {
            Ok(raw) => raw,
            Err(message) => return Ok(Err(message)),
        };
        let workspace = self.dispatcher.workspace();
        let path = match workspace.resolve_existing(&raw) {
            Ok(path) => path,
            Err(failure) if failure.outside => {
                return Ok(Err(format!(
                    "denied: {raw} is outside the workspace; only workspace images can be shown."
                )));
            }
            Err(failure) => return Ok(Err(format!("not_found: {}", failure.message))),
        };
        let request = PolicyRequest::new(call.id.clone(), call.name.clone(), ToolClass::ReadOnly)
            .with_resources(vec![ram_tools::Resource::path(
                path.clone(),
                ram_tools::ResourceAccess::Read,
            )])
            .with_arguments(serde_json::json!({ "path": raw }));
        if let Some(denial) = self
            .check_policy(call, request, None, &mut None, events, cancel)
            .await?
        {
            return Ok(Err(denial));
        }
        let shown = path
            .strip_prefix(workspace.root())
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if crate::page::is_page(&shown) {
            let Some(look) = self.page(&path).await else {
                return Ok(Err(format!(
                    "unsupported: {shown} could not be opened in a browser: there is none here, or it is no whole page."
                )));
            };
            let image = crate::image::from_bytes(path, look.picture);
            return Ok(image.map(|image| (shown, image)));
        }
        Ok(crate::image::load(&path).map(|image| (shown, image)))
    }

    /// Opens a page of the workspace in the browser of this computer. It is
    /// given the files the agent may read without a question, no others.
    async fn page(&self, file: &std::path::Path) -> Option<crate::page::Look> {
        let root = self.dispatcher.workspace().root();
        crate::page::look(root, file, Arc::new(self.may_read())).await
    }

    /// What is worth knowing about the files a command made since `before`
    /// ([`crate::made`]), one line each; empty when it made none.
    async fn made(&self, before: std::time::SystemTime) -> String {
        let root = self.dispatcher.workspace().root().to_path_buf();
        let may_read = self.may_read();
        let looked = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for file in crate::made::since(&root, before) {
                if may_read(&file) {
                    let facts = crate::made::facts(&file);
                    let name = file.strip_prefix(&root).unwrap_or(&file);
                    let name = name.to_string_lossy().replace('\\', "/");
                    out.push((name, file, facts));
                }
            }
            out
        })
        .await
        .unwrap_or_default();
        let mut lines = Vec::new();
        for (name, file, facts) in looked {
            let said = match facts {
                Some(facts) => format!("[ramharness] {name}: {facts}."),
                None => match self.page(&file).await {
                    Some(look) => look
                        .words()
                        .replacen("Opened", &format!("{name}: opened"), 1),
                    None => continue,
                },
            };
            lines.push(said);
        }
        lines.join("\n")
    }

    /// Whether the agent may read a file without being asked about it.
    fn may_read(&self) -> impl Fn(&std::path::Path) -> bool + Send + Sync + 'static {
        let policy = self.policy.clone();
        move |file: &std::path::Path| {
            let request =
                PolicyRequest::new("page", "read", ToolClass::ReadOnly).with_resources(vec![
                    ram_tools::Resource::path(file.to_path_buf(), ram_tools::ResourceAccess::Read),
                ]);
            policy
                .as_ref()
                .is_none_or(|policy| policy.evaluate(&request).is_allowed())
        }
    }

    fn hooks_for(&self, event: HookEvent, tool: Option<&str>) -> Option<&Hooks> {
        self.hooks.as_deref().filter(|hooks| hooks.has(event, tool))
    }

    /// Notes which model answered; a change from the last one (a fallback,
    /// an escalation, a resumed session on another model) runs
    /// `PostModelSwitch` hooks, whose context the next step reads.
    async fn model_answered(&self, answered: &str) {
        let previous = {
            let mut state = self
                .model_state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.last.replace(answered.to_string())
        };
        let Some(previous) = previous.filter(|previous| previous != answered) else {
            return;
        };
        let Some(hooks) = self.hooks_for(HookEvent::PostModelSwitch, Some(answered)) else {
            return;
        };
        let outcome = hooks
            .run(
                HookEvent::PostModelSwitch,
                Some(answered),
                serde_json::json!({
                    "from_model": previous,
                    "to_model": answered,
                    "requested_model": Value::Null,
                    "source": "auto",
                }),
            )
            .await;
        self.model_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .notes
            .extend(outcome.context);
    }

    /// Runs `FileChanged` and `ConfigChange` hooks for what changed since
    /// the last step; their context reaches the model before this step.
    async fn watched_changes(
        &self,
        messages: &mut Vec<ChatMessage>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let Some(hooks) = self.hooks.clone().filter(|hooks| {
            hooks.has(HookEvent::FileChanged, None) || hooks.has(HookEvent::ConfigChange, None)
        }) else {
            return Ok(());
        };
        for change in hooks.watched_changes() {
            let path = change.path.to_string_lossy().into_owned();
            let (event, input) = match change.kind {
                crate::watch::Kind::File => (
                    HookEvent::FileChanged,
                    serde_json::json!({ "file_path": path, "event": change.event }),
                ),
                crate::watch::Kind::Config(source) => (
                    HookEvent::ConfigChange,
                    serde_json::json!({ "source": source, "file_path": path }),
                ),
            };
            if !hooks.has(event, Some(&change.key)) {
                continue;
            }
            let outcome = hooks.run(event, Some(&change.key), input).await;
            if let Some(reason) = outcome.blocked {
                ram_events::notice!(
                    "a {} hook objected to {path}: {reason} (settings apply to new sessions)",
                    event.name()
                );
            }
            for text in outcome.context {
                self.hook_feedback(event, &text, messages, events, cancel)
                    .await?;
            }
        }
        Ok(())
    }

    /// Lets `session/model` change the model from the next turn. Call after
    /// [`Self::with_hooks`]: the switch asks the session's hooks.
    /// Runs the `` !`command` `` lines the server queues for a turn.
    /// Folders added during the session apply from each next turn.
    pub fn with_session_dirs(mut self, dirs: Arc<crate::added_dirs::AddedDirs>) -> Self {
        self.session_dirs = Some(dirs);
        self
    }

    pub fn with_prompt_shell(mut self, shell: Arc<crate::prompt_shell::PromptShell>) -> Self {
        self.prompt_shell = Some(shell);
        self
    }

    /// A slash command's `` !`command` `` lines, run as this session's own
    /// shell calls (hooks, policy, approvals, sandbox); returns the note the
    /// model reads before the prompt.
    async fn prompt_shell_outputs(
        &self,
        job: crate::prompt_shell::Job,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<String, CoreError> {
        let mut text = format!(
            "[Output of the shell commands in /{}, run before this prompt]",
            job.command_name
        );
        let origin = ShellOrigin {
            name: &job.command_name,
            source: &job.command_source,
            kind: "command",
            invoked_by: "user",
            id_prefix: "command-shell",
        };
        text.push_str(
            &self
                .shell_lines(&job.commands, &origin, guards, events, cancel)
                .await?,
        );
        Ok(text)
    }

    /// Runs `` !`command` `` lines as this session's own shell calls, each
    /// after PreSkillShellCommand hooks; returns `$ command` and its output
    /// for each.
    async fn shell_lines(
        &self,
        commands: &[String],
        origin: &ShellOrigin<'_>,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<String, CoreError> {
        let mut text = String::new();
        let shell = ["bash", "pwsh", "cmd"].into_iter().find(|name| {
            self.profile.offers(name) && self.profile.tools.iter().any(|tool| tool.name == *name)
        });
        let Some(shell) = shell else {
            text.push_str("\n(This profile has no shell tool, so they were not run.)");
            return Ok(text);
        };
        let hook_tool = if shell == "pwsh" {
            "PowerShell"
        } else {
            "Bash"
        };
        for (index, command) in commands.iter().enumerate() {
            text.push_str(&format!("\n\n$ {command}\n"));
            let id = format!("{}-{}", origin.id_prefix, index + 1);
            if let Some(hooks) = self.hooks_for(HookEvent::PreSkillShellCommand, Some(hook_tool)) {
                let outcome = hooks
                    .run(
                        HookEvent::PreSkillShellCommand,
                        Some(hook_tool),
                        serde_json::json!({
                            "tool_name": hook_tool,
                            "tool_input": {"command": command},
                            "tool_use_id": id,
                            "command_name": origin.name,
                            "command_source": origin.source,
                            "origin": origin.kind,
                            "invoked_by": origin.invoked_by,
                        }),
                    )
                    .await;
                if let Some(reason) = outcome.blocked {
                    text.push_str(&format!(
                        "(not run: a PreSkillShellCommand hook blocked it: {reason})"
                    ));
                    continue;
                }
            }
            let call = ModelToolCall {
                id: id.clone(),
                name: shell.to_string(),
                arguments: serde_json::json!({ "command": command }).to_string(),
                extra: None,
            };
            let (outputs, _) = self
                .run_tools(
                    std::slice::from_ref(&call),
                    &[None],
                    None,
                    guards,
                    events,
                    cancel,
                )
                .await?;
            let output = outputs
                .into_iter()
                .find(|(call_id, _)| *call_id == id)
                .map(|(_, output)| output)
                .unwrap_or_default();
            text.push_str(output.replace("\r\n", "\n").trim_end());
        }
        Ok(text)
    }

    pub fn with_sampling(mut self, sampling: Arc<crate::sampling::SharedSampling>) -> Self {
        self.sampling = sampling;
        self
    }

    pub fn with_vision_always(mut self, on: bool) -> Self {
        self.vision_always = on;
        self
    }

    /// Asks a model nobody knows about once whether it takes pictures, and keeps that in `store`.
    pub fn with_sight(mut self, store: Option<std::path::PathBuf>) -> Self {
        self.sight = store;
        self
    }

    /// The conversation as this model can take it: a model without vision
    /// refuses the pictures an earlier one was sent.
    fn sendable(&self, messages: &[ChatMessage]) -> Vec<ChatMessage> {
        let mut messages = messages.to_vec();
        if !self.profile.sees_images {
            for message in &mut messages {
                if !message.images.is_empty() {
                    message.images.clear();
                    message
                        .content
                        .push_str("\n[image left out: this model does not take images]");
                }
            }
        }
        messages
    }

    pub fn with_model_switch(mut self, switch: Arc<crate::model_switch::ModelSwitch>) -> Self {
        switch.attach(
            crate::route::label(self.client.as_ref()),
            self.hooks.clone(),
        );
        self.model_switch = Some(switch);
        self
    }

    /// Logs a hook's text and adds it to the conversation as a user message.
    async fn hook_feedback(
        &self,
        event: HookEvent,
        text: &str,
        messages: &mut Vec<ChatMessage>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let message = format!("[{} hook] {text}", event.name());
        note(event.name(), message, messages, events, cancel).await
    }

    /// Offers tools served outside the dispatcher, such as MCP servers.
    pub fn with_external_tools(mut self, tools: Arc<dyn crate::external::ExternalTools>) -> Self {
        // `mcp_tool` hooks call the same tools, whichever was added first.
        if let Some(hooks) = &mut self.hooks {
            Arc::make_mut(hooks).add_tools(tools.clone());
        }
        self.external.push(tools);
        self
    }

    /// Checks files after each completed edit (language server diagnostics).
    /// Runs plugin monitors: they start at the first turn (or when their
    /// skill loads), and the model reads their output before each step.
    pub fn with_monitors(mut self, monitors: Arc<crate::monitors::Monitors>) -> Self {
        self.monitors = (!monitors.is_empty()).then_some(monitors);
        self
    }

    /// Shares the session's background jobs, so a client can show and stop them.
    pub fn with_jobs(mut self, jobs: Arc<crate::jobs::Jobs>) -> Self {
        self.jobs = jobs;
        self
    }

    /// Reads the user's messages sent during a turn before each step.
    pub fn with_steering(mut self, steering: Arc<crate::steer::Steering>) -> Self {
        self.steering = Some(steering);
        self
    }

    /// Offers the `computer` tool to a model that sees images.
    pub fn with_computer(mut self, computer: Arc<crate::computer::Computer>) -> Self {
        self.computer = Some(computer);
        self
    }

    /// Whether the `computer` tool is offered.
    fn offers_computer(&self) -> bool {
        self.computer.is_some() && self.profile.allows(crate::image::IMAGE_TOOL)
    }

    /// Runs one `computer` call after the policy allows it.
    async fn use_computer(
        &self,
        call: &ModelToolCall,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Result<crate::computer::Answer, String>, CoreError> {
        let Some(computer) = self.computer.clone() else {
            return Ok(Err("the computer tool is off".to_string()));
        };
        let arguments: Value = match serde_json::from_str(&call.arguments) {
            Ok(value) => value,
            Err(err) => return Ok(Err(format!("invalid_arguments: {err}"))),
        };
        let request = PolicyRequest::new(call.id.clone(), call.name.clone(), ToolClass::Browser)
            .with_arguments(arguments.clone());
        if let Some(denial) = self
            .check_policy(call, request, None, &mut None, events, cancel)
            .await?
        {
            return Ok(Err(denial));
        }
        Ok(
            tokio::task::spawn_blocking(move || computer.run(&arguments))
                .await
                .unwrap_or_else(|err| Err(format!("the computer call failed: {err}"))),
        )
    }

    /// Ends the turn after a step in which a tool asked for it.
    pub fn with_turn_end(mut self, end: Arc<crate::turn_end::TurnEnd>) -> Self {
        self.turn_end = Some(end);
        self
    }

    /// Takes part in an agent team: messages are read before each step, and
    /// a lead waits for working teammates before ending its turn.
    pub fn with_team(mut self, link: crate::team::TeamLink) -> Self {
        self.team = Some(link);
        self
    }

    pub fn with_edit_feedback(mut self, feedback: Arc<dyn EditFeedback>) -> Self {
        self.edit_feedback = Some(feedback);
        self
    }

    /// Writes compaction summaries with `client` instead of the main model.
    pub fn with_summarizer(mut self, client: Arc<dyn ModelClient>) -> Self {
        self.summarizer = Some(client);
        self
    }

    /// Moves a turn to a stronger model when it shows trouble.
    pub fn with_escalation(mut self, escalation: crate::route::Escalation) -> Self {
        self.escalation = Some(escalation);
        self
    }

    /// Snapshots the workspace before each turn's first change.
    pub fn with_checkpoints(mut self, store: Arc<CheckpointStore>) -> Self {
        self.checkpoints = Some(store);
        self
    }

    /// Checks every call against `policy`; calls it marks "ask" go to
    /// `approver`, or are denied when there is none.
    pub fn with_policy(
        mut self,
        policy: Arc<PolicyEngine>,
        approver: Option<Arc<dyn Approver>>,
    ) -> Self {
        self.policy = Some(policy);
        self.approver = approver;
        self
    }

    /// Who answers the policy's "ask"; `None` denies those calls.
    pub fn with_approver(mut self, approver: Option<Arc<dyn Approver>>) -> Self {
        self.approver = approver;
        self
    }

    /// The context window to work within: the profile's, or less when the
    /// model said it takes less.
    fn window(&self) -> u64 {
        let label = crate::route::label(self.client.as_ref());
        let windows = self
            .windows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        windows
            .get(&label)
            .map_or(self.profile.context_window, |window| {
                self.profile.context_window.min(*window)
            })
    }

    /// Notes the window a refused call named.
    fn learn_window(&self, error: &str) {
        if let Some(window) = compact::window_in(error) {
            self.windows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(crate::route::label(self.client.as_ref()), window);
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The tools among `tools` listed by name instead of sent (standard
    /// profile only; see [`crate::deferred`]).
    fn deferral(&self, tools: &[crate::model::ToolSchema]) -> crate::deferred::Deferral {
        if self.profile.kind != crate::profile::ProfileKind::Standard {
            return crate::deferred::Deferral::default();
        }
        crate::deferred::Deferral::new(tools, crate::deferred::Mode::from_env(), self.window())
    }

    /// The messages a turn starts from: the profile prompt, the history and
    /// the new prompt. Later system notices become user-visible notes,
    /// because many local chat templates accept one system message only.
    pub fn initial_messages(&self, history: &[TurnMessage], prompt: &str) -> Vec<ChatMessage> {
        let mut messages = Vec::with_capacity(history.len() + 2);
        let deferral = self.deferral(&self.profile.tools);
        messages.push(ChatMessage::system(if deferral.is_empty() {
            self.profile.system_prompt.clone()
        } else {
            format!(
                "{}{}",
                self.profile.system_prompt,
                deferral.prompt_section()
            )
        }));
        for message in history {
            messages.push(match message.role {
                TurnRole::User => ChatMessage {
                    images: message.images.clone(),
                    note: message.note,
                    ..ChatMessage::user(message.text.clone())
                },
                TurnRole::Assistant => ChatMessage {
                    thought: message.thought.clone(),
                    ..ChatMessage::assistant(
                        message.text.clone(),
                        message
                            .tool_calls
                            .iter()
                            .map(|call| ModelToolCall {
                                id: call.id.clone(),
                                name: call.name.clone(),
                                arguments: call.arguments.clone(),
                                extra: call.extra.clone(),
                            })
                            .collect(),
                    )
                },
                TurnRole::Tool => ChatMessage::tool(
                    message.tool_call_id.clone().unwrap_or_default(),
                    message.text.clone(),
                ),
                TurnRole::System => {
                    ChatMessage::user(format!("[ramharness notice] {}", message.text))
                }
            });
        }
        messages.push(ChatMessage::user(prompt.to_string()));
        close_open_calls(messages)
    }

    async fn run(
        mut self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> Result<TurnOutcome, CoreError> {
        let started = Instant::now();
        // `session/steer` reaches this turn while it runs.
        let steerable = self.steering.as_ref().map(crate::steer::Steering::begin);
        let mut messages = self.initial_messages(&request.history, &request.prompt);
        let mut tools = self.profile.tools.clone();
        if self.offers_computer() {
            tools.push(crate::computer::schema());
        }
        for external in &self.external {
            tools.extend(
                external
                    .schemas()
                    .await
                    .into_iter()
                    .filter(|tool| self.profile.offers(&tool.name)),
            );
        }
        // One MCP tool alone has nothing to pass on.
        let mcp = tools
            .iter()
            .filter(|tool| crate::deferred::is_mcp(&tool.name));
        let programs = mcp.count() > 1
            && !self.profile.plan_mode
            && self.profile.kind == crate::profile::ProfileKind::Standard
            && self.profile.offers(crate::program::PROGRAM_TOOL);
        if programs {
            tools.push(crate::program::schema());
        }
        let mut total = TokenUsage::default();
        let mut last_text = String::new();
        if tools.iter().any(|tool| tool.name == "pwsh") {
            self.dispatcher.warm_up("pwsh");
        }
        // Rarely used tools are listed by name and loaded with tool_search.
        // The list includes external tools here, so it replaces the one
        // `initial_messages` made from the profile's own tools.
        let deferral = self.deferral(&tools).for_messages(&messages);
        if !deferral.is_empty() {
            tools.push(crate::deferred::schema());
            if let Some(system) = messages.first_mut() {
                system.content = format!(
                    "{}{}",
                    self.profile.system_prompt,
                    deferral.prompt_section()
                );
            }
        }
        for external in &self.external {
            if tools.iter().any(|tool| external.handles(&tool.name))
                && let Some(text) = external.guidance()
                && let Some(system) = messages.first_mut()
            {
                system.content.push_str(&text);
            }
        }
        let mut loaded = crate::deferred::loaded_in(&messages, &deferral);
        let mut guards = TurnGuards {
            background: tools
                .iter()
                .filter(|tool| crate::jobs::offers_background(tool))
                .map(|tool| tool.name.clone())
                .collect(),
            programs,
            ..TurnGuards::default()
        };
        let mut last_input: u64 = 0;
        let mut bytes_at_call: usize = 0;
        let mut compacted_at_bytes: Option<usize> = None;
        let mut compactions: u32 = 0;
        // Whether the provider still had most of the last call's input.
        let mut warm = false;

        if !self
            .session_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let source = if request.history.is_empty() {
                "startup"
            } else {
                "resume"
            };
            // A subagent's start runs SubagentStart, matched on its type.
            let agent_type = self
                .hooks
                .as_deref()
                .filter(|hooks| hooks.is_subagent())
                .map(|hooks| hooks.agent_type().to_string());
            if let Some(agent_type) = &agent_type
                && let Some(hooks) = self.hooks_for(HookEvent::SubagentStart, Some(agent_type))
            {
                let outcome = hooks
                    .run(
                        HookEvent::SubagentStart,
                        Some(agent_type),
                        serde_json::json!({ "agent_type": agent_type }),
                    )
                    .await;
                for context in outcome.context {
                    self.hook_feedback(
                        HookEvent::SubagentStart,
                        &context,
                        &mut messages,
                        &events,
                        &cancel,
                    )
                    .await?;
                }
            }
            // Audit only: which instruction files the system prompt holds.
            if let Some(hooks) =
                self.hooks_for(HookEvent::InstructionsLoaded, Some("session_start"))
            {
                for file in &self.profile.instruction_files {
                    let name = file
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("");
                    let memory_type = if name.eq_ignore_ascii_case("memory.md") {
                        "Local"
                    } else {
                        "Project"
                    };
                    hooks
                        .run(
                            HookEvent::InstructionsLoaded,
                            Some("session_start"),
                            serde_json::json!({
                                "file_path": file.to_string_lossy(),
                                "memory_type": memory_type,
                                "load_reason": "session_start",
                            }),
                        )
                        .await;
                }
            }
            if let Some(monitors) = &self.monitors {
                monitors.start_always();
            }
            if let Some(hooks) = self.hooks_for(HookEvent::SessionStart, Some(source)) {
                let outcome = hooks
                    .run(
                        HookEvent::SessionStart,
                        Some(source),
                        serde_json::json!({ "source": source }),
                    )
                    .await;
                for context in outcome.context {
                    self.hook_feedback(
                        HookEvent::SessionStart,
                        &context,
                        &mut messages,
                        &events,
                        &cancel,
                    )
                    .await?;
                }
            }
            if let Some(hooks) = self.hooks_for(HookEvent::DirectoryAdded, None) {
                let later = self
                    .session_dirs
                    .as_ref()
                    .map(|dirs| dirs.dirs())
                    .unwrap_or_default();
                let added = self.dispatcher.workspace().added().to_vec();
                for dir in added.iter().filter(|dir| !later.contains(dir)) {
                    let outcome = hooks
                        .run(
                            HookEvent::DirectoryAdded,
                            None,
                            serde_json::json!({
                                "directory": dir.to_string_lossy(),
                                "source": "add_dir",
                            }),
                        )
                        .await;
                    for context in outcome.context {
                        self.hook_feedback(
                            HookEvent::DirectoryAdded,
                            &context,
                            &mut messages,
                            &events,
                            &cancel,
                        )
                        .await?;
                    }
                }
            }
        }
        // Folders added since the last turn: the dispatcher has them; the
        // model is told, and DirectoryAdded hooks run.
        let new_dirs = self
            .session_dirs
            .as_ref()
            .map(|dirs| dirs.take_new())
            .unwrap_or_default();
        for dir in new_dirs {
            note(
                "add_dir",
                format!(
                    "[The user added the folder {} to this session (/add-dir). The file tools \
                     and shell commands may read and write in it, with the workspace's \
                     protections.]",
                    dir.display()
                ),
                &mut messages,
                &events,
                &cancel,
            )
            .await?;
            if let Some(hooks) = self.hooks_for(HookEvent::DirectoryAdded, None) {
                let outcome = hooks
                    .run(
                        HookEvent::DirectoryAdded,
                        None,
                        serde_json::json!({
                            "directory": dir.to_string_lossy(),
                            "source": "slash_command",
                        }),
                    )
                    .await;
                for context in outcome.context {
                    self.hook_feedback(
                        HookEvent::DirectoryAdded,
                        &context,
                        &mut messages,
                        &events,
                        &cancel,
                    )
                    .await?;
                }
            }
        }
        // `/compact [focus]` summarizes the conversation so far and ends the
        // turn; the prompt stays after the summary, as in any compaction.
        if let Some(focus) = compact_command(&request.prompt) {
            let input = estimate_tokens(message_bytes(&messages), 0, 0);
            let done = self
                .compact(
                    &mut messages,
                    Trigger::Manual(focus),
                    input,
                    None,
                    &mut total,
                    &events,
                    &cancel,
                )
                .await?;
            let message = if done {
                "Compacted: the earlier conversation is now a summary."
            } else {
                "Nothing to compact yet."
            };
            return Ok(TurnOutcome {
                message: message.to_string(),
                usage: total,
            });
        }
        // `/goal TASK` goes on until the task is really done.
        let mut pursuit = match crate::goal::Goal::parse(&request.prompt) {
            None => None,
            Some(Ok(goal)) => Some(crate::goal::Pursuit::new(goal)),
            Some(Err(message)) => {
                return Ok(TurnOutcome {
                    message,
                    usage: total,
                });
            }
        };
        // A mode change since the last turn: the model reads it before the
        // prompt's attachments, and a replay reads the same note.
        if let Some((mode, text)) = self.mode_note.clone() {
            note(
                crate::mode::NOTE_SOURCE,
                text,
                &mut messages,
                &events,
                &cancel,
            )
            .await?;
            if let Some(switch) = &self.mode {
                switch.told(mode);
            }
        }
        // `/mcp__server__prompt args` brings in a server's prompt, logged as
        // a note so a resumed session sees the same text.
        if let Some(rest) = request.prompt.trim_start().strip_prefix('/') {
            let (name, arguments) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if let Some(future) = self
                .external
                .iter()
                .find_map(|external| external.expand_prompt(name, arguments.trim()))
            {
                let mut text = match future.await {
                    Ok(text) => format!("[MCP prompt {name}]\n{text}"),
                    Err(err) => format!("[MCP prompt {name} could not be loaded: {err}]"),
                };
                if let Some(hooks) = self.hooks_for(HookEvent::UserPromptExpansion, Some(name)) {
                    let outcome = hooks
                        .run(
                            HookEvent::UserPromptExpansion,
                            Some(name),
                            serde_json::json!({
                                "expansion_type": "mcp_prompt",
                                "command_name": name,
                                "command_args": arguments.trim(),
                                "command_source": "mcp",
                                "prompt": text,
                            }),
                        )
                        .await;
                    if let Some(reason) = outcome.blocked {
                        return Ok(TurnOutcome {
                            message: format!(
                                "A UserPromptExpansion hook blocked /{name}: {reason}"
                            ),
                            usage: TokenUsage::default(),
                        });
                    }
                    for context in outcome.context {
                        text.push_str(&format!("\n\n[UserPromptExpansion hook] {context}"));
                    }
                }
                note("mcp_prompt", text, &mut messages, &events, &cancel).await?;
            }
        }
        // A slash command's `!`command`` lines run first; their output is
        // one logged note before the prompt, so a resumed session sees it.
        if let Some(job) = self
            .prompt_shell
            .as_ref()
            .and_then(|shell| shell.take(&request.prompt))
        {
            let text = self
                .prompt_shell_outputs(job, &mut guards, &events, &cancel)
                .await?;
            note("command_shell", text, &mut messages, &events, &cancel).await?;
        }
        for (index, raw) in crate::mention::mentions(&request.prompt)
            .into_iter()
            .enumerate()
        {
            self.attach_mention(index, &raw, &mut messages, &events, &cancel)
                .await?;
        }
        // A hook that watches `read` sees every read, so then the model asks.
        let watched = (self.hooks.as_ref())
            .is_some_and(|hooks| hooks.has(HookEvent::PreToolUse, Some("read")));
        if self.profile.offers("read") && !watched {
            let mut left = crate::mention::MAX_NAMED;
            for raw in crate::mention::named(&request.prompt) {
                if left > 0
                    && self
                        .attach_named(&raw, &mut messages, &events, &cancel)
                        .await?
                {
                    left -= 1;
                }
            }
        }
        // Images sent with the prompt (pasted in chat): one logged note, so
        // a resumed session sees them too. `[Image #N]` in the prompt names
        // the Nth.
        if !request.images.is_empty() {
            let count = request.images.len();
            if self.profile.sees_images {
                let names: Vec<String> = (1..=count).map(|n| format!("[Image #{n}]")).collect();
                note_with_images(
                    "paste",
                    format!("{}: pasted with the prompt", names.join(" ")),
                    request.images.clone(),
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            } else {
                note(
                    "paste",
                    format!(
                        "[{count} pasted image(s) not attached: this model does not take images]"
                    ),
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            }
        }
        if let Some(hooks) = self.hooks_for(HookEvent::UserPromptSubmit, None) {
            let outcome = hooks
                .run(
                    HookEvent::UserPromptSubmit,
                    None,
                    serde_json::json!({ "prompt": request.prompt }),
                )
                .await;
            if let Some(reason) = outcome.blocked {
                return Ok(TurnOutcome {
                    message: format!("A UserPromptSubmit hook blocked this prompt: {reason}"),
                    usage: TokenUsage::default(),
                });
            }
            for context in outcome.context {
                self.hook_feedback(
                    HookEvent::UserPromptSubmit,
                    &context,
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            }
        }
        let mut stop_continues: u32 = 0;
        // Until the turn ends, however it ends.
        let _awake = pursuit.as_ref().and_then(|_| crate::awake::Hold::new());
        if let Some(pursuit) = &pursuit {
            let opening = pursuit.goal.opening();
            note("goal", opening, &mut messages, &events, &cancel).await?;
        }

        let mut client = self.client.clone();
        let mut escalated = false;
        // Under a goal its time is the limit, not the number of steps.
        let mut last_step = match &pursuit {
            Some(_) => u32::MAX,
            None => self.profile.max_steps,
        };
        let mut step = 0;
        while step < last_step {
            step += 1;
            if let Some(pursuit) = &mut pursuit
                && pursuit.time_ran_out()
            {
                last_step = step.saturating_add(crate::goal::STEPS_AFTER_TIME);
                let over = pursuit.out_of_time();
                note("goal", over, &mut messages, &events, &cancel).await?;
            }
            if !escalated
                && let Some(escalation) = &self.escalation
                && let Some(reason) = escalation.reason(guards.failures, step)
            {
                escalated = true;
                ram_events::notice!(
                    "escalating to {} ({reason})",
                    crate::route::label(escalation.client.as_ref())
                );
                client = escalation.client.clone();
            }
            if let Some(share) = self.profile.compact_at {
                let bytes = message_bytes(&messages);
                let estimate = estimate_tokens(bytes, last_input, bytes_at_call);
                let grown = compacted_at_bytes.is_none_or(|at| bytes > at + at / 4);
                if grown
                    && (pursuit.is_some() || compactions < self.profile.max_compactions_per_turn)
                    && estimate > (self.window() as f64 * share) as u64
                {
                    let last = LastCall {
                        client: client.as_ref(),
                        tools: self.offered(&deferral, &tools, &loaded),
                    };
                    if self
                        .compact(
                            &mut messages,
                            Trigger::Threshold,
                            estimate,
                            warm.then_some(last),
                            &mut total,
                            &events,
                            &cancel,
                        )
                        .await?
                    {
                        compactions += 1;
                    }
                    compacted_at_bytes = Some(message_bytes(&messages));
                }
            }
            if let Some(most) = self.profile.summarize_leftovers
                && last_input > most
            {
                let per_token = bytes_per_token(&messages, &self.profile.tools, last_input);
                let keep = self.profile.keep_output_tokens.min(self.window() / 5);
                let (left, steps) = compact::leftovers(&messages, keep, per_token);
                if left > most {
                    let last = LastCall {
                        client: client.as_ref(),
                        tools: self.offered(&deferral, &tools, &loaded),
                    };
                    self.compact(
                        &mut messages,
                        Trigger::Leftovers(steps),
                        last_input,
                        warm.then_some(last),
                        &mut total,
                        &events,
                        &cancel,
                    )
                    .await?;
                }
            }
            // An approved `exit_plan_mode` turned plan mode off: the rest of
            // the turn carries the plan out with the full tool set.
            if self.profile.plan_mode
                && let Some(switch) = self.mode.clone()
                && !switch.mode().plan
                && let Some(unplanned) = self.unplanned.take()
            {
                for tool in &unplanned.tools {
                    if !tools.iter().any(|offered| offered.name == tool.name) {
                        tools.push(tool.clone());
                    }
                }
                self.profile = *unplanned;
                let mode = switch.mode();
                self.enter(mode);
                note(
                    crate::mode::NOTE_SOURCE,
                    mode.note(),
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
                switch.told(mode);
            }
            // The user changed the permission mode while the agent works: it
            // counts from here, not from the next prompt.
            if let Some(switch) = self.mode.clone()
                && switch.mode().permission != self.permission
                && switch.mode().plan == self.profile.plan_mode
            {
                let (mode, policy, text) = switch.begin_turn();
                self.policy = policy;
                self.enter(mode);
                if let Some(text) = text {
                    note(
                        crate::mode::NOTE_SOURCE,
                        text,
                        &mut messages,
                        &events,
                        &cancel,
                    )
                    .await?;
                    switch.told(mode);
                }
            }
            if let Some(text) = self.monitors.as_ref().and_then(|m| m.take_output()) {
                note("monitor", text, &mut messages, &events, &cancel).await?;
            }
            if let Some(text) = self.team.as_ref().and_then(|team| team.inbox.take()) {
                note("team", text, &mut messages, &events, &cancel).await?;
            }
            if let Some(text) = self.steering.as_ref().and_then(|steering| steering.take()) {
                note("steer", text, &mut messages, &events, &cancel).await?;
            }
            if let Some(text) = self.jobs.take_stopped_by_user() {
                note("jobs", text, &mut messages, &events, &cancel).await?;
            }
            if let Some(text) = self.jobs.take_watched() {
                note("monitor", text, &mut messages, &events, &cancel).await?;
            }
            self.watched_changes(&mut messages, &events, &cancel)
                .await?;
            let switch_notes = std::mem::take(
                &mut self
                    .model_state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .notes,
            );
            for text in switch_notes {
                self.hook_feedback(
                    HookEvent::PostModelSwitch,
                    &text,
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            }
            let item_id = format!("msg-{step}");
            let mut overflow_retried = false;
            let mut sampling;
            let mut reply = loop {
                bytes_at_call = message_bytes(&messages);
                sampling = self.sampling.get();
                let result = client
                    .complete(
                        ModelRequest {
                            messages: self.sendable(&messages),
                            tools: self.offered(&deferral, &tools, &loaded),
                            sampling: sampling.clone(),
                        },
                        StreamTarget {
                            events: events.clone(),
                            item_id: item_id.clone(),
                        },
                        cancel.clone(),
                    )
                    .await;
                match result {
                    Err(CoreError::Provider(error))
                        if !overflow_retried && compact::is_context_overflow(&error) =>
                    {
                        overflow_retried = true;
                        self.learn_window(&error);
                        let input = last_input.max(self.window());
                        if !self
                            .compact(
                                &mut messages,
                                Trigger::Overflow,
                                input,
                                None,
                                &mut total,
                                &events,
                                &cancel,
                            )
                            .await?
                        {
                            return Err(CoreError::Provider(error));
                        }
                        compacted_at_bytes = Some(message_bytes(&messages));
                    }
                    // A job of many hours outlives a provider that is away.
                    Err(CoreError::Provider(error)) => {
                        let Some(wait) = pursuit.as_mut().and_then(|goal| goal.wait_out(&error))
                        else {
                            return Err(CoreError::Provider(error));
                        };
                        ram_events::notice!(
                            "no answer from the model ({error}); asking again in {} min",
                            wait.as_secs().div_ceil(60)
                        );
                        let attempt = pursuit.as_ref().map_or(1, crate::goal::Pursuit::outages) + 1;
                        let retry = TurnEvent::ModelRetry {
                            limited: false,
                            wait_secs: wait.as_secs(),
                            attempt,
                            attempts: attempt,
                            reason: error,
                        };
                        emit(&events, &cancel, retry).await?;
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                            _ = tokio::time::sleep(wait) => {}
                        }
                    }
                    other => break other?,
                }
            };
            if let Some(pursuit) = &mut pursuit {
                pursuit.answered();
            }
            crate::written::take_calls(&mut reply, &tools, step);
            crate::written::take_ending(&mut reply, &tools, &last_text);
            crate::repair::calls(&mut reply, &tools);
            last_input = reply.usage.input_tokens;
            warm = last_input > 0 && reply.cached_input_tokens * 2 >= last_input;
            total.add(reply.usage);
            let answered = reply
                .model
                .clone()
                .unwrap_or_else(|| crate::route::label(client.as_ref()));
            self.model_answered(&answered).await;
            let thought = self.thought_to_keep(&reply, answered);
            emit(
                &events,
                &cancel,
                TurnEvent::ModelCall {
                    step,
                    model: Some(
                        reply
                            .model
                            .clone()
                            .unwrap_or_else(|| crate::route::label(client.as_ref())),
                    ),
                    usage: reply.usage,
                    cached_input_tokens: reply.cached_input_tokens,
                    thought: thought.clone(),
                    finish_reason: reply.finish_reason.clone(),
                    settings: settings_json(&sampling, &reply.sampling),
                    text: reply.text.clone(),
                    tool_calls: reply
                        .tool_calls
                        .iter()
                        .map(|call| TurnToolCall {
                            id: call.id.clone(),
                            name: call.name.clone(),
                            arguments: call.arguments.clone(),
                            extra: call.extra.clone(),
                        })
                        .collect(),
                },
            )
            .await?;
            if !reply.text.is_empty() {
                emit(
                    &events,
                    &cancel,
                    TurnEvent::ItemCompleted {
                        item_id,
                        text: reply.text.clone(),
                    },
                )
                .await?;
                last_text = reply.text.clone();
            }
            messages.push(ChatMessage {
                thought,
                ..ChatMessage::assistant(reply.text.clone(), reply.tool_calls.clone())
            });
            let thought = std::mem::take(&mut guards.thinking);
            if !reply.tool_calls.is_empty() {
                guards.empty_nudges = 0;
                guards.cut_replies = 0;
                guards.said.clear();
                if let Some(pursuit) = &mut pursuit {
                    pursuit.worked = true;
                }
            }
            if reply.tool_calls.is_empty() {
                // Text that stops in the middle is not the end of the task.
                let broken = reply.finish_reason.as_deref() == Some(crate::openai::BROKEN_OFF);
                let cut = match reply.finish_reason.as_deref() {
                    Some("length" | "max_tokens") => Some("reached the output limit"),
                    _ if broken => Some("broke off with the connection"),
                    _ => None,
                };
                if let Some(how) = cut.filter(|_| !reply.text.trim().is_empty()) {
                    if guards.cut_replies < MAX_CUT_REPLIES {
                        guards.cut_replies += 1;
                        guards.said.push_str(&reply.text);
                        let message = format!(
                            "[harness] Your reply {how}. Go on exactly where it stopped, without repeating what is there. Do what is left in smaller parts."
                        );
                        note("harness", message, &mut messages, &events, &cancel).await?;
                        continue;
                    }
                    if broken {
                        return Err(CoreError::Provider(format!(
                            "the connection broke within the answer {} times in a row",
                            MAX_CUT_REPLIES + 1
                        )));
                    }
                }
                guards.cut_replies = 0;
                let whole = std::mem::take(&mut guards.said) + &reply.text;
                if thought && !reply.text.trim().is_empty() {
                    let message = "[harness] Good. Do that now. If nothing is left to do, reply with the result."
                        .to_string();
                    note("harness", message, &mut messages, &events, &cancel).await?;
                    continue;
                }
                // An empty reply is a model hiccup, not an answer: ask once
                // more before ending the turn on nothing, and twice when it
                // thought without an end.
                let endless = match reply.finish_reason.as_deref() {
                    Some("length" | "max_tokens") => {
                        Some("used up the whole output limit, so nothing came after it")
                    }
                    Some("repetition") => Some("went round in circles and was stopped"),
                    _ => None,
                };
                let nudges = if endless.is_some() { 2 } else { 1 };
                if reply.text.trim().is_empty() && guards.empty_nudges < nudges {
                    guards.empty_nudges += 1;
                    // The log replays no message for an empty reply; keep the
                    // live conversation the same.
                    messages.pop();
                    let message = match endless {
                        Some(how) => format!(
                            "[harness] Your thinking {how}. Do not think it all through again. Make the one tool call now that tests your best idea, or reply with the result."
                        ),
                        None => "[harness] Your reply was empty. Continue the task with a tool call, or reply with the result.".to_string(),
                    };
                    note("harness", message, &mut messages, &events, &cancel).await?;
                    continue;
                }
                if !guards.text_call_nudged
                    && let Some(name) = text_tool_call(&reply.text, &tools)
                {
                    // A small model sometimes writes the call it means to make
                    // as plain text; ending the turn on it would answer nothing.
                    guards.text_call_nudged = true;
                    let message = format!(
                        "[harness] Your reply was the text {name}{{...}}, not a tool call, so nothing ran. Make the call through the tools interface, or reply with the result."
                    );
                    note("harness", message, &mut messages, &events, &cancel).await?;
                    continue;
                }
                if let Some(message) = guards.tests.unanswered(
                    &guards.changed,
                    &guards.created,
                    self.dispatcher.workspace().root(),
                ) {
                    guards.repeats.replied();
                    note("harness", message, &mut messages, &events, &cancel).await?;
                    continue;
                }
                let running = self.jobs.running();
                if !running.is_empty() && !guards.jobs_reminded {
                    guards.jobs_reminded = true;
                    let end = match (self.profile.one_turn, self.dispatcher.is_open()) {
                        (false, _) => "",
                        (true, true) => {
                            " They go on after this session, which ends with your reply."
                        }
                        (true, false) => {
                            " This session ends with your reply, and they are stopped with it: never say that one still runs or can be opened, but give the command that starts it."
                        }
                    };
                    let message = format!(
                        "[jobs] Still running: {}.{end} The user has your reply above. What they asked to have running, such as a server, stays running. Stop with job_stop only what you started for your own checks. If the reply needs a result, wait with job_output (wait_secs). Then write only what to add to the reply, and do not repeat it.",
                        running.join(", ")
                    );
                    guards.answered = Some(whole);
                    note("jobs", message, &mut messages, &events, &cancel).await?;
                    continue;
                }
                // A message the user sent during the last step is answered
                // in this turn; with none, steering closes here.
                if let Some(text) = steerable.as_ref().and_then(crate::steer::Running::finish) {
                    guards.answered = None;
                    note("steer", text, &mut messages, &events, &cancel).await?;
                    continue;
                }
                // A lead goes on while its teammates work: their messages
                // are its next input.
                if let Some(team) = &self.team {
                    if let Some(text) = team.next_for_lead(&cancel).await {
                        note("team", text, &mut messages, &events, &cancel).await?;
                        continue;
                    }
                    // Esc while waiting for teammates.
                    if cancel.is_cancelled() {
                        return Err(CoreError::Cancelled);
                    }
                }
                // What came after the reminder adds to the reply; only a
                // reply as long as the first one stands in its place.
                let whole = match guards.answered.take() {
                    Some(first) if whole.len() < first.len() => {
                        format!("{}\n\n{}", first.trim_end(), whole.trim_start())
                    }
                    _ => whole,
                };
                if stop_continues < MAX_STOP_HOOK_CONTINUES
                    && let Some(hooks) = self.hooks_for(HookEvent::Stop, None)
                {
                    let outcome = hooks
                        .run(
                            HookEvent::Stop,
                            None,
                            serde_json::json!({
                                "stop_hook_active": stop_continues > 0,
                                "last_assistant_message": whole,
                            }),
                        )
                        .await;
                    if let Some(reason) = outcome.blocked {
                        stop_continues += 1;
                        self.hook_feedback(
                            HookEvent::Stop,
                            &reason,
                            &mut messages,
                            &events,
                            &cancel,
                        )
                        .await?;
                        continue;
                    }
                }
                if let Some(goal) = &mut pursuit {
                    let missing = self
                        .missing(goal, &whole, &mut total, &mut guards, &events, &cancel)
                        .await?;
                    match missing {
                        Ok(ending) => {
                            return self
                                .goal_ended(whole, &ending, total, &events, &cancel)
                                .await;
                        }
                        Err(missing) => {
                            // A new round: its reply stands on its own.
                            guards.jobs_reminded = false;
                            stop_continues = 0;
                            let text = format!(
                                "[goal] Not done yet. {missing}\n\nGo on until it is: put the work right, not the check. If a point is wrong or cannot be done, say why in your reply."
                            );
                            note("goal", text, &mut messages, &events, &cancel).await?;
                            continue;
                        }
                    }
                }
                return Ok(TurnOutcome {
                    message: whole,
                    usage: total,
                });
            }

            let numbers =
                self.profile.meter && self.profile.kind == crate::profile::ProfileKind::Minimal;
            let mut meter = numbers.then(|| {
                format!(
                    "\n[meter] step {step}/{} | context {} tokens ({} cached) | output so far {} tokens | {}s elapsed",
                    self.profile.max_steps,
                    reply.usage.input_tokens,
                    reply.cached_input_tokens,
                    total.output_tokens,
                    started.elapsed().as_secs()
                )
            });
            if self.profile.meter && !numbers {
                meter = pace(step, last_step, &guards.changed);
            }
            // `forget` is answered by the loop itself: it clears older outputs
            // through the same logged change as automatic clearing.
            let mut forget_ids: Vec<String> = Vec::new();
            let mut internal: Vec<Option<String>> = Vec::with_capacity(reply.tool_calls.len());
            // Pictures `view_image` shows after this step's results.
            let mut images: Vec<(String, String)> = Vec::new();
            let mut calls = reply.tool_calls.clone();
            // A call that moves the session runs alone in its step.
            let mover = reply.tool_calls.iter().position(|call| {
                self.external
                    .iter()
                    .any(|external| external.handles(&call.name) && external.ends_turn(&call.name))
            });
            for (index, call) in reply.tool_calls.iter().enumerate() {
                if let Some(at) = mover.filter(|at| *at != index) {
                    internal.push(Some(format!(
                        "Not run: `{}` in the same step moves the session, so it runs alone. \
                         Send this call again after the move if it is still needed.",
                        reply.tool_calls[at].name
                    )));
                    continue;
                }
                if deferral.defers(&call.name) {
                    loaded.insert(call.name.clone());
                }
                if call.name == crate::deferred::TOOL_SEARCH && !deferral.is_empty() {
                    let (text, names) = deferral.answer(&call.arguments);
                    loaded.extend(names);
                    internal.push(Some(text));
                    continue;
                }
                if let Some(query) = deferral.asked_as_skill(&call.name, &call.arguments) {
                    let (text, names) = deferral.answer(&query);
                    loaded.extend(names);
                    internal.push(Some(text));
                    continue;
                }
                if (call.name == crate::jobs::JOB_OUTPUT_TOOL
                    || call.name == crate::jobs::JOB_STOP_TOOL)
                    && self.profile.allows(&call.name)
                {
                    let arguments =
                        serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
                    internal.push(Some(
                        crate::jobs::answer(&self.jobs, &call.name, &arguments).await,
                    ));
                    continue;
                }
                if call.name == crate::computer::COMPUTER_TOOL && self.offers_computer() {
                    let answer = match self.use_computer(call, &events, &cancel).await? {
                        Ok((text, Some(url))) => {
                            images.push(("screenshot".to_string(), url));
                            text
                        }
                        Ok((text, None)) => text,
                        Err(message) => message,
                    };
                    internal.push(Some(answer));
                    continue;
                }
                if call.name == crate::image::IMAGE_TOOL && self.profile.allows(&call.name) {
                    let answer = match self.view_image(call, &events, &cancel).await? {
                        Ok((shown, image)) => {
                            let text = format!(
                                "Showing {shown} ({}, {} KB); the picture follows.",
                                image.mime,
                                image.bytes.div_ceil(1024)
                            );
                            images.push((shown, image.data_url));
                            text
                        }
                        Err(message) => message,
                    };
                    internal.push(Some(answer));
                    continue;
                }
                if call.name == crate::todo::TODO_TOOL && self.profile.allows(&call.name) {
                    let answer = match self.task_hooks(&messages, call).await {
                        Some(refusal) => refusal,
                        None => crate::todo::answer(&call.arguments),
                    };
                    internal.push(Some(answer));
                    continue;
                }
                if call.name == crate::skills::SKILL_TOOL && self.profile.allows(&call.name) {
                    let arguments =
                        serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
                    // A forked skill is a subagent's task. One with shell
                    // lines is loaded here, where they can run.
                    if let Some(task) = self.profile.skills.forked(&arguments)
                        && self.has_external(SUBAGENT_TOOL)
                        && self.profile.skills.shell(&arguments).is_none()
                    {
                        calls[index].name = SUBAGENT_TOOL.to_string();
                        calls[index].arguments = task.to_string();
                        internal.push(None);
                        continue;
                    }
                    if let (Some(monitors), Some(name)) = (
                        &self.monitors,
                        arguments.get("name").and_then(Value::as_str),
                    ) {
                        monitors.skill_loaded(name);
                    }
                    let mut answer = self.profile.skills.answer(&arguments);
                    if let Some(shell) = self.profile.skills.shell(&arguments) {
                        if shell.allowed {
                            answer.push_str(
                                "\n\n[Output of this skill's shell commands, run as it loaded]",
                            );
                            let prefix = format!("{}-shell", call.id);
                            let origin = ShellOrigin {
                                name: &shell.name,
                                source: shell.source,
                                kind: "skill",
                                invoked_by: "model",
                                id_prefix: &prefix,
                            };
                            answer.push_str(
                                &self
                                    .shell_lines(
                                        &shell.commands,
                                        &origin,
                                        &mut guards,
                                        &events,
                                        &cancel,
                                    )
                                    .await?,
                            );
                        } else {
                            answer.push_str(
                                "\n\n[The !`...` shell commands of this skill were not run: the \
                                 workspace is not trusted.]",
                            );
                        }
                    }
                    internal.push(Some(answer));
                    continue;
                }
                if call.name != FORGET_TOOL {
                    internal.push(None);
                    continue;
                }
                let arguments = serde_json::from_str::<Value>(&call.arguments).ok();
                let keep = arguments
                    .as_ref()
                    .and_then(|value| value.get("keep_last").and_then(Value::as_u64))
                    .unwrap_or(1)
                    .min(20) as usize;
                // What the model keeps from the outputs it clears: its
                // result carries it, so it outlives them (summarize, then drop).
                let note: String = arguments
                    .as_ref()
                    .and_then(|value| value.get("note").and_then(Value::as_str))
                    .map(str::trim)
                    .unwrap_or_default()
                    .chars()
                    .take(4000)
                    .collect();
                // The current step counts as one of the kept steps.
                let ids: Vec<String> = clearable_tool_outputs(&messages, keep + 1)
                    .into_iter()
                    .filter(|id| !forget_ids.contains(id))
                    .collect();
                let bytes: usize = messages
                    .iter()
                    .filter(|message| {
                        message.role == ChatRole::Tool
                            && message
                                .tool_call_id
                                .as_ref()
                                .is_some_and(|id| ids.contains(id))
                    })
                    .map(|message| message.content.len())
                    .sum();
                let mut answer = if ids.is_empty() {
                    "Nothing to clear: no long outputs older than the kept steps.".to_string()
                } else {
                    format!(
                        "Cleared {} earlier tool output(s), about {} tokens.",
                        ids.len(),
                        bytes / 4
                    )
                };
                if !note.is_empty() {
                    answer.push_str(&format!("\nYour note on them: {note}"));
                }
                internal.push(Some(answer));
                forget_ids.extend(ids);
            }
            guards.repeats.set_visible(whole_outputs(&messages));
            if !guards.warmed {
                guards.warmed = true;
                self.warm_checkpoint();
            }
            // Only a text for people is held against what was seen.
            if calls.iter().any(|call| call.name == "write") {
                let shown = |message: &&ChatMessage| {
                    matches!(message.role, ChatRole::User | ChatRole::Tool)
                };
                for message in messages.iter().filter(shown) {
                    // What the harness said about a text quotes that text.
                    let shown = message.content.split("\n\n[ramharness] ").next();
                    crate::figures::see(&mut guards.seen, shown.unwrap_or_default());
                }
            }
            let (results, shown) = self
                .run_tools(
                    &calls,
                    &internal,
                    meter.as_deref(),
                    &mut guards,
                    &events,
                    &cancel,
                )
                .await?;
            for (call_id, mut output) in results {
                deferral.sent_to(&mut output, &mut loaded);
                messages.push(ChatMessage::tool(call_id, output));
            }
            images.extend(shown);
            if self.profile.kind == crate::profile::ProfileKind::Standard {
                let workspace = self.dispatcher.workspace();
                let resolve = |raw: &str| workspace.resolve_existing(raw).ok();
                let found =
                    crate::nested::found(workspace.root(), resolve, &reply.tool_calls, &messages);
                for (file, text) in found {
                    if let Some(hooks) =
                        self.hooks_for(HookEvent::InstructionsLoaded, Some("nested_traversal"))
                    {
                        let loaded = serde_json::json!({
                            "file_path": file.to_string_lossy(),
                            "memory_type": "Project",
                            "load_reason": "nested_traversal",
                        });
                        hooks
                            .run(
                                HookEvent::InstructionsLoaded,
                                Some("nested_traversal"),
                                loaded,
                            )
                            .await;
                    }
                    note("instructions", text, &mut messages, &events, &cancel).await?;
                }
            }
            if !images.is_empty() {
                let (names, urls): (Vec<String>, Vec<String>) = images.into_iter().unzip();
                note_with_images(
                    crate::image::IMAGE_TOOL,
                    format!("[view_image] {}", names.join(", ")),
                    urls,
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            }
            if !forget_ids.is_empty() {
                emit(
                    &events,
                    &cancel,
                    TurnEvent::ContextReduced(ContextChange::ToolOutputsCleared {
                        call_ids: forget_ids.clone(),
                        input_tokens: reply.usage.input_tokens,
                        window_tokens: self.window(),
                    }),
                )
                .await?;
                clear_outputs(&mut messages, &forget_ids);
            }
            if let Some(steer) = guards.repeats.circling() {
                guards.thinking = matches!(steer, Steer::Think(_));
                let (Steer::Think(message) | Steer::Finish(message)) = steer;
                note("harness", message, &mut messages, &events, &cancel).await?;
            }
            if let Some(message) = guards.repeats.stopped() {
                if pursuit.is_some() {
                    let ending = format!("{} the work went in circles.", crate::goal::NOT_DONE);
                    return self
                        .goal_ended(message, &ending, total, &events, &cancel)
                        .await;
                }
                return Ok(TurnOutcome {
                    message,
                    usage: total,
                });
            }
            if let Some(message) = self.turn_end.as_ref().and_then(|end| end.take()) {
                return Ok(TurnOutcome {
                    message,
                    usage: total,
                });
            }
            // Without this a turn of 200 steps ended with "let me upload it
            // again" as its answer, and all it had found was lost.
            if step > 1 && step + 1 == last_step {
                note(
                    "harness",
                    LAST_STEP.to_string(),
                    &mut messages,
                    &events,
                    &cancel,
                )
                .await?;
            }
            self.maybe_clear_tool_outputs(
                &mut messages,
                reply.usage.input_tokens,
                &events,
                &cancel,
            )
            .await?;
        }

        let message = if last_text.is_empty() {
            format!(
                "Stopped after {step} model calls without a final answer (profile step budget)."
            )
        } else {
            last_text
        };
        if let Some(pursuit) = &pursuit {
            let ending = format!(
                "{} the {} were over.",
                crate::goal::NOT_DONE,
                pursuit.goal.time()
            );
            return self
                .goal_ended(message, &ending, total, &events, &cancel)
                .await;
        }
        Ok(TurnOutcome {
            message,
            usage: total,
        })
    }

    /// What a goal still misses after `reply`, as the next note says it; or,
    /// with nothing missing or no use in going on, the line that ends it.
    async fn missing(
        &self,
        pursuit: &mut crate::goal::Pursuit,
        reply: &str,
        total: &mut TokenUsage,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Result<String, String>, CoreError> {
        use crate::goal;
        let checks = pursuit.goal.checks.clone();
        let mut failed = Vec::new();
        for command in &checks {
            let output = self.goal_check(command, guards, events, cancel).await?;
            if !goal::passed(&output) {
                failed.push(goal::failure(command, &output));
            }
        }
        let over = pursuit.over;
        let missing = if !failed.is_empty() {
            failed.join("\n\n")
        } else if over && !checks.is_empty() {
            return Ok(Ok(format!(
                "{} the {} were over. {} passed; the rest was not looked at again.",
                goal::NOT_DONE,
                pursuit.goal.time(),
                goal::listed(&checks)
            )));
        } else if over {
            String::new()
        } else {
            let passed = match checks.is_empty() {
                true => String::new(),
                false => format!("{} passed, and ", goal::listed(&checks)),
            };
            let look = pursuit.goal.look(
                &self.client,
                &self.dispatcher,
                &self.profile.tools,
                reply,
                total,
            );
            let verdict = tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                verdict = look => verdict,
            };
            match verdict {
                Ok(goal::Verdict::Done) => {
                    return Ok(Ok(format!(
                        "{} {passed}a second look at the files found nothing missing.",
                        goal::DONE
                    )));
                }
                Ok(goal::Verdict::Question) => {
                    return Ok(Ok(format!(
                        "{} it needs your answer. Send /goal with it to go on.",
                        goal::NOT_DONE
                    )));
                }
                Ok(goal::Verdict::Missing(points)) if !points.is_empty() => {
                    format!("Still missing:\n- {}", points.join("\n- "))
                }
                Ok(goal::Verdict::Missing(_)) => {
                    "A second look found it unfinished. Compare it with the request point by point."
                        .to_string()
                }
                Err(why) if !checks.is_empty() => {
                    return Ok(Ok(format!(
                        "{} {passed}but a second look at the files did not work: {why}.",
                        goal::DONE
                    )));
                }
                Err(why) => {
                    return Ok(Ok(format!(
                        "{} nobody could look at it a second time: {why}.",
                        goal::NOT_DONE
                    )));
                }
            }
        };
        let end = if over {
            Some(format!("the {} were over", pursuit.goal.time()))
        } else {
            pursuit.missed(&missing).map(str::to_string)
        };
        Ok(match end {
            Some(why) => Ok(format!("{} {why}. {missing}", goal::NOT_DONE)
                .trim_end()
                .to_string()),
            None => Err(missing),
        })
    }

    /// Runs one of a goal's checks as the session's own shell call: hooks,
    /// policy, approvals and sandbox apply.
    async fn goal_check(
        &self,
        command: &str,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<String, CoreError> {
        let shell = ["bash", "pwsh", "cmd"].into_iter().find(|name| {
            self.profile.offers(name) && self.profile.tools.iter().any(|tool| tool.name == *name)
        });
        let Some(shell) = shell else {
            return Ok("this profile has no shell tool".to_string());
        };
        guards.goal_checks += 1;
        let call = ModelToolCall {
            id: format!("goal-check-{}", guards.goal_checks),
            name: shell.to_string(),
            arguments: serde_json::json!({
                "command": command,
                "timeout_ms": crate::goal::CHECK_TIME_MS,
            })
            .to_string(),
            extra: None,
        };
        let (outputs, _) = self
            .run_tools(
                std::slice::from_ref(&call),
                &[None],
                None,
                guards,
                events,
                cancel,
            )
            .await?;
        let output = outputs.into_iter().next().map(|(_, output)| output);
        Ok(output.unwrap_or_default().replace("\r\n", "\n"))
    }

    /// Ends a goal's turn: `ending` says how it stands, to people and, on the
    /// reply's last line, to whoever reads the result.
    async fn goal_ended(
        &self,
        reply: String,
        ending: &str,
        usage: TokenUsage,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<TurnOutcome, CoreError> {
        let item_id = "goal".to_string();
        let delta = TurnEvent::ItemDelta {
            item_id: item_id.clone(),
            delta: ending.to_string(),
        };
        emit(events, cancel, delta).await?;
        let text = ending.to_string();
        emit(events, cancel, TurnEvent::ItemCompleted { item_id, text }).await?;
        Ok(TurnOutcome {
            message: format!("{}\n\n{ending}", reply.trim_end()),
            usage,
        })
    }

    /// The thinking to send back with the next steps. Not one that was cut or
    /// went in circles, and not one that fills an eighth of the window.
    fn thought_to_keep(&self, reply: &ModelReply, model: String) -> Option<Thought> {
        let field = reply.reasoning_field?;
        let whole = !matches!(
            reply.finish_reason.as_deref(),
            Some("length" | "max_tokens" | "repetition")
        );
        let fits = reply.reasoning.len() as u64 / 4 <= self.window() / 8;
        (whole && fits && !reply.reasoning.trim().is_empty()).then(|| Thought {
            text: reply.reasoning.clone(),
            field,
            model,
        })
    }

    /// Clearing of old steps: once a call's input passes the profile's share of
    /// the window, or enough lies behind the newest steps, what older calls
    /// returned, the long texts they sent and the thinking about them go. In
    /// a run of 195 calls more than half of each late call was files the
    /// model had written and rewritten (26 December 2026). The change is logged first, so replay sees the same thing.
    async fn maybe_clear_tool_outputs(
        &self,
        messages: &mut [ChatMessage],
        input_tokens: u64,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let Some(share) = self.profile.clear_tool_outputs_at else {
            return Ok(());
        };
        // The new tool results are not in `input_tokens` yet; estimate them.
        let new = messages
            .iter()
            .rev()
            .take_while(|message| message.role == ChatRole::Tool)
            .count();
        let (sent, unsent) = messages.split_at(messages.len() - new);
        let per_token = bytes_per_token(sent, &self.profile.tools, input_tokens);
        let bytes: usize = unsent.iter().map(|message| message.content.len()).sum();
        let pending = (bytes as f64 / per_token) as u64;
        let window = self.window();
        let full = input_tokens + pending > (window as f64 * share) as u64;
        let old = clearable_calls(messages, self.profile.keep_recent_steps);
        // The newest outputs stay, also when the window fills up: a model that
        // lost all but its last steps read the same files again. A small
        // window has less room for them.
        let keep = self.profile.keep_output_tokens.min(window / 5);
        let mut ids = behind_the_newest(messages, &old, keep, per_token);
        let freed = tokens_of(messages, &ids, per_token);
        let stale = self.profile.clear_stale_tokens;
        if !(full && worth_clearing(freed, window)) && stale.is_none_or(|enough| freed < enough) {
            // Clearing rewrites earlier messages, so the provider's prompt
            // cache misses from there on. Clear only when it frees a real
            // share of the window, not one more output each step (Anthropic's
            // `clear_at_least`); compaction remains the backstop.
            if !full || !worth_clearing(tokens_of(messages, &old, per_token), window) {
                return Ok(());
            }
            ids = old;
        }
        emit(
            events,
            cancel,
            TurnEvent::ContextReduced(ContextChange::ToolOutputsCleared {
                call_ids: ids.clone(),
                input_tokens: input_tokens + pending,
                window_tokens: self.window(),
            }),
        )
        .await?;
        clear_outputs(messages, &ids);
        Ok(())
    }

    /// Applies the permission policy to one prepared call. Returns the text
    /// of a denial, or `None` when the call may run.
    /// Logs `tool.started` and waits until it is durable: nothing runs before
    /// the log has it (the pre-spawn barrier).
    async fn log_start(
        &self,
        call: &ModelToolCall,
        arguments: Value,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let (durable, written) = DurableAck::new();
        emit(
            events,
            cancel,
            TurnEvent::ToolStarted {
                call_id: call.id.clone(),
                tool: call.name.clone(),
                arguments,
                durable,
            },
        )
        .await?;
        tokio::select! {
            _ = cancel.cancelled() => Err(CoreError::Cancelled),
            acked = written => acked.map_err(|_| {
                CoreError::Provider("the session stopped before the tool call was logged".to_string())
            }),
        }
    }

    async fn check_policy(
        &self,
        call: &ModelToolCall,
        request: PolicyRequest,
        preset: Option<HookPermission>,
        updated: &mut Option<Value>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, CoreError> {
        let Some(policy) = &self.policy else {
            return Ok(None);
        };
        let mut decision = policy.evaluate(&request);
        // A PreToolUse hook's `ask` turns an allowed call into a question.
        let forced_ask = preset == Some(HookPermission::Ask) && decision.is_allowed();
        if decision.is_allowed() && !forced_ask {
            return Ok(None);
        }
        if forced_ask {
            decision.reason = "a PreToolUse hook asked for approval".to_string();
        }
        let needs_approval = decision.requires_approval() || forced_ask;
        // A PermissionRequest hook answers in the user's place, also when
        // nobody could be asked.
        let verdict = if needs_approval && preset == Some(HookPermission::Allow) {
            Some(crate::hooks::PermissionVerdict {
                allow: true,
                message: None,
                updated_input: None,
                updated_permissions: Vec::new(),
                interrupt: false,
            })
        } else if needs_approval
            && let Some(hooks) = self.hooks_for(HookEvent::PermissionRequest, Some(&call.name))
        {
            let arguments = serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
            hooks
                .run(
                    HookEvent::PermissionRequest,
                    Some(&call.name),
                    serde_json::json!({
                        "tool_name": call.name,
                        "tool_input": arguments,
                        // One suggestion: allow this tool for the session.
                        "permission_suggestions": [{
                            "type": "addRules",
                            "rules": [{"toolName": call.name}],
                            "behavior": "allow",
                            "destination": "session",
                        }],
                    }),
                )
                .await
                .permission
        } else {
            None
        };
        let mut reason = decision.reason.clone();
        let mut interrupt = false;
        let (label, denial) = if let Some(verdict) = verdict {
            if verdict.allow {
                *updated = verdict.updated_input;
                if !verdict.updated_permissions.is_empty() {
                    let home = crate::permission_updates::user_home();
                    let notes = crate::permission_updates::apply(
                        &verdict.updated_permissions,
                        &crate::permission_updates::Targets {
                            mode: self.mode.as_deref(),
                            dirs: self.session_dirs.as_deref(),
                            workspace: self.dispatcher.workspace().root(),
                            home: home.as_deref(),
                        },
                    );
                    reason = format!("{reason}; hook permission updates: {}", notes.join("; "));
                }
                ("approved", None)
            } else {
                interrupt = verdict.interrupt;
                (
                    "denied",
                    Some(format!(
                        "denied by a PermissionRequest hook: {}.\nRemedy: do not retry it; choose another approach.",
                        verdict.message.as_deref().unwrap_or(&decision.reason)
                    )),
                )
            }
        } else if needs_approval {
            match &self.approver {
                Some(approver) => {
                    // Notification hooks run without holding up the question.
                    if let Some(hooks) = self
                        .hooks
                        .clone()
                        .filter(|hooks| hooks.has(HookEvent::Notification, None))
                    {
                        let input = serde_json::json!({
                            "message": format!("ramharness needs your permission to use {}", call.name),
                            "tool_name": call.name,
                        });
                        tokio::spawn(async move {
                            hooks.run(HookEvent::Notification, None, input).await;
                        });
                    }
                    let approved = tokio::select! {
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        approved = approver.ask(&call.name, &request.summary(), &decision.reason, &request.arguments) => approved,
                    };
                    if approved {
                        for external in &self.external {
                            if external.handles(&call.name) {
                                external.approved(&call.name, &request.arguments);
                            }
                        }
                        ("approved", None)
                    } else {
                        (
                            "denied",
                            Some(format!(
                                "denied: the user did not approve this call ({}).\nRemedy: do not retry it; say what you wanted to do and ask the user, or choose another approach.",
                                decision.reason
                            )),
                        )
                    }
                }
                None => (
                    "denied",
                    Some(format!(
                        "denied: this call needs approval ({}) and nobody can approve in this session.\nRemedy: do the task without it, or tell the user it needs a broader --permission-mode.",
                        decision.reason
                    )),
                ),
            }
        } else {
            (
                "deny",
                Some(format!(
                    "denied by the permission policy: {}.\nRemedy: choose another approach; the policy will refuse this call again.",
                    decision.reason
                )),
            )
        };
        let denial = match denial {
            Some(text) => Some(self.permission_denied(call, &decision.reason, text).await),
            None => None,
        };
        emit(
            events,
            cancel,
            TurnEvent::PolicyDecided {
                call_id: call.id.clone(),
                tool: call.name.clone(),
                decision: label.to_string(),
                reason,
            },
        )
        .await?;
        if interrupt {
            // `interrupt: true`: the hook stops the turn, as Esc would.
            cancel.cancel();
        }
        Ok(denial)
    }

    /// Runs `TaskCreated` and `TaskCompleted` hooks for what a `todo_write`
    /// call adds and completes. A block refuses the whole list: the
    /// returned text is the call's result, and the earlier list stands.
    async fn task_hooks(&self, messages: &[ChatMessage], call: &ModelToolCall) -> Option<String> {
        let created_hooks = self.hooks_for(HookEvent::TaskCreated, None);
        let completed_hooks = self.hooks_for(HookEvent::TaskCompleted, None);
        if created_hooks.is_none() && completed_hooks.is_none() {
            return None;
        }
        let crate::todo::Changes { created, completed } =
            crate::todo::changes(messages, &call.id, &call.arguments)?;
        for (event, hooks, tasks) in [
            (HookEvent::TaskCreated, created_hooks, created),
            (HookEvent::TaskCompleted, completed_hooks, completed),
        ] {
            let Some(hooks) = hooks else { continue };
            for (number, subject) in tasks {
                let outcome = hooks
                    .run(
                        event,
                        None,
                        serde_json::json!({
                            "task_id": number.to_string(),
                            "task_subject": subject,
                        }),
                    )
                    .await;
                if let Some(reason) = outcome.blocked {
                    return Some(format!(
                        "{}{} hook: {reason}\nThe list was not saved; the earlier list stands. Remedy: do what the hook asks, then send the list again.",
                        crate::todo::BLOCKED_PREFIX,
                        event.name().trim_start_matches("Task"),
                    ));
                }
            }
        }
        None
    }

    /// Runs `PermissionDenied` hooks on a denial and returns its text as the
    /// model will read it: their context added, and with `retry` the
    /// "do not retry" remedy replaced.
    async fn permission_denied(&self, call: &ModelToolCall, reason: &str, text: String) -> String {
        let Some(hooks) = self.hooks_for(HookEvent::PermissionDenied, Some(&call.name)) else {
            return text;
        };
        let arguments = serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
        let outcome = hooks
            .run(
                HookEvent::PermissionDenied,
                Some(&call.name),
                serde_json::json!({
                    "tool_name": call.name,
                    "tool_input": arguments,
                    "tool_use_id": call.id,
                    "reason": reason,
                }),
            )
            .await;
        let mut text = if outcome.retry {
            let head = text.split("\nRemedy:").next().unwrap_or(&text).to_string();
            format!("{head}\nA PermissionDenied hook says you may retry this call.")
        } else {
            text
        };
        for context in outcome.context {
            text.push_str(&format!("\n[PermissionDenied hook] {context}"));
        }
        text
    }

    /// The text of a denial the policy makes outright (no approval could
    /// change it), for input a hook rewrote after approving.
    fn hard_denial(&self, request: &PolicyRequest) -> Option<String> {
        let decision = self.policy.as_ref()?.evaluate(request);
        (!decision.is_allowed() && !decision.requires_approval()).then(|| {
            format!(
                "denied by the permission policy: {}.\nRemedy: choose another approach; the policy will refuse this call again.",
                decision.reason
            )
        })
    }

    /// Stores the workspace's files while the model still looks around, so
    /// the snapshot before the first change does not keep it waiting.
    fn warm_checkpoint(&self) {
        if let Some(store) = self.checkpoints.clone() {
            // A failure shows when the snapshot itself is taken.
            tokio::task::spawn_blocking(move || store.warm());
        }
    }

    /// Snapshots the workspace once per turn, before its first change. A
    /// failed snapshot is reported and does not stop the turn.
    async fn checkpoint(
        &self,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        guards.checkpointed = true;
        let Some(store) = self.checkpoints.clone() else {
            return Ok(());
        };
        match tokio::task::spawn_blocking(move || {
            store.create_listed("before the turn's first change")
        })
        .await
        {
            Ok(Ok((checkpoint, manifest))) => {
                guards.before = crate::lost::Before::new(&manifest);
                emit(
                    events,
                    cancel,
                    TurnEvent::CheckpointCreated {
                        checkpoint_id: checkpoint.id.get(),
                        commit: checkpoint.commit,
                        files: checkpoint.files,
                        bytes: checkpoint.bytes,
                    },
                )
                .await
            }
            Ok(Err(err)) => {
                ram_events::notice!("checkpoint failed, continuing without one: {err}");
                Ok(())
            }
            Err(err) => {
                ram_events::notice!("checkpoint task failed: {err}");
                Ok(())
            }
        }
    }

    /// The files `command` took along, and where their copies are.
    async fn lost(&self, guards: &mut TurnGuards, command: &str) -> String {
        let (Some(store), Some(mut before)) = (self.checkpoints.clone(), guards.before.take())
        else {
            return String::new();
        };
        let dispatcher = self.dispatcher.clone();
        let command = command.to_string();
        let looked = tokio::task::spawn_blocking(move || {
            let mut lost = before.lost(dispatcher.workspace().root(), &command);
            let gone: Vec<_> = lost.iter().filter(|one| !one.emptied).collect();
            if !gone.is_empty() {
                let files: Vec<_> = gone.iter().map(|one| &one.file).collect();
                let mut moved = store.moved(&files).unwrap_or_default().into_iter();
                lost.retain(|one| one.emptied || !moved.next().unwrap_or(false));
            }
            let note = crate::lost::note(&lost, |file| {
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                let path = dispatcher.new_kept_path(name)?;
                store.copy_out(file, &path).ok()?;
                Some(path.display().to_string())
            });
            (before, note)
        });
        let Ok((before, note)) = looked.await else {
            return String::new();
        };
        guards.before = Some(before);
        note
    }

    /// The tools the next call offers. `job_output` and `job_stop` cost
    /// every call about 185 tokens and do nothing before the session's first
    /// background job.
    fn offered(
        &self,
        deferral: &crate::deferred::Deferral,
        tools: &[crate::model::ToolSchema],
        loaded: &BTreeSet<String>,
    ) -> Vec<crate::model::ToolSchema> {
        let mut offered = deferral.offered(tools, loaded);
        offered.retain(|tool| !self.jobs.is_empty() || !crate::jobs::is_job_tool(&tool.name));
        offered
    }

    /// Summarizes older context (see [`crate::compact`]). Returns false when
    /// there was nothing to summarize.
    #[allow(clippy::too_many_arguments)]
    async fn compact(
        &self,
        messages: &mut Vec<ChatMessage>,
        trigger: Trigger<'_>,
        input_tokens: u64,
        warm: Option<LastCall<'_>>,
        total: &mut TokenUsage,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<bool, CoreError> {
        let keep = match trigger {
            Trigger::Leftovers(steps) => steps,
            _ => self.profile.keep_steps_on_compact,
        };
        let Some(plan) = compact::plan(messages, keep) else {
            return Ok(false);
        };
        // PreCompact hooks are told and cannot stop it: the context is full,
        // or the user asked.
        let (kind, focus) = match trigger {
            Trigger::Manual(focus) => ("manual", focus),
            Trigger::Threshold | Trigger::Overflow | Trigger::Leftovers(_) => ("auto", None),
        };
        if let Some(hooks) = self.hooks_for(HookEvent::PreCompact, Some(kind)) {
            hooks
                .run(
                    HookEvent::PreCompact,
                    Some(kind),
                    serde_json::json!({
                        "trigger": kind,
                        "reason": trigger.name(),
                        "custom_instructions": focus.unwrap_or_default(),
                    }),
                )
                .await;
        }
        // About half the window, at roughly four bytes a token.
        let budget = usize::try_from(self.window())
            .unwrap_or(usize::MAX / 4)
            .saturating_mul(2);
        let input = compact::render(messages, &plan, budget);
        let system = match focus {
            Some(focus) => format!(
                "{}\n\nThe user asked the summary to focus on: {focus}",
                compact::SUMMARY_PROMPT
            ),
            None => compact::SUMMARY_PROMPT.to_string(),
        };
        let mut usage = TokenUsage::default();
        let mut summary = String::new();
        // Asked at the end of the conversation itself, the summary is written
        // from all of it, and the provider reads it from its cache.
        let here = warm.filter(|_| self.summarizer.is_none()).map(|last| {
            let mut asked = self.sendable(messages);
            asked.push(ChatMessage::user(compact::ask_here()));
            let request = ModelRequest {
                messages: asked,
                tools: last.tools,
                sampling: self.sampling.get(),
            };
            (last.client, request)
        });
        // One more try when the model carries on with the conversation or
        // says nothing; then a plain list of what was done.
        let apart = || {
            let client: &dyn ModelClient =
                self.summarizer.as_ref().unwrap_or(&self.client).as_ref();
            let request = ModelRequest {
                messages: vec![
                    ChatMessage::system(system.clone()),
                    ChatMessage::user(input.clone()),
                ],
                tools: Vec::new(),
                sampling: Default::default(),
            };
            (client, request)
        };
        let tries = [Some(here.unwrap_or_else(&apart)), None];
        for asked in tries {
            let (client, request) = asked.unwrap_or_else(&apart);
            // The summarizing call streams into a sink: it is not a reply to
            // the user.
            let (sink, mut drain) = tokio::sync::mpsc::channel(64);
            let drainer = tokio::spawn(async move { while drain.recv().await.is_some() {} });
            let reply = client
                .complete(
                    request,
                    StreamTarget {
                        events: sink,
                        item_id: "summary".to_string(),
                    },
                    cancel.clone(),
                )
                .await;
            drainer.abort();
            let reply = reply?;
            usage.add(reply.usage);
            let whole = !matches!(
                reply.finish_reason.as_deref(),
                Some("length" | "max_tokens" | "repetition" | crate::openai::BROKEN_OFF)
            );
            if whole && reply.tool_calls.is_empty() && compact::is_summary(&reply.text) {
                summary = reply.text.trim().to_string();
                break;
            }
        }
        total.add(usage);
        if summary.is_empty() {
            summary = compact::plain_summary(messages, &plan);
        }
        let mut summary = compact::with_said(messages, &plan, &summary);
        if let Some(files) = compact::files(messages, &plan, self.dispatcher.workspace().root()) {
            summary.push_str("\n\n");
            summary.push_str(&files);
        }
        // The todo list lives in tool-call arguments the summary replaces;
        // carry it in the logged summary so replay rebuilds the same text.
        // A list in the kept steps is still visible and is not repeated.
        if !crate::todo::called_in(&messages[plan.keep_at..])
            && let Some(todos) = crate::todo::current(messages)
        {
            summary.push_str("\n\n");
            summary.push_str(&todos);
        }
        let running = self.jobs.running();
        if !running.is_empty() {
            summary.push_str(&format!(
                "\n\nStill running in the background: {}. Read them with job_output; do not start them again.",
                running.join(", ")
            ));
        }
        emit(
            events,
            cancel,
            TurnEvent::ContextReduced(ContextChange::Summarized {
                summary: summary.clone(),
                keep_from_call: plan.keep_from_call.clone(),
                trigger: trigger.name().to_string(),
                input_tokens,
                window_tokens: self.window(),
                usage,
            }),
        )
        .await?;
        compact::apply(messages, &plan, &summary);
        if let Some(hooks) = self.hooks_for(HookEvent::PostCompact, Some(kind)) {
            hooks
                .run(
                    HookEvent::PostCompact,
                    Some(kind),
                    serde_json::json!({ "trigger": kind, "compact_summary": summary }),
                )
                .await;
        }
        Ok(true)
    }

    /// Whether a tool from outside the dispatcher is offered under `name`.
    fn has_external(&self, name: &str) -> bool {
        self.profile.offers(name) && self.external.iter().any(|external| external.handles(name))
    }

    /// Runs a `job_input` call. What is typed may be a command, so it goes
    /// through the policy as one.
    async fn type_into_job(
        &self,
        call: &ModelToolCall,
        arguments: &Value,
        preset: Option<HookPermission>,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(ToolStatus, String), CoreError> {
        let text = |key: &str| arguments.get(key).and_then(Value::as_str);
        let (Some(id), Some(typed)) = (text("id"), text("text")) else {
            let error = "invalid_arguments: `id` and `text` are required.";
            return Ok((ToolStatus::Failed, error.to_string()));
        };
        if let Some(tool) = self.jobs.tool(id) {
            let command = match typed.trim() {
                "" => "(Enter)",
                typed => typed,
            };
            let as_command = serde_json::json!({ "command": command });
            let plan = ToolCall::new(call.id.clone(), tool, as_command.clone());
            let plan = match self.dispatcher.prepare(&plan) {
                Ok(plan) => plan,
                Err(failure) => return Ok((ToolStatus::Failed, failure.render())),
            };
            if self.profile.plan_mode && !only_reads(&plan) {
                return Ok((ToolStatus::Denied, PLAN_MODE_DENIAL.to_string()));
            }
            let request = PolicyRequest::from_plan(&plan, as_command);
            // Input is typed as the model wrote it: a hook may refuse it, not
            // change it.
            if let Some(denial) = self
                .check_policy(call, request, preset, &mut None, events, cancel)
                .await?
            {
                return Ok((ToolStatus::Denied, denial));
            }
        }
        self.log_start(call, arguments.clone(), events, cancel)
            .await?;
        let close = arguments.get("close").and_then(Value::as_bool) == Some(true);
        let answer = self.jobs.input(id, &format!("{typed}\n"), close).await;
        Ok(match answer {
            Ok(text) => (ToolStatus::Completed, text),
            Err(text) => (ToolStatus::Failed, text),
        })
    }

    /// The PreToolUse hooks' word on a call: what they decided, or why it does
    /// not run. They may change its arguments.
    async fn before_tool(
        &self,
        call: &ModelToolCall,
        arguments: &mut Value,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Result<Option<HookPermission>, String>, CoreError> {
        let Some(hooks) = self.hooks_for(HookEvent::PreToolUse, Some(&call.name)) else {
            return Ok(Ok(None));
        };
        let outcome = hooks
            .run(
                HookEvent::PreToolUse,
                Some(&call.name),
                serde_json::json!({
                    "tool_name": call.name,
                    "tool_input": arguments,
                    "tool_use_id": call.id,
                }),
            )
            .await;
        if let Some(reason) = outcome.blocked {
            emit(
                events,
                cancel,
                TurnEvent::PolicyDecided {
                    call_id: call.id.clone(),
                    tool: call.name.clone(),
                    decision: "deny".to_string(),
                    reason: format!("PreToolUse hook: {reason}"),
                },
            )
            .await?;
            return Ok(Err(format!(
                "denied: a PreToolUse hook blocked this call: {reason}\nRemedy: follow the hook's reason, or take another approach."
            )));
        }
        if let Some(updated) = outcome.updated_input {
            *arguments = updated;
        }
        Ok(Ok(outcome.decision))
    }

    /// Whether a call to `self.external[source]` may run: why not, or `None`.
    /// The files are stored first, for it can change anything.
    #[allow(clippy::too_many_arguments)]
    async fn allow_external(
        &self,
        call: &ModelToolCall,
        source: usize,
        arguments: &mut Value,
        preset: Option<HookPermission>,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, CoreError> {
        let external = &self.external[source];
        let Some(class) = external.policy_class(&call.name) else {
            return Ok(None);
        };
        if self.profile.plan_mode && class == ToolClass::Mcp {
            return Ok(Some("denied: plan mode does not call MCP tools, which may change things outside the workspace.\nRemedy: name the call in your plan instead.".to_string()));
        }
        let request = PolicyRequest::new(call.id.clone(), call.name.clone(), class)
            .with_free(external.is_free(&call.name, arguments))
            .with_arguments(external.seen_by_policy(&call.name, arguments));
        let mut updated = None;
        let denial = self
            .check_policy(call, request, preset, &mut updated, events, cancel)
            .await?;
        if denial.is_some() {
            return Ok(denial);
        }
        // A PermissionRequest hook's new input, checked again.
        if let Some(new_arguments) = updated {
            let request = PolicyRequest::new(call.id.clone(), call.name.clone(), class)
                .with_arguments(new_arguments.clone());
            if let Some(denial) = self.hard_denial(&request) {
                return Ok(Some(denial));
            }
            *arguments = new_arguments;
        }
        if !guards.checkpointed {
            self.checkpoint(guards, events, cancel).await?;
        }
        Ok(None)
    }

    /// Runs a program of the model's and answers the tool calls it makes.
    async fn run_program(
        &self,
        call: &ModelToolCall,
        arguments: &Value,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(ToolStatus, String), CoreError> {
        let Some(code) = crate::program::code(arguments) else {
            let error = "invalid_arguments: `code` is required.";
            return Ok((ToolStatus::Failed, error.to_string()));
        };
        self.log_start(call, arguments.clone(), events, cancel)
            .await?;
        let (asks, mut asked) = tokio::sync::mpsc::channel::<crate::program::Ask>(1);
        let stop = cancel.clone();
        let running = tokio::task::spawn_blocking(move || {
            crate::program::run(&code, asks, move || stop.is_cancelled())
        });
        let mut made: Vec<(String, u32)> = Vec::new();
        let mut count = 0;
        loop {
            let ask = tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                ask = asked.recv() => ask,
            };
            let Some(ask) = ask else { break };
            count += 1;
            match made.iter_mut().find(|(name, _)| *name == ask.name) {
                Some((_, times)) => *times += 1,
                None => made.push((ask.name.clone(), 1)),
            }
            let answer = if count > crate::program::MAX_CALLS {
                Err(format!(
                    "a program may make {} calls",
                    crate::program::MAX_CALLS
                ))
            } else {
                let inner = ModelToolCall {
                    id: format!("{}-{count}", call.id),
                    name: ask.name,
                    arguments: ask.arguments,
                    extra: None,
                };
                self.call_from_program(&inner, guards, events, cancel)
                    .await?
            };
            let _ = ask.answer.send(answer);
        }
        let made: Vec<String> = made
            .iter()
            .map(|(name, times)| format!("{name} x{times}"))
            .collect();
        let made = match made.is_empty() {
            true => String::new(),
            false => format!("[called {}]\n", made.join(", ")),
        };
        Ok(match running.await {
            Ok(Ok(text)) => (ToolStatus::Completed, format!("{made}{text}")),
            Ok(Err(text)) => (ToolStatus::Failed, format!("{made}{text}")),
            Err(_) => (ToolStatus::Failed, "The program crashed.".to_string()),
        })
    }

    /// One MCP call a program makes, with the hooks, the policy and the
    /// approval of a direct one.
    async fn call_from_program(
        &self,
        call: &ModelToolCall,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Result<String, String>, CoreError> {
        let source = self
            .external
            .iter()
            .position(|external| external.handles(&call.name))
            .filter(|_| crate::deferred::is_mcp(&call.name) && self.profile.offers(&call.name));
        let Some(source) = source else {
            return Ok(Err(format!(
                "`{}` is not an MCP tool of this session",
                call.name
            )));
        };
        let mut arguments = serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
        let preset = match self
            .before_tool(call, &mut arguments, events, cancel)
            .await?
        {
            Ok(preset) => preset,
            Err(denial) => return Ok(Err(denial)),
        };
        if let Some(denial) = self
            .allow_external(call, source, &mut arguments, preset, guards, events, cancel)
            .await?
        {
            return Ok(Err(denial));
        }
        let external = &self.external[source];
        let limit = external.timeout(&call.name);
        let answer = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            answer = tokio::time::timeout(limit, external.call(&call.name, arguments.clone())) => answer,
        };
        let answer =
            answer.unwrap_or_else(|_| Err(format!("no answer within {} s", limit.as_secs())));
        let (event, key, text) = match &answer {
            Ok(text) => (HookEvent::PostToolUse, "tool_response", text),
            Err(text) => (HookEvent::PostToolUseFailure, "error", text),
        };
        if let Some(hooks) = self.hooks_for(event, Some(&call.name)) {
            let mut input = serde_json::json!({
                "tool_name": call.name,
                "tool_input": arguments,
                "tool_use_id": call.id,
            });
            input[key] = Value::String(text.clone());
            if let Some(reason) = hooks.run(event, Some(&call.name), input).await.blocked {
                return Ok(Err(format!("[{} hook] {reason}", event.name())));
            }
        }
        Ok(answer)
    }

    /// Prepares every call, records the runnable ones durably, runs them with
    /// the conflict-aware scheduler and returns `(call_id, model text)` in
    /// call order.
    async fn run_tools(
        &self,
        calls: &[ModelToolCall],
        internal: &[Option<String>],
        meter: Option<&str>,
        guards: &mut TurnGuards,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<ToolAnswers, CoreError> {
        let mut shown: Vec<(String, String)> = Vec::new();
        let mut outputs: Vec<Option<(ToolStatus, String)>> = vec![None; calls.len()];
        let mut plans = Vec::new();
        let mut plan_slots = Vec::new();
        let mut external_calls: Vec<(usize, usize, String, Value)> = Vec::new();

        for (index, call) in calls.iter().enumerate() {
            if let Some(Some(text)) = internal.get(index) {
                outputs[index] = Some((ToolStatus::Completed, text.clone()));
                continue;
            }
            let arguments: Value = match serde_json::from_str(&call.arguments) {
                Ok(value) => value,
                Err(err) => {
                    let text = if err.is_eof() {
                        "invalid_arguments: the call broke off before its end, so nothing ran. It was longer than one reply may be.\nRemedy: do it in smaller parts: write the first part of a long file, then add the rest with edits.".to_string()
                    } else {
                        format!(
                            "invalid_arguments: the arguments are not valid JSON ({err}).\nRemedy: send one JSON object that matches the tool's schema."
                        )
                    };
                    outputs[index] = Some((ToolStatus::Failed, text));
                    continue;
                }
            };
            if ram_core::is_cut_input(&arguments) {
                let text = "invalid_arguments: this repeats an earlier call whose long text was left out to save context, so nothing ran.\nRemedy: read the file as it is now, or write the whole text again.".to_string();
                outputs[index] = Some((ToolStatus::Failed, text));
                continue;
            }
            let mut arguments = arguments;
            let preset = match self
                .before_tool(call, &mut arguments, events, cancel)
                .await?
            {
                Ok(decision) => decision,
                Err(denial) => {
                    outputs[index] = Some((ToolStatus::Denied, denial));
                    continue;
                }
            };
            let mut flag = |name: &str| {
                guards.background.contains(&call.name)
                    && arguments
                        .as_object_mut()
                        .and_then(|object| object.remove(name))
                        .and_then(|flag| flag.as_bool())
                        == Some(true)
            };
            // `monitor` runs in the background and streams its lines.
            let monitor = flag(crate::jobs::MONITOR_ARG);
            let interactive = flag(crate::jobs::INTERACTIVE_ARG);
            let background = flag(crate::jobs::BACKGROUND_ARG) || monitor || interactive;
            if background
                && arguments.get("timeout_ms").is_none()
                && self.profile.tools.iter().any(|tool| {
                    tool.name == call.name
                        && tool.parameters.pointer("/properties/timeout_ms").is_some()
                })
                && let Some(object) = arguments.as_object_mut()
            {
                // A job may use the longest timeout the tool allows.
                object.insert("timeout_ms".to_string(), Value::from(BACKGROUND_TIMEOUT_MS));
            }
            if let Some(source) = self
                .external
                .iter()
                .position(|external| external.handles(&call.name))
                .filter(|_| self.profile.offers(&call.name))
            {
                if let Some(denial) = self
                    .allow_external(call, source, &mut arguments, preset, guards, events, cancel)
                    .await?
                {
                    outputs[index] = Some((ToolStatus::Denied, denial));
                    continue;
                }
                self.log_start(call, arguments.clone(), events, cancel)
                    .await?;
                if background {
                    let external = self.external[source].clone();
                    let limit = external.timeout(&call.name);
                    let summary = job_summary(&arguments);
                    let future = external.call(&call.name, arguments);
                    let handle = tokio::spawn(tokio::time::timeout(limit, future));
                    let abort = handle.abort_handle();
                    let work = async move {
                        match handle.await {
                            Ok(Ok(Ok(text))) => (ToolStatus::Completed, text),
                            Ok(Ok(Err(text))) => (ToolStatus::Failed, text),
                            Ok(Err(_)) => (
                                ToolStatus::Failed,
                                format!("timed_out: no answer within {} s.", limit.as_secs()),
                            ),
                            Err(_) => (ToolStatus::Failed, "the job was stopped.".to_string()),
                        }
                    };
                    let id = self
                        .jobs
                        .start(&call.name, &summary, work, move || abort.abort());
                    outputs[index] = Some((ToolStatus::Completed, job_started(&id)));
                    continue;
                }
                external_calls.push((index, source, call.name.clone(), arguments));
                continue;
            }
            if call.name == crate::program::PROGRAM_TOOL && guards.programs {
                let answer = self
                    .run_program(call, &arguments, guards, events, cancel)
                    .await?;
                outputs[index] = Some(answer);
                continue;
            }
            if call.name == crate::jobs::JOB_INPUT_TOOL && self.profile.allows(&call.name) {
                let answer = self
                    .type_into_job(call, &arguments, preset, events, cancel)
                    .await?;
                outputs[index] = Some(answer);
                continue;
            }
            if !self.profile.allows(&call.name) {
                let known: Vec<&str> = self
                    .profile
                    .tools
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect();
                let text = format!(
                    "unknown_tool: `{}` is not available in this session.\nRemedy: use one of: {}. To end, reply without a tool call.",
                    call.name,
                    known.join(", ")
                );
                outputs[index] = Some((ToolStatus::Failed, text));
                continue;
            }
            match self.dispatcher.prepare(&ToolCall::new(
                call.id.clone(),
                call.name.clone(),
                arguments.clone(),
            )) {
                Ok(plan) => {
                    if self.profile.plan_mode && !only_reads(&plan) {
                        outputs[index] = Some((ToolStatus::Denied, PLAN_MODE_DENIAL.to_string()));
                        continue;
                    }
                    let mut updated = None;
                    if let Some(denial) = self
                        .check_policy(
                            call,
                            PolicyRequest::from_plan(&plan, arguments.clone()),
                            preset,
                            &mut updated,
                            events,
                            cancel,
                        )
                        .await?
                    {
                        outputs[index] = Some((ToolStatus::Denied, denial));
                        continue;
                    }
                    // A PermissionRequest hook's new input: prepared and
                    // checked again; the hook's approval stands, a hard
                    // denial still wins.
                    let mut plan = plan;
                    if let Some(new_arguments) = updated {
                        match self.dispatcher.prepare(&ToolCall::new(
                            call.id.clone(),
                            call.name.clone(),
                            new_arguments.clone(),
                        )) {
                            Ok(new_plan) => {
                                if self.profile.plan_mode && !only_reads(&new_plan) {
                                    outputs[index] =
                                        Some((ToolStatus::Denied, PLAN_MODE_DENIAL.to_string()));
                                    continue;
                                }
                                let request =
                                    PolicyRequest::from_plan(&new_plan, new_arguments.clone());
                                if let Some(denial) = self.hard_denial(&request) {
                                    outputs[index] = Some((ToolStatus::Denied, denial));
                                    continue;
                                }
                                plan = new_plan;
                                arguments = new_arguments;
                            }
                            Err(failure) => {
                                outputs[index] = Some((
                                    ToolStatus::Failed,
                                    format!(
                                        "the PermissionRequest hook's updatedInput is not valid: {}",
                                        failure.message
                                    ),
                                ));
                                continue;
                            }
                        }
                    }
                    if !guards.checkpointed
                        && matches!(plan.class, ToolClass::Write | ToolClass::Exec)
                    {
                        self.checkpoint(guards, events, cancel).await?;
                    }
                    if background {
                        let mut plan = plan;
                        if let ToolAction::Shell(request) = &mut plan.action {
                            // The longest timeout a call may ask for is not the end of a job:
                            // it cut installs, builds and trainings off in the middle.
                            if !stays(request)
                                && request.timeout.as_millis() >= u128::from(BACKGROUND_TIMEOUT_MS)
                            {
                                request.timeout = JOB_LIMIT;
                            }
                        }
                        let summary = job_summary(&arguments);
                        self.log_start(call, arguments, events, cancel).await?;
                        let dispatcher = self.dispatcher.clone();
                        let options = self.schedule;
                        // The tap lets job_output show a streaming backend's
                        // output before the command ends.
                        let mut token = CancelToken::with_output_tap();
                        if interactive {
                            token = token.with_input();
                        }
                        let input = token.clone();
                        let stop = token.clone();
                        let left = token.clone();
                        let tap = token.clone();
                        let stream = token.clone();
                        let work = async move {
                            let run = tokio::task::spawn_blocking(move || {
                                scheduler::run(dispatcher.as_ref(), vec![plan], options, &token)
                            })
                            .await;
                            match run
                                .ok()
                                .and_then(|outcome| outcome.results.into_iter().next())
                            {
                                Some(result) => (status_of(&result), result.output),
                                None => (ToolStatus::Failed, "the job did not run.".to_string()),
                            }
                        };
                        let id = self.jobs.start_with_peek(
                            &call.name,
                            &summary,
                            work,
                            move || stop.cancel(),
                            Some(Box::new(move || printed_so_far(&tap))),
                        );
                        if self.dispatcher.is_open() {
                            self.jobs.may_stay(&id, left);
                        }
                        let mut started = job_started(&id);
                        if monitor {
                            self.jobs
                                .watch(&id, Box::new(move |since| stream.tapped_since(since)));
                            started
                                .push_str(" Monitoring: its new lines reach you before each step.");
                        }
                        if interactive {
                            self.jobs.open_input(&id, input.clone());
                            started = format!(
                                "Started with its input open; answer it with job_input. {}",
                                self.jobs.printed(&id, &input, 0).await
                            );
                        }
                        outputs[index] = Some((ToolStatus::Completed, started));
                        continue;
                    }
                    self.log_start(call, arguments, events, cancel).await?;
                    plans.push(plan);
                    plan_slots.push(index);
                }
                Err(failure) => {
                    let status = if failure.code == ToolErrorCode::Denied {
                        ToolStatus::Denied
                    } else {
                        ToolStatus::Failed
                    };
                    outputs[index] = Some((status, failure.render()));
                }
            }
        }

        if plans.iter().any(|plan| plan.class == ToolClass::Exec)
            && let Some(mut known) = guards.before.take()
        {
            let root = self.dispatcher.workspace().root().to_path_buf();
            let settled = tokio::task::spawn_blocking(move || {
                known.settle(&root);
                known
            });
            guards.before = settled.await.ok();
        }
        let before = std::time::SystemTime::now();
        if !plans.is_empty() {
            // A command alone in its step that takes longer than it may is
            // not lost: it goes on in the background.
            let mut allowed = None;
            // Set when the script sends something to the background: once the
            // script is done, the call is, and what it started goes on.
            let mut leaves = None;
            if let [plan] = plans.as_mut_slice()
                && guards.background.contains(&plan.tool)
                && let ToolAction::Shell(request) = &mut plan.action
            {
                allowed = Some(request.timeout);
                request.timeout = JOB_LIMIT;
                if stays(request) {
                    leaves = Some(request.clone());
                }
            }
            let sandbox_cancel = match allowed {
                Some(_) => CancelToken::with_output_tap(),
                None => CancelToken::new(),
            };
            let token = sandbox_cancel.clone();
            let watcher = {
                let token = sandbox_cancel.clone();
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    cancel.cancelled().await;
                    token.cancel();
                })
            };
            let dispatcher = self.dispatcher.clone();
            let options = self.schedule;
            let mut run = tokio::task::spawn_blocking(move || {
                scheduler::run(dispatcher.as_ref(), plans, options, &sandbox_cancel)
            });
            let mut early = None;
            let outcome = match allowed {
                None => Some((&mut run).await),
                Some(allowed) => {
                    let started = std::time::Instant::now();
                    tokio::select! {
                        outcome = &mut run => Some(outcome),
                        () = tokio::time::sleep(allowed) => None,
                        ended = script_end(&self.dispatcher, leaves.as_ref(), &token, started) => {
                            early = Some(ended);
                            None
                        }
                    }
                }
            };
            watcher.abort();
            match outcome {
                Some(outcome) => {
                    let outcome = outcome.map_err(|err| {
                        CoreError::Provider(format!("tool batch panicked: {err}"))
                    })?;
                    for (slot, result) in plan_slots.into_iter().zip(outcome.results) {
                        outputs[slot] = Some((status_of(&result), result.output));
                    }
                }
                None => {
                    let slot = plan_slots[0];
                    let call = &calls[slot];
                    let arguments =
                        serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
                    let work = async move {
                        let result = run.await.ok();
                        match result.and_then(|outcome| outcome.results.into_iter().next()) {
                            Some(result) => (status_of(&result), result.output),
                            None => (ToolStatus::Failed, "the job did not run.".to_string()),
                        }
                    };
                    let (stop, left, tap) = (token.clone(), token.clone(), token);
                    let id = self.jobs.start_with_peek(
                        &call.name,
                        &job_summary(&arguments),
                        work,
                        move || stop.cancel(),
                        Some(Box::new(move || printed_so_far(&tap))),
                    );
                    if self.dispatcher.is_open() {
                        self.jobs.may_stay(&id, left);
                    }
                    if let Some((mut text, succeeded)) = early {
                        text.push_str(&format!(
                            " It is {id}: read it with job_output, stop it with job_stop."
                        ));
                        let status = match succeeded {
                            true => ToolStatus::Completed,
                            false => ToolStatus::Failed,
                        };
                        outputs[slot] = Some((status, text));
                    } else {
                        let so_far = self.jobs.output(Some(&id), std::time::Duration::ZERO).await;
                        let text = format!(
                            "Not finished after {} s, so it goes on in the background as {id} until it ends or you stop it. Do not start it again.\n{so_far}",
                            allowed.unwrap_or_default().as_secs(),
                        );
                        outputs[slot] = Some((ToolStatus::Completed, text));
                    }
                }
            }
        }

        if !external_calls.is_empty() {
            let mut running = tokio::task::JoinSet::new();
            for (slot, source, name, arguments) in external_calls {
                let external = &self.external[source];
                let limit = external.timeout(&name);
                let future = external.call_with_images(&name, arguments);
                running.spawn(async move {
                    let result = tokio::time::timeout(limit, future).await;
                    (slot, result.map_err(|_| limit))
                });
            }
            loop {
                let next = tokio::select! {
                    _ = cancel.cancelled() => {
                        running.abort_all();
                        return Err(CoreError::Cancelled);
                    }
                    next = running.join_next() => next,
                };
                let Some(joined) = next else { break };
                let Ok((slot, result)) = joined else { continue };
                outputs[slot] = Some(match result {
                    Ok(Ok(mut answer)) => {
                        let count = answer.images.len();
                        if count > 0 && !self.profile.sees_images {
                            answer.text.push_str(&format!(
                                "\n[{count} picture(s) left out: this model does not take images]"
                            ));
                        } else if count > 0 {
                            answer
                                .text
                                .push_str(&format!("\n[{count} picture(s) follow]"));
                            let name = &calls[slot].name;
                            shown.extend(answer.images.into_iter().map(|url| (name.clone(), url)));
                        }
                        (ToolStatus::Completed, answer.text)
                    }
                    Ok(Err(text)) => (ToolStatus::Failed, text),
                    Err(limit) => (
                        ToolStatus::Failed,
                        format!(
                            "timed_out: the tool did not answer within {} s.\nRemedy: try a smaller request or another approach.",
                            limit.as_secs()
                        ),
                    ),
                });
            }
        }

        // Results are logged in call order, after the batch, with the meter
        // on the last one: the log then holds exactly what the model reads.
        let count = calls.len();
        let mut results = Vec::with_capacity(count);
        for (index, (call, output)) in calls.iter().zip(outputs).enumerate() {
            let (status, text) = output.unwrap_or((ToolStatus::Failed, String::new()));
            // PostToolUse after a completed call, PostToolUseFailure after a
            // failed one (not a denial): a block reason or added context
            // becomes a note on the result.
            let post_event = match status {
                ToolStatus::Completed => Some(HookEvent::PostToolUse),
                ToolStatus::Failed => Some(HookEvent::PostToolUseFailure),
                _ => None,
            };
            let mut notes = Vec::new();
            if let Some(event) = post_event
                && let Some(hooks) = self.hooks_for(event, Some(&call.name))
            {
                let arguments =
                    serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
                let mut input = serde_json::json!({
                    "tool_name": call.name,
                    "tool_input": arguments,
                    "tool_use_id": call.id,
                });
                input[if event == HookEvent::PostToolUse {
                    "tool_response"
                } else {
                    "error"
                }] = Value::String(text.clone());
                let outcome = hooks.run(event, Some(&call.name), input).await;
                notes.extend(outcome.blocked);
                notes.extend(outcome.context);
                for note in &mut notes {
                    *note = format!("[{} hook] {note}", event.name());
                }
            }
            let (mut text, _) =
                ram_tools::reduce::cap_keeping(&text, self.profile.max_output_bytes(), |whole| {
                    // What a file tool shows is in its file already.
                    let file = matches!(call.name.as_str(), "read" | "grep" | "glob" | "list_dir");
                    (!file)
                        .then(|| self.dispatcher.keep_output(whole))
                        .flatten()
                });
            for note in notes {
                text.push_str("\n\n");
                text.push_str(&note);
            }
            if status == ToolStatus::Completed {
                let arguments =
                    serde_json::from_str::<Value>(&call.arguments).unwrap_or(Value::Null);
                let files = edited_files(&call.name, &arguments);
                if text.starts_with("created ") {
                    let new = files.iter().filter(|file| !guards.changed.contains(*file));
                    guards.created.extend(new.cloned());
                }
                if let Some(before) = &mut guards.before {
                    for file in &files {
                        before.edited(self.dispatcher.workspace().root(), file);
                    }
                }
                guards.changed.extend(files.iter().cloned());
                guards.tests.edited();
                if let Some(page) = files.iter().find(|file| crate::page::is_page(file))
                    && let Ok(page) = self.dispatcher.workspace().resolve_existing(page)
                    && let Some(look) = self.page(&page).await
                {
                    text.truncate(text.trim_end().len());
                    text.push_str("\n\n");
                    text.push_str(&look.words());
                }
                if call.name == "write"
                    && let Some(file) = files.first()
                    && prose(file)
                    && let Some(content) = arguments["content"].as_str()
                {
                    // Again after a second try that is no better.
                    let asked = guards.figures.entry(file.clone()).or_default();
                    let figures = (*asked < 2)
                        .then(|| crate::figures::note(content, &guards.seen))
                        .flatten();
                    *asked += u8::from(figures.is_some());
                    let claims = guards
                        .claims
                        .insert(file.clone())
                        .then(|| crate::claims::note(content))
                        .flatten();
                    for note in [figures, claims].into_iter().flatten() {
                        text.truncate(text.trim_end().len());
                        text.push_str("\n\n");
                        text.push_str(&note);
                    }
                }
                if !files.is_empty()
                    && let Some(feedback) = &self.edit_feedback
                    && let Some(found) = feedback.after_edit(files).await
                {
                    text.truncate(text.trim_end().len());
                    text.push_str("\n\n");
                    text.push_str(&found);
                }
            }
            if matches!(status, ToolStatus::Completed | ToolStatus::Failed)
                && let Some(command) = shell_command(&call.name, &call.arguments)
            {
                let made = self.made(before).await;
                if !made.is_empty() {
                    text.truncate(text.trim_end().len());
                    text.push_str("\n\n");
                    text.push_str(&made);
                }
                let lost = self.lost(guards, &command).await;
                if !lost.is_empty() {
                    text.truncate(text.trim_end().len());
                    text.push_str("\n\n");
                    text.push_str(&lost);
                }
                let failed = status == ToolStatus::Failed;
                let error = if failed {
                    let root = self.dispatcher.workspace().root();
                    crate::guard::own_package(&text, root)
                        .or_else(|| guards.repeats.observe_error(&text))
                } else {
                    None
                };
                if let Some(note) = guards.tests.observe(&command, &text, failed, || {
                    crate::project_tests::line(self.dispatcher.workspace().root())
                }) {
                    text.push_str(&note);
                } else if !guards.changed.is_empty()
                    && self.dispatcher.workspace().root().join(".git").exists()
                    && let Some(note) = guards.tests.older_failures(&text)
                {
                    text.push_str(note);
                } else if !failed
                    && guards
                        .changed
                        .iter()
                        .any(|file| !guards.created.contains(file))
                    && let Some(note) = guards.tests.passed(&command, &text)
                {
                    text.push_str(note);
                }
                if let Some(note) = error {
                    text.push_str(&note);
                }
            }
            if status != ToolStatus::Completed {
                guards.failures += 1;
            } else if let Some(pointer) =
                guards
                    .repeats
                    .observe_result(&call.name, &call.arguments, &call.id, &text)
            {
                text = pointer;
            }
            // Denials add up over the turn whatever the arguments: a model
            // told "no" retries the same action in new words.
            let note = if status == ToolStatus::Denied {
                guards.repeats.observe_denial(&call.name)
            } else {
                guards
                    .repeats
                    .observe(&call.name, &call.arguments, status != ToolStatus::Completed)
            };
            if let Some(note) = note {
                text.push_str(&note);
            }
            if index + 1 == count {
                if let Some(hooks) = self.hooks_for(HookEvent::PostToolBatch, None) {
                    let mut batch: Vec<Value> = results
                        .iter()
                        .zip(calls.iter())
                        .map(
                            |((_, response), call): (&(String, String), &ModelToolCall)| {
                                serde_json::json!({
                                    "tool_name": call.name,
                                    "tool_input": serde_json::from_str::<Value>(&call.arguments)
                                        .unwrap_or(Value::Null),
                                    "tool_use_id": call.id,
                                    "tool_response": response,
                                })
                            },
                        )
                        .collect();
                    batch.push(serde_json::json!({
                        "tool_name": call.name,
                        "tool_input": serde_json::from_str::<Value>(&call.arguments)
                            .unwrap_or(Value::Null),
                        "tool_use_id": call.id,
                        "tool_response": text,
                    }));
                    let outcome = hooks
                        .run(
                            HookEvent::PostToolBatch,
                            None,
                            serde_json::json!({ "tool_calls": batch }),
                        )
                        .await;
                    for note in outcome.blocked.into_iter().chain(outcome.context) {
                        text.push_str("\n\n[PostToolBatch hook] ");
                        text.push_str(&note);
                    }
                }
                for ending in self.jobs.take_endings() {
                    text.push_str("\n[jobs] ");
                    text.push_str(&ending);
                }
                if let Some(meter) = meter {
                    text.push_str(meter);
                }
            }
            finish(events, cancel, call, status, &text).await?;
            results.push((call.id.clone(), text));
        }
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        Ok((results, shown))
    }
}

/// `model.call`'s `settings`: what the provider accepted, and in `ignored`
/// what it refused. `None` when nothing was asked for.
fn settings_json(
    asked: &crate::sampling::Sampling,
    applied: &crate::sampling::Sampling,
) -> Option<serde_json::Value> {
    if asked.is_default() {
        return None;
    }
    let mut settings = applied.json();
    let ignored: Vec<String> = asked
        .json()
        .keys()
        .filter(|key| !settings.contains_key(*key))
        .cloned()
        .collect();
    if !ignored.is_empty() {
        settings.insert("ignored".to_string(), serde_json::json!(ignored));
    }
    Some(serde_json::Value::Object(settings))
}

impl TurnProvider for AgentLoop {
    fn name(&self) -> &str {
        self.client.name()
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let mut this = self.clone();
        if let Some(client) = self.model_switch.as_ref().and_then(|s| s.client()) {
            // The new model may take images where the first did not, or the
            // other way round.
            let sees = self.vision_always
                || (self.model_switch.as_ref())
                    .and_then(|switch| switch.vision())
                    .unwrap_or_else(|| crate::image::sees_images(client.model()));
            if sees != this.profile.sees_images {
                this.profile = this.profile.with_vision(sees);
            }
            if let Some(window) = self.model_switch.as_ref().and_then(|s| s.window()) {
                let window = window.min(this.profile.context_window);
                this.profile = this.profile.with_context_window(window);
            }
            this.client = client;
        }
        let mut started = None;
        if let Some(switch) = &self.mode {
            let (mode, policy, note) = switch.begin_turn();
            started = Some(mode);
            this.unplanned = mode.plan.then(|| Box::new(this.profile.clone()));
            this.profile = this.profile.with_plan_mode(mode.plan);
            this.policy = policy;
            this.mode_note = note.map(|text| (mode, text));
        }
        if let Some(dirs) = &self.session_dirs {
            match dirs.dispatcher(&self.dispatcher) {
                Ok(Some(dispatcher)) => this.dispatcher = dispatcher,
                Ok(None) => {}
                Err(err) => ram_events::notice!("/add-dir folders not applied: {}", err.render()),
            }
        }
        if let Some(mode) = started {
            this.enter(mode);
        }
        let said = self.model_switch.as_ref().and_then(|s| s.vision());
        Box::pin(async move {
            if !this.profile.sees_images
                && said.is_none()
                && let Some(store) = this.sight.clone()
                && crate::sight::sees(&store, this.client.as_ref(), &cancel).await == Some(true)
            {
                this.profile = this.profile.with_vision(true);
            }
            let hooks = this.hooks.clone();
            let result = this.run(request, events, cancel).await;
            if matches!(result, Err(CoreError::Cancelled))
                && let Some(hooks) = hooks
                    .as_deref()
                    .filter(|hooks| hooks.has(HookEvent::Interrupt, Some("user")))
            {
                // Output is ignored; the turn stays cancelled.
                let run = hooks.run(
                    HookEvent::Interrupt,
                    Some("user"),
                    serde_json::json!({"source": "user", "reason": "stop", "via": "client"}),
                );
                let _ = tokio::time::timeout(std::time::Duration::from_secs(30), run).await;
            }
            if let Err(CoreError::Provider(message)) = &result {
                let kind = crate::hooks::api_error_kind(message);
                if let Some(hooks) = hooks
                    .as_deref()
                    .filter(|hooks| hooks.has(HookEvent::StopFailure, Some(kind)))
                {
                    // Output is ignored; the error stands.
                    let run = hooks.run(
                        HookEvent::StopFailure,
                        Some(kind),
                        serde_json::json!({
                            "error": kind,
                            "error_details": message,
                            "last_assistant_message": message,
                        }),
                    );
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(30), run).await;
                }
            }
            result
        })
    }

    fn session_ended(
        &self,
        reason: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        let reason = reason.to_string();
        Box::pin(async move {
            // The session's thread waits for its commands: end them first.
            if self.profile.one_turn {
                for left in self.jobs.leave() {
                    ram_events::notice!("still running: {left}");
                }
            }
            self.jobs.stop_all();
            // Only a session that ran: a hook should not see a session that
            // never started.
            if !self
                .session_started
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return;
            }
            if let Some(hooks) = self.hooks_for(HookEvent::SessionEnd, Some(&reason)) {
                let run = hooks.run(
                    HookEvent::SessionEnd,
                    Some(&reason),
                    serde_json::json!({ "reason": reason }),
                );
                // A slow hook must not hold up closing for long.
                let _ = tokio::time::timeout(std::time::Duration::from_secs(10), run).await;
            }
        })
    }
}

/// The session's last answering model and pending switch notes.
#[derive(Debug, Default)]
struct ModelState {
    last: Option<String>,
    notes: Vec<String>,
}

/// Said before the last step a turn may take.
const LAST_STEP: &str = "[harness] This is the last step of this turn, so make no tool call: it would not be followed up. Reply to the user now, in full: the answer or the result as far as you have it, with what shows it, then what is unfinished or unchecked and how to go on.";

/// What a long turn is told about its length. The step number on every result
/// ("step 40/200") read as room to go on: models kept testing finished work.
/// Others read and wrote test scripts for 200 steps without touching the
/// project, so it also names the files `changed` so far.
fn pace(step: u32, budget: u32, changed: &BTreeSet<String>) -> Option<String> {
    const EVERY: u32 = 30;
    let left = budget.saturating_sub(step);
    if left > 0 && left <= 10 {
        return Some(format!(
            "\n[meter] {left} steps are left in this turn. Finish what matters most, and keep the last step for your reply."
        ));
    }
    (step > 0 && step.is_multiple_of(EVERY)).then(|| {
        if changed.is_empty() {
            return format!(
                "\n[meter] {step} steps so far, and no file edited. If the task asks for a change, name the most likely cause from what you have read, make the smallest change that fixes it, and test that. If it does not, answer now or read only what is still missing."
            );
        }
        let files: Vec<&str> = changed.iter().take(12).map(String::as_str).collect();
        format!(
            "\n[meter] {step} steps so far. Files you edited or created: {}. If the task asks for a change to the project and these are only test scripts, make that change now, in the place you find most likely. If what was asked is done and checked, delete your scratch files and reply now. If not, do only what is still missing.",
            files.join(", ")
        )
    })
}

/// Whether a file is a text for people.
fn prose(file: &str) -> bool {
    file.rsplit_once('.').is_some_and(|(_, ending)| {
        ["md", "txt", "rst", "tex"]
            .iter()
            .any(|text| ending.eq_ignore_ascii_case(text))
    })
}

/// The command when the call runs one in a shell.
fn shell_command(tool: &str, arguments: &str) -> Option<String> {
    ["bash", "pwsh", "cmd"].contains(&tool).then_some(())?;
    let arguments: Value = serde_json::from_str(arguments).ok()?;
    arguments["command"].as_str().map(str::to_string)
}

/// State that lasts one turn: the repeated-call guard and whether the
/// workspace was already snapshotted.
#[derive(Debug, Default)]
struct TurnGuards {
    /// How often in a row a reply stopped in the middle.
    cut_replies: u32,
    /// The text of those replies, which the final message begins with.
    said: String,
    repeats: RepeatGuard,
    checkpointed: bool,
    /// What was there then, to notice a file that a command took along.
    before: Option<crate::lost::Before>,
    /// Whether the files are being stored ahead of the snapshot.
    warmed: bool,
    /// Files the edit tools changed this turn, for [`pace`].
    changed: BTreeSet<String>,
    /// Those of them that were not there before.
    created: BTreeSet<String>,
    /// Texts whose claims were pointed out ([`crate::claims`]), once each.
    claims: BTreeSet<String>,
    /// Every whole number the model was shown, for [`crate::figures`].
    seen: HashSet<i64>,
    /// How often a text was asked about its figures.
    figures: HashMap<String, u8>,
    /// Tool calls in the turn that did not complete (escalation signal).
    failures: u32,
    /// Tools that take `run_in_background`.
    background: Vec<String>,
    /// Whether `run_program` is offered.
    programs: bool,
    /// How often a goal's checks ran.
    goal_checks: u32,
    /// Whether the model was reminded of running jobs before finishing.
    jobs_reminded: bool,
    /// The reply that was finished when that reminder came.
    answered: Option<String>,
    /// How often in a row the model was asked to go on after an empty reply.
    empty_nudges: u32,
    /// Whether the model was told that a reply was a tool call written as text.
    text_call_nudged: bool,
    tests: crate::guard::TestGuard,
    /// The model went in a circle and was asked to say what it knows
    /// ([`RepeatGuard::circling`]).
    thinking: bool,
}

/// The tool name when `text` is nothing but a call to one of `tools` written
/// as text, such as `list_dir{depth:1}` or `read_file(path="a.py")`.
fn text_tool_call<'a>(text: &str, tools: &'a [crate::model::ToolSchema]) -> Option<&'a str> {
    let text = text.trim().trim_matches('`').trim();
    if text.len() > 400 || text.contains('\n') && text.lines().count() > 3 {
        return None;
    }
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let (name, rest) = text.split_at(end);
    let rest = rest.trim_start();
    let closes = match rest.chars().next()? {
        '{' => '}',
        '(' => ')',
        _ => return None,
    };
    if !rest.ends_with(closes) {
        return None;
    }
    tools
        .iter()
        .find(|tool| tool.name == name)
        .map(|tool| tool.name.as_str())
}

/// The calls whose output is in the conversation as it was, not cleared.
fn whole_outputs(messages: &[ChatMessage]) -> HashSet<String> {
    messages
        .iter()
        .filter(|message| message.role == ChatRole::Tool && !is_cleared(&message.content))
        .filter_map(|message| message.tool_call_id.clone())
        .collect()
}

fn is_cleared(output: &str) -> bool {
    let stub = cleared_stub(0);
    output.starts_with(stub.split('(').next().unwrap_or(&stub))
}

/// Replaces the outputs of `ids` with the cleared stub and cuts the long
/// texts those calls sent.
fn clear_outputs(messages: &mut [ChatMessage], ids: &[String]) {
    // The thinking about them goes too.
    let last = messages
        .iter()
        .rposition(|message| (message.tool_call_id.as_ref()).is_some_and(|id| ids.contains(id)));
    for message in messages.iter_mut().take(last.unwrap_or(0)) {
        message.thought = None;
    }
    for message in messages.iter_mut() {
        for call in &mut message.tool_calls {
            if ids.contains(&call.id)
                && let Some(short) = cut_input(&call.arguments)
            {
                call.arguments = short;
            }
        }
        if message.role == ChatRole::Tool
            && message.content.len() > SHORT_OUTPUT
            && !is_cleared(&message.content)
            && message
                .tool_call_id
                .as_ref()
                .is_some_and(|id| ids.contains(id))
        {
            message.content = cleared_stub(message.content.len());
        }
    }
}

/// Bytes of the conversation's text, for scaling the last measured input.
fn message_bytes(messages: &[ChatMessage]) -> usize {
    messages
        .iter()
        .map(|message| {
            message.content.len()
                + message
                    .thought
                    .as_ref()
                    .map_or(0, |thought| thought.text.len())
                + message
                    .tool_calls
                    .iter()
                    .map(|call| call.name.len() + call.arguments.len())
                    .sum::<usize>()
        })
        .sum()
}

/// The next call's input tokens: the last measured input scaled by how the
/// conversation grew since, or bytes / 4 before the first call.
fn estimate_tokens(bytes: usize, last_input: u64, bytes_at_call: usize) -> u64 {
    if last_input == 0 || bytes_at_call == 0 {
        return bytes as u64 / 4;
    }
    (last_input as f64 * bytes as f64 / bytes_at_call as f64) as u64
}

/// Every assistant tool call must be answered before the next user or
/// assistant message, or providers reject the request. A call whose result
/// never reached the log (a crash, a cancel) gets a placeholder result.
pub fn close_open_calls(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    let mut open: Vec<String> = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::Tool => {
                let id = message.tool_call_id.clone().unwrap_or_default();
                if let Some(position) = open.iter().position(|call| *call == id) {
                    open.remove(position);
                    out.push(message);
                }
                // A result with no matching call is dropped.
            }
            _ => {
                for id in open.drain(..) {
                    out.push(ChatMessage::tool(
                        id,
                        "[no result: the turn ended before this call finished]",
                    ));
                }
                if message.role == ChatRole::Assistant {
                    open.extend(message.tool_calls.iter().map(|call| call.id.clone()));
                }
                out.push(message);
            }
        }
    }
    for id in open {
        out.push(ChatMessage::tool(
            id,
            "[no result: the turn ended before this call finished]",
        ));
    }
    out
}

/// The least share of the context window one clearing must free.
pub const CLEAR_AT_LEAST_SHARE: f64 = 0.05;

/// Whether freeing `tokens` is at least [`CLEAR_AT_LEAST_SHARE`] of the window.
pub fn worth_clearing(tokens: u64, window: u64) -> bool {
    tokens > 0 && tokens >= (window as f64 * CLEAR_AT_LEAST_SHARE) as u64
}

/// How many bytes one token of this conversation takes, from what was sent and
/// what the provider counted. Prose has about four, code nearer to three:
/// with a fixed four, old outputs were cleared a third too late.
fn bytes_per_token(
    sent: &[ChatMessage],
    tools: &[crate::model::ToolSchema],
    input_tokens: u64,
) -> f64 {
    if input_tokens == 0 {
        return 4.0;
    }
    let messages: usize = sent
        .iter()
        .map(|message| {
            let calls: usize = message
                .tool_calls
                .iter()
                .map(|call| call.name.len() + call.arguments.len())
                .sum();
            let thought = message.thought.as_ref().map_or(0, |t| t.text.len());
            message.content.len() + calls + thought
        })
        .sum();
    let tools: usize = tools
        .iter()
        .map(|tool| tool.name.len() + tool.description.len() + tool.parameters.to_string().len())
        .sum();
    ((messages + tools) as f64 / input_tokens as f64).clamp(2.5, 4.0)
}

/// The bytes clearing each call would free, oldest first: its output, the
/// long texts it sent, and, for the first call of a step, the thinking.
pub(crate) fn freed_by_call(messages: &[ChatMessage]) -> Vec<(&str, usize)> {
    let mut freed: Vec<(&str, usize)> = Vec::new();
    for message in messages {
        let mut thought = message.thought.as_ref().map_or(0, |t| t.text.len());
        for call in &message.tool_calls {
            let cut = cut_input(&call.arguments)
                .map_or(0, |short| call.arguments.len().saturating_sub(short.len()));
            freed.push((&call.id, cut + std::mem::take(&mut thought)));
        }
        if let Some(id) = &message.tool_call_id
            && message.content.len() > SHORT_OUTPUT
            && !is_cleared(&message.content)
            && let Some(entry) = freed.iter_mut().rev().find(|(call, _)| call == id)
        {
            entry.1 += message.content.len();
        }
    }
    freed
}

/// The path and the lines a `read` call asked for.
fn looked_at(call: &ModelToolCall) -> Option<(String, u64, u64)> {
    if call.name != "read" {
        return None;
    }
    let arguments: Value = serde_json::from_str(&call.arguments).ok()?;
    let number = |name: &str| arguments.get(name).and_then(Value::as_u64);
    let from = number("offset").unwrap_or(1);
    let to = number("limit").map_or(u64::MAX, |lines| from.saturating_add(lines));
    Some((arguments.get("path")?.as_str()?.to_string(), from, to))
}

/// The calls that read lines again whose first copy was cleared: the model
/// needs these. In long runs more than half of all reads were such ones, as
/// each copy was cleared like the one before (26 December 2026).
fn read_again(messages: &[ChatMessage]) -> Vec<&str> {
    let cleared: HashSet<&str> = messages
        .iter()
        .filter(|message| message.role == ChatRole::Tool && is_cleared(&message.content))
        .filter_map(|message| message.tool_call_id.as_deref())
        .collect();
    let mut gone: Vec<(String, u64, u64)> = Vec::new();
    let mut again = Vec::new();
    for call in messages.iter().flat_map(|message| &message.tool_calls) {
        let Some((path, from, to)) = looked_at(call) else {
            continue;
        };
        if gone
            .iter()
            .any(|(known, start, end)| *known == path && *start < to && from < *end)
        {
            again.push(call.id.as_str());
        }
        if cleared.contains(call.id.as_str()) {
            gone.push((path, from, to));
        }
    }
    again
}

/// Those of `ids` that lie behind the newest `keep` tokens of what clearing
/// could free. What was read again has as much room again of its own.
fn behind_the_newest(
    messages: &[ChatMessage],
    ids: &[String],
    keep: u64,
    per_token: f64,
) -> Vec<String> {
    let again = read_again(messages);
    let (mut newer, mut needed) = (0.0, 0.0);
    let mut behind: Vec<String> = freed_by_call(messages)
        .into_iter()
        .rev()
        .filter_map(|(id, bytes)| {
            let room = if again.contains(&id) {
                &mut needed
            } else {
                &mut newer
            };
            *room += bytes as f64 / per_token;
            let old = *room > keep as f64 && ids.iter().any(|known| known == id);
            old.then(|| id.to_string())
        })
        .collect();
    behind.reverse();
    behind
}

fn tokens_of(messages: &[ChatMessage], ids: &[String], per_token: f64) -> u64 {
    let bytes: usize = freed_by_call(messages)
        .into_iter()
        .filter(|(id, _)| ids.iter().any(|known| known == id))
        .map(|(_, bytes)| bytes)
        .sum();
    (bytes as f64 / per_token) as u64
}

/// The answered calls older than the last `keep_recent` steps that clearing
/// would free anything of.
fn clearable_calls(messages: &[ChatMessage], keep_recent: usize) -> Vec<String> {
    let Some(boundary) = recent_from(messages, keep_recent) else {
        return Vec::new();
    };
    let older = &messages[..boundary];
    freed_by_call(older)
        .into_iter()
        .filter(|(id, bytes)| {
            *bytes > 0
                && older
                    .iter()
                    .any(|message| message.tool_call_id.as_deref() == Some(id))
        })
        .map(|(id, _)| id.to_string())
        .collect()
}

/// Where the last `keep_recent` steps that made calls begin; `None` when
/// there are no older ones.
fn recent_from(messages: &[ChatMessage], keep_recent: usize) -> Option<usize> {
    let steps: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            message.role == ChatRole::Assistant && !message.tool_calls.is_empty()
        })
        .map(|(index, _)| index)
        .collect();
    if steps.len() <= keep_recent {
        return None;
    }
    Some(
        steps
            .get(steps.len() - keep_recent)
            .copied()
            .unwrap_or(messages.len()),
    )
}

/// Tool results worth clearing: older than the last `keep_recent` assistant
/// steps that made calls, longer than a stub, and not cleared already.
pub fn clearable_tool_outputs(messages: &[ChatMessage], keep_recent: usize) -> Vec<String> {
    let Some(boundary) = recent_from(messages, keep_recent) else {
        return Vec::new();
    };
    messages[..boundary]
        .iter()
        .filter(|message| {
            message.role == ChatRole::Tool
                && message.content.len() > SHORT_OUTPUT
                && !is_cleared(&message.content)
        })
        .filter_map(|message| message.tool_call_id.clone())
        .collect()
}

fn status_of(result: &ToolResult) -> ToolStatus {
    if result.ok {
        return ToolStatus::Completed;
    }
    match result.failure.as_ref().map(|failure| failure.code) {
        Some(ToolErrorCode::Denied) => ToolStatus::Denied,
        _ => ToolStatus::Failed,
    }
}

async fn finish(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    call: &ModelToolCall,
    status: ToolStatus,
    output: &str,
) -> Result<(), CoreError> {
    emit(
        events,
        cancel,
        TurnEvent::ToolFinished {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            status,
            output: output.to_string(),
        },
    )
    .await
}

/// What a job printed, without the note of a script that ended.
fn printed_so_far(tap: &CancelToken) -> Option<String> {
    let printed = tap.tapped()?;
    Some(match ram_tools::shell::left_running(&printed) {
        Some((output, _)) => output,
        None => printed,
    })
}

/// How long a job may go on: as good as the session, which stops its jobs when it ends. The user
/// sees what runs and can stop it.
const JOB_LIMIT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// Lets a script keep what it sends to the background, and says whether it
/// sends anything there.
fn stays(request: &mut ram_tools::dispatch::ShellRequest) -> bool {
    use ram_tools::shell::ShellKind;
    let stays = match request.shell.kind {
        ShellKind::Bash => ram_tools::shell::sends_to_background(&request.script),
        ShellKind::PowerShell => {
            cfg!(windows) && ram_tools::shell::starts_a_process(&request.script)
        }
        ShellKind::Cmd => false,
    };
    if stays {
        request.stay = true;
        request.timeout = JOB_LIMIT;
    }
    stays
}

/// Waits until the script of `request` has ended while programs it started go
/// on; forever when it leaves none.
async fn script_end(
    dispatcher: &ToolDispatcher,
    request: Option<&ram_tools::dispatch::ShellRequest>,
    token: &CancelToken,
    started: std::time::Instant,
) -> (String, bool) {
    let Some(request) = request else {
        return std::future::pending().await;
    };
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        if let Some(printed) = token.tapped()
            && let Some(ended) = dispatcher.script_ended(request, &printed, started.elapsed())
        {
            return ended;
        }
    }
}

/// The longest timeout a shell call may ask for. A job that asks for it, or for none, may go on for
/// [`JOB_LIMIT`].
pub const BACKGROUND_TIMEOUT_MS: u64 = 600_000;

fn job_summary(arguments: &Value) -> String {
    ["description", "command", "prompt"]
        .iter()
        .find_map(|key| arguments.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The tool that hands work to a subagent (`ram_server::subagent`).
const SUBAGENT_TOOL: &str = "task";

fn job_started(id: &str) -> String {
    format!(
        "Started in the background as {id}. Keep working; read its result with job_output {{\"id\": \"{id}\"}}, which can wait for the end with wait_secs."
    )
}

/// Logs `message` and adds it to the conversation as a user message.
async fn note(
    source: &str,
    message: String,
    messages: &mut Vec<ChatMessage>,
    events: &TurnEventSender,
    cancel: &CancellationToken,
) -> Result<(), CoreError> {
    note_with_images(source, message, Vec::new(), messages, events, cancel).await
}

/// Logs text (and images) the model reads next, then adds it as a user
/// message: model-visible iff logged.
async fn note_with_images(
    source: &str,
    message: String,
    images: Vec<String>,
    messages: &mut Vec<ChatMessage>,
    events: &TurnEventSender,
    cancel: &CancellationToken,
) -> Result<(), CoreError> {
    emit(
        events,
        cancel,
        TurnEvent::Note {
            source: source.to_string(),
            message: message.clone(),
            images: images.clone(),
        },
    )
    .await?;
    messages.push(ChatMessage {
        images,
        note: true,
        ..ChatMessage::user(message)
    });
    Ok(())
}

async fn emit(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), CoreError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        sent = events.send(event) => sent.map_err(|_| CoreError::Provider("turn event channel closed".to_string())),
    }
}

/// Why a compaction runs.
#[derive(Debug, Clone, Copy)]
enum Trigger<'a> {
    /// The estimate passed the profile's share of the window.
    Threshold,
    /// The provider refused the request as too long.
    Overflow,
    /// The leftovers of a long turn's old steps; this many newer steps stay.
    Leftovers(usize),
    /// The user sent `/compact`, maybe with what the summary should keep.
    Manual(Option<&'a str>),
}

impl Trigger<'_> {
    fn name(self) -> &'static str {
        match self {
            Self::Threshold => "threshold",
            Self::Overflow => "overflow",
            Self::Leftovers(_) => "leftovers",
            Self::Manual(_) => "manual",
        }
    }
}

/// `Some(focus)` when the prompt is `/compact`, with the words after it.
fn compact_command(prompt: &str) -> Option<Option<&str>> {
    let rest = prompt.trim().strip_prefix("/compact")?;
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    let focus = rest.trim();
    Some((!focus.is_empty()).then_some(focus))
}

/// Where `` !`command` `` lines come from, for hooks and call ids.
struct ShellOrigin<'a> {
    name: &'a str,
    source: &'a str,
    /// `command` or `skill`.
    kind: &'a str,
    /// `user` (a slash command) or `model` (a skill it loaded).
    invoked_by: &'a str,
    id_prefix: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_long_turn_is_told_now_and_then() {
        let none = BTreeSet::new();
        let some = BTreeSet::from(["probe.py".to_string()]);
        assert_eq!(pace(1, 200, &none), None);
        assert_eq!(pace(29, 200, &none), None);
        assert!(pace(30, 200, &none).is_some_and(|text| text.contains("no file edited")));
        assert!(pace(30, 200, &some).is_some_and(|text| text.contains("created: probe.py.")));
        assert!(pace(195, 200, &some).is_some_and(|text| text.contains("5 steps are left")));
        assert_eq!(pace(200, 200, &some), None);
    }

    #[test]
    fn a_tool_call_written_as_text_is_recognised() {
        let tools = vec![crate::model::ToolSchema {
            name: "list_dir".to_string(),
            description: String::new(),
            parameters: serde_json::json!({}),
        }];
        let call = |text: &str| super::text_tool_call(text, &tools);
        assert_eq!(call("list_dir{depth:1}"), Some("list_dir"));
        assert_eq!(call("`list_dir(path=\".\")`"), Some("list_dir"));
        assert_eq!(call("read_file{path:1}"), None, "unknown tool");
        assert_eq!(call("Done: list_dir{depth:1} showed it"), None);
        assert_eq!(call("All tests pass."), None);
    }

    fn call(id: &str) -> ModelToolCall {
        ModelToolCall {
            id: id.to_string(),
            name: "read".to_string(),
            arguments: "{}".to_string(),
            extra: None,
        }
    }

    #[test]
    fn unanswered_calls_get_a_placeholder_and_stray_results_are_dropped() {
        let messages = vec![
            ChatMessage::user("go"),
            ChatMessage::assistant("", vec![call("a"), call("b")]),
            ChatMessage::tool("a", "ok"),
            ChatMessage::tool("zzz", "stray"),
            ChatMessage::user("next"),
        ];
        let closed = close_open_calls(messages);
        let shape: Vec<(String, Option<String>)> = closed
            .iter()
            .map(|m| (m.role.as_str().to_string(), m.tool_call_id.clone()))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("user".to_string(), None),
                ("assistant".to_string(), None),
                ("tool".to_string(), Some("a".to_string())),
                ("tool".to_string(), Some("b".to_string())),
                ("user".to_string(), None),
            ]
        );
        assert!(closed[3].content.starts_with("[no result"));
    }

    #[test]
    fn clearing_waits_until_it_frees_a_twentieth_of_the_window() {
        // 5% of 32 000 is 1 600.
        assert!(!worth_clearing(1_000, 32_000));
        assert!(worth_clearing(2_000, 32_000));
        assert!(!worth_clearing(0, 0));
    }

    #[test]
    fn sizes_follow_what_the_provider_counted() {
        let messages = vec![
            ChatMessage::assistant("", vec![call("a"), call("b"), call("c")]),
            ChatMessage::tool("a", "x".repeat(3_000)),
            ChatMessage::tool("b", "x".repeat(3_000)),
            ChatMessage::tool("c", "x".repeat(3_000)),
        ];
        let all: Vec<String> = ["a", "b", "c"].map(str::to_string).to_vec();
        let code = bytes_per_token(&messages, &[], 3_000);
        assert!((3.0..3.01).contains(&code), "{code}");
        assert_eq!(bytes_per_token(&messages, &[], 0), 4.0);
        assert_eq!(bytes_per_token(&messages, &[], 100), 4.0);
        assert_eq!(bytes_per_token(&messages, &[], 90_000), 2.5);
        assert_eq!(tokens_of(&messages, &all, 3.0), 3_000);
        // The newest 1 500 tokens are `c` and half of `b`.
        assert_eq!(behind_the_newest(&messages, &all, 1_500, 3.0), all[..2]);
        assert_eq!(behind_the_newest(&messages, &all, 9_000, 3.0), all[..0]);
    }

    #[test]
    fn a_file_written_long_ago_is_cut_and_the_new_one_stays() {
        let mut messages = vec![ChatMessage::user("go")];
        for step in 0..5 {
            let mut write = call(&format!("w{step}"));
            write.arguments =
                serde_json::json!({"path": "vm.js", "content": "x".repeat(9_000)}).to_string();
            messages.push(ChatMessage::assistant("", vec![write]));
            messages.push(ChatMessage::tool(format!("w{step}"), "wrote vm.js"));
        }
        let old = clearable_calls(&messages, 3);
        assert_eq!(old, vec!["w0".to_string(), "w1".to_string()]);
        // Four files of about 2 900 tokens fit into 12 000.
        let ids = behind_the_newest(&messages, &old, 12_000, 3.0);
        assert_eq!(ids, old[..1]);
        assert!(tokens_of(&messages, &ids, 3.0) > 2_500);
        clear_outputs(&mut messages, &ids);
        assert!(messages[1].tool_calls[0].arguments.len() < 400);
        assert_eq!(messages[2].content, "wrote vm.js");
        assert!(messages[3].tool_calls[0].arguments.len() > 9_000);
        assert_eq!(clearable_calls(&messages, 3), old[1..]);
    }

    #[test]
    fn what_was_read_again_stays_longer() {
        let mut messages = vec![ChatMessage::user("go")];
        let mut read = |id: &str, path: &str, offset: u64, content: String| {
            let mut call = call(id);
            call.name = "read".to_string();
            call.arguments =
                serde_json::json!({"path": path, "offset": offset, "limit": 100}).to_string();
            messages.push(ChatMessage::assistant("", vec![call]));
            messages.push(ChatMessage::tool(id, content));
        };
        read("first", "vm.js", 1, cleared_stub(3_000));
        read("elsewhere", "vm.js", 500, "x".repeat(3_000));
        read("again", "vm.js", 50, "x".repeat(3_000));
        read("other", "a.js", 1, "x".repeat(3_000));
        read("new", "b.js", 1, "x".repeat(3_000));
        assert_eq!(read_again(&messages), vec!["again"]);
        let all: Vec<String> = ["elsewhere", "again", "other", "new"]
            .map(str::to_string)
            .to_vec();
        // Room for one and a half: only the newest, and the one that was needed.
        assert_eq!(
            behind_the_newest(&messages, &all, 1_500, 3.0),
            ["elsewhere", "other"]
        );
    }

    #[test]
    fn only_long_outputs_older_than_the_recent_steps_are_cleared() {
        let long = "x".repeat(1000);
        let mut messages = vec![ChatMessage::user("go")];
        for step in 0..5 {
            let id = format!("c{step}");
            messages.push(ChatMessage::assistant("", vec![call(&id)]));
            messages.push(ChatMessage::tool(id, long.clone()));
        }
        messages.push(ChatMessage::tool("short", "ok"));
        let ids = clearable_tool_outputs(&messages, 3);
        assert_eq!(ids, vec!["c0".to_string(), "c1".to_string()]);

        for message in messages.iter_mut() {
            if message.tool_call_id.as_deref() == Some("c0") {
                message.content = cleared_stub(message.content.len());
            }
        }
        assert_eq!(clearable_tool_outputs(&messages, 3), vec!["c1".to_string()]);
    }
}
