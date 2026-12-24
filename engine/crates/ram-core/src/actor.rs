//! One actor per session: bounded commands in, durable events out.
//!
//! The actor owns the only [`SessionLog`] writer for its session. A dedicated
//! OS thread runs a current-thread Tokio runtime; commands arrive on a bounded
//! `mpsc` channel, provider output arrives on a bounded per-turn channel, and
//! every event is appended before it is broadcast.
//!
//! ## Turn state machine
//!
//! ```text
//! Idle --Prompt--> Running --provider completes--> Idle
//!                    |  \--Cancel--> cancelled --> Idle
//!                    |  \--budget/timeout--> failed --> Idle
//!                    \--Shutdown/Drop--> cancelled + session.ended(interrupted)
//! ```
//!
//! Cancellation is a tree: the session owns a root [`CancellationToken`] and
//! every turn gets a child. Cancelling a turn cancels only that child; shutting
//! the session down cancels the root, which cancels every descendant. Provider
//! futures are aborted after a grace period if they ignore cancellation, so no
//! task outlives the turn.

use crate::bus::DEFAULT_BROADCAST_CAPACITY;
use crate::bus::DEFAULT_HISTORY_CAPACITY;
use crate::bus::EventBus;
use crate::bus::EventStream;
use crate::error::CoreError;
use crate::history::crash_notice;
use crate::provider::ContextChange;
use crate::provider::TokenUsage;
use crate::provider::ToolStatus;
use crate::provider::TurnEvent;
use crate::provider::TurnMessage;
use crate::provider::TurnOutcome;
use crate::provider::TurnProvider;
use crate::provider::TurnRequest;
use crate::provider::TurnRole;
use crate::turn_id::TurnIdSource;
use crate::turn_id::UuidTurnIds;
use ram_events::EventEnvelope;
use ram_events::index::IndexWriter;
use ram_events::index::SessionRecord;
use ram_events::index::SessionStatus;
use ram_events::kinds;
use ram_events::segment::OpenTool;
use ram_events::segment::RecoveryReport;
use ram_events::segment::SessionLog;
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle as TaskJoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Default bound of the per-session command queue.
pub const DEFAULT_QUEUE_CAPACITY: usize = 16;

/// Default bound of the provider-to-actor event channel.
pub const DEFAULT_PROVIDER_EVENT_CAPACITY: usize = 64;

/// How long a turn gets to clean up after cancellation before its task is
/// aborted.
pub const DEFAULT_CANCEL_GRACE: Duration = Duration::from_secs(2);

/// Budgets enforced by the turn loop.
///
/// `max_turns` and `max_tokens` gate *new* turns; the provider reports usage at
/// the end of a turn, so a turn that pushes usage over the limit completes and
/// the next prompt is rejected. `max_turn_duration` bounds a single turn and is
/// enforced by the actor, not the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Budget {
    pub max_turns: Option<u32>,
    pub max_tokens: Option<u64>,
    pub max_turn_duration: Option<Duration>,
}

/// Everything the actor needs to open one session.
#[derive(Clone)]
pub struct SessionConfig {
    /// Root that holds one directory per session.
    pub root: PathBuf,
    /// Session id; must be a safe path segment.
    pub session_id: String,
    /// Agent identity recorded in every event.
    pub agent_id: String,
    /// The model provider bound to this session.
    pub provider: Arc<dyn TurnProvider>,
    /// Turn, token and wall-clock budgets.
    pub budgets: Budget,
    /// Bound of the command queue.
    pub queue_capacity: usize,
    /// Broadcast channel capacity; subscribers that fall behind resync.
    pub broadcast_capacity: usize,
    /// In-memory events retained for resync.
    pub history_capacity: usize,
    /// Bound of the provider event channel.
    pub provider_event_capacity: usize,
    /// Grace period before an unresponsive provider task is aborted.
    pub cancel_grace: Duration,
    /// Source of turn ids.
    pub turn_ids: Arc<dyn TurnIdSource>,
    /// Conversation before this actor started, oldest first.
    ///
    /// A new session starts empty; a resume seeds it from the durable log so the
    /// first turn of the resumed session has the same view the log records.
    pub history: Vec<TurnMessage>,
    /// Turns the log already started, so numbering continues. `None` counts
    /// the prompts in `history`, which a summary may have dropped.
    pub turns: Option<u32>,
    /// Deterministic `ram-runtime` generation id pinned by this session.
    pub generation_id: Option<String>,
    /// Verified managed organization policy payload emitted as `policy.loaded` (C3.7).
    pub policy_loaded_event: Option<Value>,
}

impl SessionConfig {
    /// A config with production defaults and a fresh UUIDv7 session id.
    pub fn new(root: impl AsRef<Path>, provider: Arc<dyn TurnProvider>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            session_id: Uuid::now_v7().to_string(),
            agent_id: ram_events::DEFAULT_AGENT_ID.to_string(),
            provider,
            budgets: Budget::default(),
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            broadcast_capacity: DEFAULT_BROADCAST_CAPACITY,
            history_capacity: DEFAULT_HISTORY_CAPACITY,
            provider_event_capacity: DEFAULT_PROVIDER_EVENT_CAPACITY,
            cancel_grace: DEFAULT_CANCEL_GRACE,
            turn_ids: Arc::new(UuidTurnIds),
            history: Vec::new(),
            turns: None,
            generation_id: None,
            policy_loaded_event: None,
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    pub fn with_agent_id(mut self, agent_id: impl Into<String>) -> Self {
        self.agent_id = agent_id.into();
        self
    }

    pub fn with_budgets(mut self, budgets: Budget) -> Self {
        self.budgets = budgets;
        self
    }

    pub fn with_turn_ids(mut self, turn_ids: Arc<dyn TurnIdSource>) -> Self {
        self.turn_ids = turn_ids;
        self
    }

    /// Seeds the conversation a resumed session starts from.
    pub fn with_history(mut self, history: Vec<TurnMessage>) -> Self {
        self.history = history;
        self
    }

    /// Seeds history and turn count from a session's log.
    pub fn with_log_history(mut self, history: crate::history::SessionHistory) -> Self {
        self.history = history.messages;
        self.turns = Some(history.turns);
        self
    }

    /// Records the compiled `ram-runtime` generation id in `session.started`/`session.resumed`.
    pub fn with_generation_id(mut self, generation_id: impl Into<String>) -> Self {
        self.generation_id = Some(generation_id.into());
        self
    }

    /// Emits a durable `policy.loaded` event right after session open (C3.7).
    pub fn with_policy_loaded_event(mut self, payload: Value) -> Self {
        self.policy_loaded_event = Some(payload);
        self
    }
}

/// In-process guard that enforces one writer per `(root, session_id)`.
static ACTIVE_SESSIONS: LazyLock<Mutex<BTreeSet<String>>> =
    LazyLock::new(|| Mutex::new(BTreeSet::new()));

fn registry_key(root: &Path, session_id: &str) -> String {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    format!("{}::{}", root.display(), session_id)
}

struct ActiveSessionGuard {
    key: String,
}

impl ActiveSessionGuard {
    fn acquire(root: &Path, session_id: &str) -> Result<Self, CoreError> {
        let key = registry_key(root, session_id);
        let mut active = ACTIVE_SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !active.insert(key.clone()) {
            return Err(CoreError::SessionAlreadyOpen(session_id.to_string()));
        }
        Ok(Self { key })
    }
}

impl Drop for ActiveSessionGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE_SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        active.remove(&self.key);
    }
}

enum SessionCmd {
    Prompt {
        prompt: String,
        /// What the user typed, when `prompt` is what it stands for.
        typed: Option<String>,
        images: Vec<String>,
        reply: oneshot::Sender<Result<String, CoreError>>,
    },
    Cancel {
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
    /// Runs `work` while no turn is running, and records the notice it
    /// returns (a `system.notice` payload with a `message`) in the log and
    /// the history the model sees. Refused with `TurnBusy` during a turn.
    WhenIdle {
        work: IdleWork,
        reply: oneshot::Sender<Result<Option<Value>, CoreError>>,
    },
}

/// Work done between turns, such as restoring files to a checkpoint; it
/// returns the notice to record, or `None`.
pub type IdleWork = Box<dyn FnOnce() -> Result<Option<Value>, String> + Send>;

struct RunningTurn {
    turn_id: String,
    child: CancellationToken,
    events: mpsc::Receiver<TurnEvent>,
    completion: oneshot::Receiver<Result<TurnOutcome, CoreError>>,
    task: TaskJoinHandle<()>,
    deadline: Option<Instant>,
    grace_deadline: Option<Instant>,
    cancel_grace: Duration,
    cancel_requested: bool,
    /// Builds this turn's tool steps into the history as they are recorded.
    transcript: crate::history::TranscriptBuilder,
    steps: Vec<TurnMessage>,
    /// `context.reduced` payloads, applied to the whole history at close.
    reductions: Vec<Value>,
}

/// Handle to one running session. Dropping it cancels the session and joins
/// the actor thread.
///
/// The handle is shared, not owned: the CLI and the server both hand out clones
/// and call [`SessionHandle::shutdown`] on `&self`. A turn that is already in
/// flight keeps its own reference, and cancellation still reaches the actor
/// because it goes through the token, not through the handle's lifetime.
pub struct SessionHandle {
    session_id: String,
    session_dir: PathBuf,
    commands: Mutex<Option<mpsc::Sender<SessionCmd>>>,
    bus: EventBus,
    cancel: CancellationToken,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    recovery: RecoveryReport,
}

impl SessionHandle {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    /// What opening the log found: a clean start or a repaired crash.
    pub fn recovery(&self) -> &RecoveryReport {
        &self.recovery
    }

    /// Clones the command sender, or reports that the session is closed.
    ///
    /// The clone is taken before any `await`: a `std::sync::Mutex` guard must
    /// never be held across an await point.
    fn sender(&self) -> Result<mpsc::Sender<SessionCmd>, CoreError> {
        self.commands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| CoreError::SessionClosed(self.session_id.clone()))
    }

    /// Submits a prompt and returns once the actor has accepted the turn.
    pub async fn submit(&self, prompt: impl Into<String>) -> Result<String, CoreError> {
        self.submit_with_images(prompt, Vec::new()).await
    }

    /// [`Self::submit`] with images (`data:` URLs) sent along with the prompt.
    pub async fn submit_with_images(
        &self,
        prompt: impl Into<String>,
        images: Vec<String>,
    ) -> Result<String, CoreError> {
        self.submit_typed(prompt, None, images).await
    }

    /// [`Self::submit_with_images`] for a prompt the user typed in another
    /// form, such as `/review` for a command's text. The log keeps both, so
    /// a client can show what was typed.
    pub async fn submit_typed(
        &self,
        prompt: impl Into<String>,
        typed: Option<String>,
        images: Vec<String>,
    ) -> Result<String, CoreError> {
        let (reply, reply_rx) = oneshot::channel();
        self.sender()?
            .send(SessionCmd::Prompt {
                prompt: prompt.into(),
                typed,
                images,
                reply,
            })
            .await
            .map_err(|_| CoreError::SessionClosed(self.session_id.clone()))?;
        reply_rx.await.map_err(|_| CoreError::ActorStopped)?
    }

    /// Submits without waiting for queue space; [`CoreError::QueueFull`] means
    /// the bounded command queue is saturated.
    pub async fn try_submit(&self, prompt: impl Into<String>) -> Result<String, CoreError> {
        let (reply, reply_rx) = oneshot::channel();
        self.sender()?
            .try_send(SessionCmd::Prompt {
                prompt: prompt.into(),
                typed: None,
                images: Vec::new(),
                reply,
            })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => CoreError::QueueFull,
                mpsc::error::TrySendError::Closed(_) => {
                    CoreError::SessionClosed(self.session_id.clone())
                }
            })?;
        reply_rx.await.map_err(|_| CoreError::ActorStopped)?
    }

    /// Submits a prompt and returns a handle that resolves when the turn ends.
    ///
    /// The handle subscribes at the current sequence, so waiting for a turn on
    /// a long session never depends on the whole history ring being retained.
    pub async fn prompt(&self, prompt: impl Into<String>) -> Result<TurnHandle, CoreError> {
        self.prompt_with_images(prompt, Vec::new()).await
    }

    /// [`Self::prompt`] with images (`data:` URLs) sent along with the prompt.
    pub async fn prompt_with_images(
        &self,
        prompt: impl Into<String>,
        images: Vec<String>,
    ) -> Result<TurnHandle, CoreError> {
        let stream = self.bus.subscribe_from(self.bus.next_seq());
        let turn_id = self.submit_with_images(prompt, images).await?;
        Ok(TurnHandle { turn_id, stream })
    }

    /// Cancels the running turn, if any. Idle sessions accept this as a no-op.
    pub async fn cancel(&self) -> Result<(), CoreError> {
        let (reply, reply_rx) = oneshot::channel();
        self.sender()?
            .send(SessionCmd::Cancel { reply })
            .await
            .map_err(|_| CoreError::SessionClosed(self.session_id.clone()))?;
        reply_rx.await.map_err(|_| CoreError::ActorStopped)?
    }

    /// Runs `work` between turns and records the notice it returns (see
    /// [`IdleWork`]); `TurnBusy` while a turn runs.
    pub async fn when_idle(&self, work: IdleWork) -> Result<Option<Value>, CoreError> {
        let (reply, reply_rx) = oneshot::channel();
        self.sender()?
            .send(SessionCmd::WhenIdle { work, reply })
            .await
            .map_err(|_| CoreError::SessionClosed(self.session_id.clone()))?;
        reply_rx.await.map_err(|_| CoreError::ActorStopped)?
    }

    /// Subscribes to events in sequence order, with automatic lag resync.
    pub fn subscribe(&self) -> EventStream {
        self.bus.subscribe()
    }

    /// Subscribes to events published from now on.
    ///
    /// A control surface uses this before submitting a prompt so it forwards
    /// exactly the events of that turn, not the session's earlier history.
    pub fn subscribe_from_current(&self) -> EventStream {
        self.bus.subscribe_from(self.bus.next_seq())
    }

    /// Events with `seq >= seq` still retained in memory.
    pub fn events_since(&self, seq: u64) -> Result<Vec<Arc<EventEnvelope>>, CoreError> {
        self.bus.events_since(seq)
    }

    /// Clean shutdown: finishes an idle session as `closed`, or cancels a
    /// running turn and ends it as `interrupted`.
    ///
    /// Takes `&self` so a shared handle can be closed from a registry. Calling
    /// it twice is harmless: the second call only waits for the actor thread.
    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let sender = self
            .commands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            let (reply, reply_rx) = oneshot::channel();
            if sender.send(SessionCmd::Shutdown { reply }).await.is_ok() {
                let _ = reply_rx.await;
            }
        }
        self.join_thread();
        Ok(())
    }

    fn join_thread(&self) {
        let join = self
            .join
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(join) = join {
            let _ = join.join();
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        // Cancel first and keep the command sender alive until the actor has
        // stopped, so the actor records the cause as `shutdown` rather than an
        // unexpected channel close.
        self.cancel.cancel();
        self.join_thread();
        let _ = self.commands.get_mut().map(Option::take);
    }
}

/// One session actor. Spawning opens the log, records `session.started` and
/// only then returns the handle.
pub struct SessionActor;

impl SessionActor {
    pub fn spawn(config: SessionConfig) -> Result<SessionHandle, CoreError> {
        let guard = ActiveSessionGuard::acquire(&config.root, &config.session_id)?;
        let bus = EventBus::new(config.broadcast_capacity, config.history_capacity);
        let (command_tx, command_rx) = mpsc::channel(config.queue_capacity.max(1));
        let root = CancellationToken::new();
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let session_id = config.session_id.clone();
        let session_dir = config.root.join(&session_id);
        let thread_bus = bus.clone();
        let thread_root = root.clone();
        let thread_name = format!(
            "ram-session-{}",
            session_id.chars().take(8).collect::<String>()
        );

        let join = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                let _guard = guard;
                run_actor_thread(config, command_rx, thread_bus, thread_root, ready_tx);
            })
            .map_err(CoreError::Io)?;

        match ready_rx.recv() {
            Ok(Ok(recovery)) => Ok(SessionHandle {
                session_id,
                session_dir,
                commands: Mutex::new(Some(command_tx)),
                bus,
                cancel: root,
                join: Mutex::new(Some(join)),
                recovery,
            }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err(CoreError::ActorStopped)
            }
        }
    }
}

/// Reaps processes recorded by tools that were in flight when the last run
/// died. A reaped or already-gone process is not an error; a failure is
/// reported in the recovery payload instead of hiding it.
fn reap_open_tools(tools: &[OpenTool]) -> (usize, Vec<String>) {
    use ram_sandbox::process::ProcessIdentity;
    use ram_sandbox::process::ReapOutcome;
    use ram_sandbox::process::reap;

    let mut reaped = 0usize;
    let mut failures = Vec::new();
    for tool in tools {
        let Some(process) = tool.process.as_ref() else {
            continue;
        };
        let identity: ProcessIdentity = match serde_json::from_value(process.clone()) {
            Ok(identity) => identity,
            Err(err) => {
                failures.push(format!("tool at seq {}: {err}", tool.started_seq));
                continue;
            }
        };
        match reap(&identity) {
            ReapOutcome::Killed => reaped = reaped.saturating_add(1),
            ReapOutcome::AlreadyGone
            | ReapOutcome::RefusedPidReused
            | ReapOutcome::RefusedUnknown => {}
            ReapOutcome::Failed(reason) => {
                failures.push(format!("tool at seq {}: {reason}", tool.started_seq));
            }
        }
    }
    (reaped, failures)
}

fn run_actor_thread(
    config: SessionConfig,
    mut commands: mpsc::Receiver<SessionCmd>,
    bus: EventBus,
    root: CancellationToken,
    ready: std_mpsc::Sender<Result<RecoveryReport, CoreError>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            let _ = ready.send(Err(CoreError::Io(err)));
            return;
        }
    };

    let opened = SessionLog::open(&config.root, &config.session_id, &config.agent_id);
    let (mut log, recovery) = match opened {
        Ok(opened) => opened,
        Err(err) => {
            let _ = ready.send(Err(err.into()));
            return;
        }
    };
    let resumed = log.event_count() > 0;
    let last_seq_before = log.next_seq().checked_sub(1);
    let events_before = log.event_count();

    // The index is a background projection of the log: the actor never blocks
    // on SQLite, and a lost update is rebuildable from segments.
    let index = match IndexWriter::spawn(&config.root) {
        Ok(index) => index,
        Err(err) => {
            let _ = ready.send(Err(err.into()));
            return;
        }
    };

    let (reaped_processes, reap_failures) = reap_open_tools(&recovery.interrupted_tools);
    let unclean = recovery.was_unclean();
    let mut recovery_payload = json!({
        "torn_tail": recovery.torn_tail,
        "truncated_bytes": recovery.truncated_bytes,
        "interrupted_items": &recovery.interrupted_items,
        "segments": recovery.segments,
    });
    if unclean {
        // A clean start keeps the C1.3 payload exactly; only a repaired run
        // adds the turn/tool detail and the reaping result.
        recovery_payload["interrupted_turns"] = json!(&recovery.interrupted_turns);
        recovery_payload["interrupted_tools"] = json!(&recovery.interrupted_tools);
        recovery_payload["unclean"] = json!(true);
        recovery_payload["reaped_processes"] = json!(reaped_processes);
        recovery_payload["reap_failures"] = json!(&reap_failures);
    }
    let mut open_payload = json!({
        "agent_id": config.agent_id,
        "provider": config.provider.name(),
        "turn_ids": config.turn_ids.name(),
        "recovery": recovery_payload,
    });
    if resumed && let Some(object) = open_payload.as_object_mut() {
        object.insert("last_seq".to_string(), json!(last_seq_before));
        object.insert("events".to_string(), json!(events_before));
    }
    if let Some(gen_id) = &config.generation_id
        && let Some(object) = open_payload.as_object_mut()
    {
        object.insert("generation_id".to_string(), json!(gen_id));
    }
    let open_event = record(
        &mut log,
        &bus,
        if resumed {
            kinds::SESSION_RESUMED
        } else {
            kinds::SESSION_STARTED
        },
        open_payload,
        true,
    );
    if let Err(err) = open_event {
        let _ = ready.send(Err(err));
        return;
    }
    if let Some(policy_payload) = &config.policy_loaded_event
        && let Err(err) = record(
            &mut log,
            &bus,
            kinds::POLICY_LOADED,
            policy_payload.clone(),
            true,
        )
    {
        let _ = ready.send(Err(err));
        return;
    }
    // The session resumes idle. The notice is a durable event so a client, a
    // later replay and the next turn's history all learn that the previous
    // turn and its tools were interrupted, and that nothing was re-run.
    if unclean {
        let notice = record(
            &mut log,
            &bus,
            kinds::SYSTEM_NOTICE,
            json!({
                "code": "crash_recovery",
                "message": crash_notice(
                    recovery.interrupted_turns.len(),
                    recovery.interrupted_tools.len(),
                ),
                "torn_tail": recovery.torn_tail,
                "truncated_bytes": recovery.truncated_bytes,
                "interrupted_items": recovery.interrupted_items.len(),
                "interrupted_turns": recovery.interrupted_turns.len(),
                "interrupted_tools": recovery.interrupted_tools.len(),
                "reaped_processes": reaped_processes,
                "reap_failures": &reap_failures,
            }),
            true,
        );
        if let Err(err) = notice {
            let _ = ready.send(Err(err));
            return;
        }
    }
    index.upsert(SessionRecord::started(
        &config.session_id,
        &config.agent_id,
        log.session_dir().to_string_lossy().into_owned(),
    ));
    if ready.send(Ok(recovery)).is_err() {
        return;
    }

    runtime.block_on(async {
        if let Err(err) =
            run_event_loop(&config, &mut log, &bus, &mut commands, &root, &index).await
        {
            // A failed session still leaves a terminal marker, so replay does
            // not have to guess whether the actor crashed or the session ended.
            let _ = record(
                &mut log,
                &bus,
                kinds::SESSION_ENDED,
                json!({
                    "status": SessionStatus::Interrupted.as_str(),
                    "turns": 0,
                    "usage": usage_json(TokenUsage::default()),
                    "error": err.to_string(),
                }),
                true,
            );
            index.finish(
                &config.session_id,
                SessionStatus::Interrupted,
                log.next_seq().checked_sub(1),
                log.event_count(),
            );
        }
    });
    index.shutdown();
}

async fn run_event_loop(
    config: &SessionConfig,
    log: &mut SessionLog,
    bus: &EventBus,
    commands: &mut mpsc::Receiver<SessionCmd>,
    root: &CancellationToken,
    index: &IndexWriter,
) -> Result<(), CoreError> {
    let mut running: Option<RunningTurn> = None;
    // Seeded by the caller on resume, then extended turn by turn. The actor is
    // the only writer, so a provider sees one consistent conversation.
    let mut history = config.history.clone();
    // A resumed session continues its turn numbering. Without a count from
    // the log, each prompt in the seeded history is one turn (a failed turn
    // keeps its prompt; notes are not prompts).
    let mut turns_started: u32 = config.turns.unwrap_or_else(|| {
        u32::try_from(
            history
                .iter()
                .filter(|message| message.role == TurnRole::User && !message.note)
                .count(),
        )
        .unwrap_or(u32::MAX)
    });
    let mut usage = TokenUsage::default();

    let end_status = loop {
        if let Some(mut turn) = running.take() {
            let timer_at = turn.grace_deadline.or(turn.deadline);
            tokio::select! {
                biased;
                completion = &mut turn.completion => {
                    let result = match completion {
                        Ok(result) => result,
                        Err(_) => Err(CoreError::ActorStopped),
                    };
                    let _ = (&mut turn.task).await;
                    if turn.cancel_requested || root.is_cancelled() {
                        let turn_usage = result
                            .as_ref()
                            .map(|outcome| outcome.usage)
                            .unwrap_or_default();
                        usage.add(turn_usage);
                        // Root cancellation means the session is ending, even if
                        // the provider noticed the child token first and
                        // returned `Cancelled` before this branch ran. Record
                        // the real cause so replay never blames the provider
                        // for a shutdown.
                        let shutdown = root.is_cancelled();
                        close_turn(
                            log,
                            bus,
                            &mut history,
                            &mut turn,
                            TurnStatus::Cancelled,
                            if shutdown { "shutdown" } else { "cancel" },
                            "",
                            turn_usage,
                        )
                        .await?;
                        if shutdown {
                            break SessionStatus::Interrupted;
                        }
                    } else {
                        match result {
                            Ok(outcome) => {
                                usage.add(outcome.usage);
                                close_turn(
                                    log,
                                    bus,
                                    &mut history,
                                    &mut turn,
                                    TurnStatus::Completed,
                                    "",
                                    &outcome.message,
                                    outcome.usage,
                                )
                                .await?;
                                upsert_index(index, config, log, SessionStatus::Open);
                            }
                            Err(CoreError::Cancelled) => {
                                close_turn(
                                    log,
                                    bus,
                                    &mut history,
                                    &mut turn,
                                    TurnStatus::Cancelled,
                                    "provider",
                                    "",
                                    TokenUsage::default(),
                                )
                                .await?;
                                upsert_index(index, config, log, SessionStatus::Open);
                            }
                            Err(err) => {
                                close_turn(
                                    log,
                                    bus,
                                    &mut history,
                                    &mut turn,
                                    TurnStatus::Failed,
                                    "error",
                                    &err.to_string(),
                                    TokenUsage::default(),
                                )
                                .await?;
                                upsert_index(index, config, log, SessionStatus::Open);
                            }
                        }
                    }
                }
                maybe_event = turn.events.recv() => {
                    if let Some(event) = maybe_event {
                        record_turn_event(
                            log,
                            bus,
                            &turn.turn_id,
                            event,
                            &mut turn.transcript,
                            &mut turn.steps,
                            &mut turn.reductions,
                        )?;
                    }
                    running = Some(turn);
                }
                maybe_cmd = commands.recv() => {
                    match maybe_cmd {
                        Some(SessionCmd::Prompt { reply, .. }) => {
                            let _ = reply.send(Err(CoreError::TurnBusy));
                            running = Some(turn);
                        }
                        Some(SessionCmd::WhenIdle { reply, .. }) => {
                            let _ = reply.send(Err(CoreError::TurnBusy));
                            running = Some(turn);
                        }
                        Some(SessionCmd::Cancel { reply }) => {
                            turn.child.cancel();
                            turn.cancel_requested = true;
                            if turn.grace_deadline.is_none() {
                                turn.grace_deadline = Some(Instant::now() + turn.cancel_grace);
                            }
                            let _ = reply.send(Ok(()));
                            running = Some(turn);
                        }
                        Some(SessionCmd::Shutdown { reply }) => {
                            turn.child.cancel();
                            turn.cancel_requested = true;
                            let _ = reply.send(());
                            close_turn(
                                log,
                                bus,
                                &mut history,
                                &mut turn,
                                TurnStatus::Cancelled,
                                "shutdown",
                                "",
                                TokenUsage::default(),
                            )
                            .await?;
                            break SessionStatus::Interrupted;
                        }
                        None => {
                            turn.child.cancel();
                            close_turn(
                                log,
                                bus,
                                &mut history,
                                &mut turn,
                                TurnStatus::Cancelled,
                                "channel closed",
                                "",
                                TokenUsage::default(),
                            )
                            .await?;
                            break SessionStatus::Interrupted;
                        }
                    }
                }
                _ = root.cancelled() => {
                    turn.child.cancel();
                    close_turn(
                        log,
                        bus,
                        &mut history,
                        &mut turn,
                        TurnStatus::Cancelled,
                        "shutdown",
                        "",
                        TokenUsage::default(),
                    )
                    .await?;
                    break SessionStatus::Interrupted;
                }
                _ = sleep_until_opt(timer_at) => {
                    // The deadline already elapsed: give cleanup no extra grace.
                    turn.cancel_grace = Duration::ZERO;
                    if turn.cancel_requested {
                        close_turn(
                            log,
                            bus,
                            &mut history,
                            &mut turn,
                            TurnStatus::Cancelled,
                            "cancel",
                            "",
                            TokenUsage::default(),
                        )
                        .await?;
                    } else {
                        turn.child.cancel();
                        close_turn(
                            log,
                            bus,
                            &mut history,
                            &mut turn,
                            TurnStatus::Failed,
                            "timeout",
                            "turn exceeded its time budget",
                            TokenUsage::default(),
                        )
                        .await?;
                    }
                }
            }
        } else {
            tokio::select! {
                biased;
                maybe_cmd = commands.recv() => {
                    match maybe_cmd {
                        None => {
                            break SessionStatus::Interrupted;
                        }
                        Some(SessionCmd::Prompt {
                            prompt,
                            typed,
                            images,
                            reply,
                        }) => {
                            if let Some(max) = config.budgets.max_turns
                                && turns_started >= max
                            {
                                let _ = reply.send(Err(CoreError::BudgetExhausted("turns")));
                                continue;
                            }
                            if let Some(max) = config.budgets.max_tokens
                                && usage.total() >= max
                            {
                                let _ = reply.send(Err(CoreError::BudgetExhausted("tokens")));
                                continue;
                            }
                            match start_turn(
                                config,
                                log,
                                bus,
                                root,
                                &prompt,
                                typed,
                                images,
                                turns_started + 1,
                                &history,
                            ) {
                                Ok((turn_id, turn)) => {
                                    turns_started = turns_started.saturating_add(1);
                                    history.push(TurnMessage::user(prompt));
                                    let _ = reply.send(Ok(turn_id));
                                    running = Some(turn);
                                }
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                }
                            }
                        }
                        Some(SessionCmd::Cancel { reply }) => {
                            let _ = reply.send(Ok(()));
                        }
                        Some(SessionCmd::WhenIdle { work, reply }) => {
                            let outcome = match work() {
                                Ok(Some(notice)) => {
                                    let message = notice["message"]
                                        .as_str()
                                        .unwrap_or_default()
                                        .to_string();
                                    match record(log, bus, kinds::SYSTEM_NOTICE, notice.clone(), true) {
                                        Ok(_) => {
                                            if !message.is_empty() {
                                                history.push(TurnMessage::system(message));
                                            }
                                            Ok(Some(notice))
                                        }
                                        Err(err) => Err(err),
                                    }
                                }
                                Ok(None) => Ok(None),
                                Err(err) => Err(CoreError::Io(std::io::Error::other(err))),
                            };
                            let _ = reply.send(outcome);
                        }
                        Some(SessionCmd::Shutdown { reply }) => {
                            let _ = reply.send(());
                            break SessionStatus::Closed;
                        }
                    }
                }
                _ = root.cancelled() => {
                    break SessionStatus::Interrupted;
                }
            }
        }
    };

    config
        .provider
        .session_ended(if end_status == SessionStatus::Closed {
            "prompt_input_exit"
        } else {
            "other"
        })
        .await;
    record(
        log,
        bus,
        kinds::SESSION_ENDED,
        json!({
            "status": end_status.as_str(),
            "turns": turns_started,
            "usage": usage_json(usage),
        }),
        true,
    )?;
    index.finish(
        &config.session_id,
        end_status,
        log.next_seq().checked_sub(1),
        log.event_count(),
    );
    Ok(())
}

/// Projects the current log position into the session index.
fn upsert_index(
    index: &IndexWriter,
    config: &SessionConfig,
    log: &SessionLog,
    status: SessionStatus,
) {
    let mut record = SessionRecord::started(
        &config.session_id,
        &config.agent_id,
        log.session_dir().to_string_lossy().into_owned(),
    );
    record.last_seq = log.next_seq().checked_sub(1);
    record.event_count = log.event_count();
    record.status = status;
    index.upsert(record);
}

#[allow(clippy::too_many_arguments)]
fn start_turn(
    config: &SessionConfig,
    log: &mut SessionLog,
    bus: &EventBus,
    root: &CancellationToken,
    prompt: &str,
    typed: Option<String>,
    images: Vec<String>,
    turn_index: u32,
    history: &[TurnMessage],
) -> Result<(String, RunningTurn), CoreError> {
    let turn_id = config.turn_ids.next_turn_id();
    let mut payload = json!({
        "turn_id": turn_id,
        "turn_index": turn_index,
        "prompt": prompt,
    });
    if let Some(typed) = typed {
        payload["typed"] = json!(typed);
    }
    record(log, bus, kinds::TURN_STARTED, payload, true)?;

    let (event_tx, event_rx) = mpsc::channel(config.provider_event_capacity.max(1));
    let (done_tx, done_rx) = oneshot::channel();
    let child = root.child_token();
    let task_child = child.clone();
    let provider = config.provider.clone();
    let request = TurnRequest {
        turn_id: turn_id.clone(),
        prompt: prompt.to_string(),
        history: history.to_vec(),
        images,
    };
    let task = tokio::spawn(async move {
        let result = provider.run_turn(request, event_tx, task_child).await;
        let _ = done_tx.send(result);
    });

    let deadline = config
        .budgets
        .max_turn_duration
        .map(|duration| Instant::now() + duration);

    Ok((
        turn_id.clone(),
        RunningTurn {
            turn_id,
            child,
            events: event_rx,
            completion: done_rx,
            task,
            deadline,
            grace_deadline: None,
            cancel_grace: config.cancel_grace,
            cancel_requested: false,
            transcript: crate::history::TranscriptBuilder::default(),
            steps: Vec::new(),
            reductions: Vec::new(),
        },
    ))
}

fn record_turn_event(
    log: &mut SessionLog,
    bus: &EventBus,
    turn_id: &str,
    event: TurnEvent,
    transcript: &mut crate::history::TranscriptBuilder,
    steps: &mut Vec<TurnMessage>,
    reductions: &mut Vec<Value>,
) -> Result<(), CoreError> {
    match event {
        TurnEvent::ItemStarted { item_id, item_type } => {
            record(
                log,
                bus,
                kinds::ITEM_STARTED,
                json!({
                    "turn_id": turn_id,
                    "item_id": item_id,
                    "item_type": item_type,
                }),
                true,
            )?;
        }
        TurnEvent::ItemDelta { item_id, delta } => {
            record(
                log,
                bus,
                kinds::ITEM_DELTA,
                json!({
                    "turn_id": turn_id,
                    "item_id": item_id,
                    "delta": delta,
                }),
                false,
            )?;
        }
        TurnEvent::ReasoningDelta { item_id, delta } => {
            let payload = json!({
                "turn_id": turn_id,
                "item_id": item_id,
                "delta": delta,
            });
            transcript.apply(kinds::REASONING_DELTA, &payload, steps);
            record(log, bus, kinds::REASONING_DELTA, payload, false)?;
        }
        TurnEvent::ToolInput {
            item_id,
            tool,
            target,
            bytes,
        } => {
            record(
                log,
                bus,
                kinds::TOOL_INPUT,
                json!({
                    "turn_id": turn_id,
                    "item_id": item_id,
                    "tool": tool,
                    "target": target,
                    "bytes": bytes,
                }),
                false,
            )?;
        }
        TurnEvent::ModelRetry {
            limited,
            wait_secs,
            attempt,
            attempts,
            reason,
        } => {
            record(
                log,
                bus,
                kinds::MODEL_RETRY,
                json!({
                    "turn_id": turn_id,
                    "limited": limited,
                    "wait_secs": wait_secs,
                    "attempt": attempt,
                    "attempts": attempts,
                    "reason": reason,
                }),
                false,
            )?;
        }
        TurnEvent::ItemCompleted { item_id, text } => {
            record(
                log,
                bus,
                kinds::ITEM_COMPLETED,
                json!({
                    "turn_id": turn_id,
                    "item_id": item_id,
                    "text": text,
                }),
                true,
            )?;
        }
        TurnEvent::ToolStarted {
            call_id,
            tool,
            arguments,
            durable,
        } => {
            record(
                log,
                bus,
                kinds::TOOL_STARTED,
                json!({
                    "turn_id": turn_id,
                    "call_id": call_id,
                    "tool": tool,
                    "arguments": arguments,
                }),
                true,
            )?;
            // `record` with fsync returned, so the call is on disk. Only now
            // may the provider run it.
            durable.fire();
        }
        TurnEvent::ToolFinished {
            call_id,
            tool,
            status,
            output,
        } => {
            let kind = match status {
                ToolStatus::Completed => kinds::TOOL_COMPLETED,
                ToolStatus::Failed => kinds::TOOL_FAILED,
                ToolStatus::Denied => kinds::TOOL_DENIED,
            };
            record(
                log,
                bus,
                kind,
                json!({
                    "turn_id": turn_id,
                    "call_id": call_id,
                    "tool": tool,
                    "output": output,
                }),
                true,
            )?;
            transcript.apply(
                kind,
                &json!({ "call_id": call_id, "output": output }),
                steps,
            );
        }
        TurnEvent::ContextReduced(ContextChange::ToolOutputsCleared {
            call_ids,
            input_tokens,
            window_tokens,
        }) => {
            let payload = json!({
                "turn_id": turn_id,
                "reduction": "tool_outputs_cleared",
                "cleared_call_ids": call_ids,
                "input_tokens": input_tokens,
                "window_tokens": window_tokens,
            });
            record(log, bus, kinds::CONTEXT_REDUCED, payload.clone(), true)?;
            reductions.push(payload);
        }
        TurnEvent::ContextReduced(ContextChange::Summarized {
            summary,
            keep_from_call,
            trigger,
            input_tokens,
            window_tokens,
            usage,
        }) => {
            let payload = json!({
                "turn_id": turn_id,
                "reduction": "summary",
                "summary": summary,
                "keep_from_call": keep_from_call,
                "trigger": trigger,
                "input_tokens": input_tokens,
                "window_tokens": window_tokens,
                "usage": usage_json(usage),
            });
            record(log, bus, kinds::CONTEXT_REDUCED, payload.clone(), true)?;
            reductions.push(payload);
        }
        TurnEvent::CheckpointCreated {
            checkpoint_id,
            commit,
            files,
            bytes,
        } => {
            record(
                log,
                bus,
                kinds::CHECKPOINT_CREATED,
                json!({
                    "turn_id": turn_id,
                    "checkpoint_id": checkpoint_id,
                    "commit": commit,
                    "files": files,
                    "bytes": bytes,
                }),
                true,
            )?;
        }
        TurnEvent::PolicyDecided {
            call_id,
            tool,
            decision,
            reason,
        } => {
            record(
                log,
                bus,
                kinds::POLICY_DECISION,
                json!({
                    "turn_id": turn_id,
                    "call_id": call_id,
                    "tool": tool,
                    "decision": decision,
                    "reason": reason,
                }),
                true,
            )?;
        }
        TurnEvent::Note {
            source,
            message,
            images,
        } => {
            let mut payload = json!({
                "turn_id": turn_id,
                "source": source,
                "message": message,
            });
            if !images.is_empty() {
                payload["images"] = json!(images);
            }
            // Durable: the text is part of the model-visible conversation.
            record(log, bus, kinds::CONTEXT_NOTE, payload.clone(), true)?;
            transcript.apply(kinds::CONTEXT_NOTE, &payload, steps);
        }
        TurnEvent::ModelCall {
            step,
            model,
            usage,
            cached_input_tokens,
            text,
            tool_calls,
            thought,
            finish_reason,
            settings,
        } => {
            let calls: Vec<Value> = tool_calls
                .iter()
                .map(|call| {
                    let mut logged =
                        json!({"id": call.id, "name": call.name, "arguments": call.arguments});
                    if let Some(extra) = &call.extra {
                        logged["extra_content"] = extra.clone();
                    }
                    logged
                })
                .collect();
            let mut payload = json!({
                "turn_id": turn_id,
                "step": step,
                "usage": usage_json(usage),
                "cached_input_tokens": cached_input_tokens,
                "text": text,
                "tool_calls": calls,
            });
            if let Some(model) = model {
                payload["model"] = json!(model);
            }
            if let Some(thought) = thought {
                payload["thinking"] = crate::history::thinking_json(&thought);
            }
            if let Some(reason) = finish_reason {
                payload["finish_reason"] = json!(reason);
            }
            if let Some(settings) = settings {
                payload["settings"] = settings;
            }
            // Durable: the step is part of the model-visible conversation.
            record(log, bus, kinds::MODEL_CALL, payload.clone(), true)?;
            transcript.apply(kinds::MODEL_CALL, &payload, steps);
        }
    }
    Ok(())
}

// The terminal record needs the log, the fan-out, the history and the turn
// result; grouping them would only move the same fields into a one-use struct.
#[allow(clippy::too_many_arguments)]
async fn close_turn(
    log: &mut SessionLog,
    bus: &EventBus,
    history: &mut Vec<TurnMessage>,
    turn: &mut RunningTurn,
    status: TurnStatus,
    reason: &str,
    message: &str,
    usage: TokenUsage,
) -> Result<(), CoreError> {
    if !turn.task.is_finished() {
        turn.child.cancel();
        match tokio::time::timeout(turn.cancel_grace, &mut turn.task).await {
            Ok(_) => {}
            Err(_) => {
                turn.task.abort();
                let _ = (&mut turn.task).await;
            }
        }
    }

    // The provider sends item events before its completion signal, but the
    // biased select can observe completion (or a deadline) while events still
    // sit in the channel. Drain them before the terminal event so no output
    // that preceded the result is lost from the transcript.
    while let Ok(event) = turn.events.try_recv() {
        record_turn_event(
            log,
            bus,
            &turn.turn_id,
            event,
            &mut turn.transcript,
            &mut turn.steps,
            &mut turn.reductions,
        )?;
    }

    match status {
        TurnStatus::Completed => {
            record(
                log,
                bus,
                kinds::TURN_COMPLETED,
                json!({
                    "turn_id": turn.turn_id,
                    "message": message,
                    "usage": usage_json(usage),
                }),
                true,
            )?;
        }
        TurnStatus::Failed => {
            record(
                log,
                bus,
                kinds::TURN_FAILED,
                json!({
                    "turn_id": turn.turn_id,
                    "reason": reason,
                    "error": message,
                }),
                true,
            )?;
        }
        TurnStatus::Cancelled => {
            record(
                log,
                bus,
                kinds::TURN_CANCELLED,
                json!({
                    "turn_id": turn.turn_id,
                    "reason": reason,
                }),
                true,
            )?;
        }
    }
    // The turn's tool steps join the history whatever the outcome, as they do
    // when the log is replayed; a text-only turn adds its reply.
    let steps_logged = !turn.steps.is_empty() || turn.transcript.has_steps();
    history.append(&mut turn.steps);
    for payload in turn.reductions.drain(..) {
        turn.transcript
            .apply(kinds::CONTEXT_REDUCED, &payload, history);
    }
    if status == TurnStatus::Completed && !steps_logged {
        history.push(TurnMessage::assistant(message));
    }
    Ok(())
}

fn record(
    log: &mut SessionLog,
    bus: &EventBus,
    kind: &str,
    payload: Value,
    durable: bool,
) -> Result<Arc<EventEnvelope>, CoreError> {
    // The log keeps a large payload in its blob store; whoever is listening
    // gets the payload itself, since it cannot follow the reference.
    let full = payload.clone();
    let mut event = if durable {
        log.append_committed(kind, payload)?
    } else {
        log.append(kind, payload)?
    };
    if event.is_offloaded() {
        event.payload = full;
        event.blobs.clear();
    }
    let event = Arc::new(event);
    bus.publish(event.clone());
    Ok(event)
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

fn usage_json(usage: TokenUsage) -> Value {
    json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.total(),
    })
}

fn usage_from_payload(payload: Option<&Value>) -> TokenUsage {
    let Some(usage) = payload else {
        return TokenUsage::default();
    };
    TokenUsage {
        input_tokens: usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }
}

/// Final state of one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStatus {
    Completed,
    Failed,
    Cancelled,
}

/// Result of waiting for one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub turn_id: String,
    pub status: TurnStatus,
    pub message: String,
    pub usage: TokenUsage,
}

/// Handle to one accepted turn.
pub struct TurnHandle {
    turn_id: String,
    stream: EventStream,
}

impl TurnHandle {
    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }

    /// Waits for the terminal `turn.*` event of this turn.
    pub async fn wait(mut self) -> Result<TurnSummary, CoreError> {
        loop {
            let event = self.stream.next().await?;
            if event.kind == kinds::SESSION_ENDED {
                return Err(CoreError::ActorStopped);
            }
            if event.payload.get("turn_id").and_then(Value::as_str) != Some(self.turn_id.as_str()) {
                continue;
            }
            match event.kind.as_str() {
                kinds::TURN_COMPLETED => {
                    return Ok(TurnSummary {
                        turn_id: self.turn_id,
                        status: TurnStatus::Completed,
                        message: event
                            .payload
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        usage: usage_from_payload(event.payload.get("usage")),
                    });
                }
                kinds::TURN_FAILED => {
                    return Ok(TurnSummary {
                        turn_id: self.turn_id,
                        status: TurnStatus::Failed,
                        message: event
                            .payload
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("turn failed")
                            .to_string(),
                        usage: TokenUsage::default(),
                    });
                }
                kinds::TURN_CANCELLED => {
                    return Ok(TurnSummary {
                        turn_id: self.turn_id,
                        status: TurnStatus::Cancelled,
                        message: event
                            .payload
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("cancelled")
                            .to_string(),
                        usage: TokenUsage::default(),
                    });
                }
                _ => {}
            }
        }
    }
}
