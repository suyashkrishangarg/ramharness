//! `enter_worktree` and `exit_worktree`: a session moves into a git
//! worktree and back while it runs (ADR 0047).
//!
//! The session's tools, policy, hooks and checkpoints are all built for one
//! folder, so a move rebuilds them. The tool asks the loop to end its turn
//! after the step ([`TurnEnd`]); [`Relocating`], the session's provider, sees
//! the move, builds a fresh agent for the new folder and goes on with the
//! same turn there. Where the session works is kept beside its log, so a
//! resumed session opens in its worktree again.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::external::ToolClass;
use ram_agent::hooks::HookEvent;
use ram_agent::hooks::Hooks;
use ram_agent::model::ToolSchema;
use ram_agent::turn_end::TurnEnd;
use ram_core::CoreError;
use ram_core::provider::ProviderFuture;
use ram_core::provider::TokenUsage;
use ram_core::provider::TurnEventSender;
use ram_core::provider::TurnMessage;
use ram_core::provider::TurnOutcome;
use ram_core::provider::TurnProvider;
use ram_core::provider::TurnRequest;
use serde_json::Value;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::worktree::Worktree;

/// Where a session keeps the worktree it works in.
pub const WORKTREE_FILE: &str = "worktree.json";
pub const ENTER_TOOL: &str = "enter_worktree";
pub const EXIT_TOOL: &str = "exit_worktree";
/// Moves in one turn before the turn ends where it is.
const MAX_MOVES_PER_TURN: usize = 4;

/// Where one session works: its workspace, or a worktree it entered.
pub struct Place {
    original: PathBuf,
    parent: PathBuf,
    file: PathBuf,
    hooks: Hooks,
    end: Arc<TurnEnd>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    current: Option<Worktree>,
    moved: bool,
    /// Left with `remove`: deleted once the agent working in it is gone,
    /// since on Windows its open handles keep the folder.
    doomed: Option<Worktree>,
}

impl Place {
    /// The session in `original`, back in the worktree `file` names if that
    /// folder is still there. Worktrees are made in `parent`; `hooks` may
    /// make and remove them (`WorktreeCreate`, `WorktreeRemove`).
    pub fn new(original: PathBuf, parent: PathBuf, file: PathBuf, hooks: Hooks) -> Self {
        let current = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Worktree>(&text).ok())
            .filter(|tree| tree.workspace.is_dir());
        Self {
            original,
            parent,
            file,
            hooks,
            end: Arc::new(TurnEnd::default()),
            state: Mutex::new(State {
                current,
                moved: false,
                doomed: None,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The folder the session works in now.
    pub fn workspace(&self) -> PathBuf {
        self.lock()
            .current
            .as_ref()
            .map_or_else(|| self.original.clone(), |tree| tree.workspace.clone())
    }

    /// The worktree the session is in, if any.
    pub fn worktree(&self) -> Option<Worktree> {
        self.lock().current.clone()
    }

    /// What the loop checks to end its turn after a move.
    pub fn end(&self) -> Arc<TurnEnd> {
        self.end.clone()
    }

    /// Whether the session moved since the last call.
    pub fn take_moved(&self) -> bool {
        std::mem::take(&mut self.lock().moved)
    }

    /// Deletes the worktree left with `remove`, now that no agent works in
    /// it; returns a line for the model.
    pub async fn finish_removal(&self) -> Option<String> {
        let tree = self.lock().doomed.take()?;
        let path = json!({ "worktree_path": tree.path.to_string_lossy() });
        let shown = tree.path.display().to_string();
        if tree.by_hook() {
            let outcome = self.hooks.run(HookEvent::WorktreeRemove, None, path).await;
            return Some(match outcome.blocked {
                Some(reason) => {
                    format!("The WorktreeRemove hook failed ({reason}); {shown} may remain.")
                }
                None => format!("The worktree {shown} was removed."),
            });
        }
        let removed = tokio::task::spawn_blocking(move || tree.remove())
            .await
            .unwrap_or_else(|err| Err(err.to_string()));
        Some(match removed {
            Ok(()) => {
                if self.hooks.has(HookEvent::WorktreeRemove, None) {
                    self.hooks.run(HookEvent::WorktreeRemove, None, path).await;
                }
                format!("The worktree {shown} and its branch were removed.")
            }
            Err(err) => format!("The worktree {shown} was not fully removed: {err}"),
        })
    }

    fn settle(&self, current: Option<Worktree>, message: String) {
        let saved = match &current {
            Some(tree) => serde_json::to_string_pretty(tree)
                .map_err(|err| err.to_string())
                .and_then(|text| std::fs::write(&self.file, text).map_err(|err| err.to_string())),
            None => match std::fs::remove_file(&self.file) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
                _ => Ok(()),
            },
        };
        if let Err(err) = saved {
            eprintln!(
                "ramharness: {}: {err}; a resumed session may open in the wrong folder",
                self.file.display()
            );
        }
        let mut state = self.lock();
        state.current = current;
        state.moved = true;
        self.end.request(message);
    }

    async fn enter(&self, name: Option<String>) -> Result<String, String> {
        if let Some(tree) = self.worktree() {
            return Err(format!(
                "the session is already in the worktree {}: call {EXIT_TOOL} first",
                tree.path.display()
            ));
        }
        let name = match name.filter(|name| !name.trim().is_empty()) {
            Some(name) => name.trim().to_string(),
            None => format!("wt-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
        };
        if name.len() > 64
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(
                "invalid_arguments: `name` may hold only letters, digits, '-' and '_' (at most 64)"
                    .to_string(),
            );
        }
        let tree = crate::worktree::create_with_hooks(
            &self.hooks,
            self.original.clone(),
            self.parent.clone(),
            name,
        )
        .await?;
        let branch = if tree.branch.is_empty() {
            String::new()
        } else {
            format!(" on branch {}", tree.branch)
        };
        let reply = format!(
            "Created the worktree {}{branch} from HEAD; uncommitted changes in {} are not in it. \
             The session now works in {}: this turn goes on there after this step.",
            tree.path.display(),
            self.original.display(),
            tree.workspace.display()
        );
        let message = format!("[moved into the worktree {}]", tree.workspace.display());
        self.settle(Some(tree), message);
        Ok(reply)
    }

    async fn exit(&self, action: &str, discard: bool) -> Result<String, String> {
        let Some(tree) = self.worktree() else {
            return Err(format!(
                "no worktree to leave: {ENTER_TOOL} was not called in this session"
            ));
        };
        let back = format!("The session works in {} again.", self.original.display());
        match action {
            "keep" => {
                let branch = if tree.branch.is_empty() {
                    String::new()
                } else {
                    format!(" (branch {})", tree.branch)
                };
                let reply = format!(
                    "Left the worktree; it is kept at {}{branch}. {back}",
                    tree.path.display()
                );
                self.settle(None, format!("[left the worktree {}]", tree.path.display()));
                Ok(reply)
            }
            "remove" => {
                let probe = tree.clone();
                let changes = tokio::task::spawn_blocking(move || probe.changes())
                    .await
                    .unwrap_or_default();
                if !changes.is_empty() && !discard {
                    return Err(format!(
                        "the worktree has changes:\n{changes}\nPass discard_changes: true to remove it anyway, or use action \"keep\"."
                    ));
                }
                if tree.by_hook() && !self.hooks.has(HookEvent::WorktreeRemove, None) {
                    return Err(
                        "a WorktreeCreate hook made this worktree and no WorktreeRemove hook removes it: use action \"keep\""
                            .to_string(),
                    );
                }
                let reply = format!(
                    "The worktree {} is removed after this step. {back}",
                    tree.path.display()
                );
                let message = format!("[left the worktree {} to remove it]", tree.path.display());
                self.lock().doomed = Some(tree);
                self.settle(None, message);
                Ok(reply)
            }
            other => Err(format!(
                "invalid_arguments: action {other:?}: use \"keep\" or \"remove\""
            )),
        }
    }
}

/// The two tools, for the main agent of a session.
pub struct WorktreeTools {
    place: Arc<Place>,
}

impl WorktreeTools {
    pub fn new(place: Arc<Place>) -> Self {
        Self { place }
    }
}

fn enter_schema() -> ToolSchema {
    ToolSchema {
        name: ENTER_TOOL.to_string(),
        description: "Make a git worktree from HEAD on a new branch and move this session into it: \
                      from the next step every tool works there. Use it only when the user asks to \
                      work in a worktree, or to keep changes apart from their checkout. Uncommitted \
                      changes in the workspace are not in the worktree."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Letters, digits, '-' and '_'. Left out, one is made up."}
            },
            "additionalProperties": false
        }),
    }
}

fn exit_schema() -> ToolSchema {
    ToolSchema {
        name: EXIT_TOOL.to_string(),
        description: "Leave the worktree made with enter_worktree and work in the original workspace \
                      again. \"keep\" leaves the worktree and its branch on disk; \"remove\" deletes \
                      them, and refuses while there are uncommitted changes or new commits unless \
                      discard_changes is true."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["keep", "remove"]},
                "discard_changes": {"type": "boolean", "description": "With \"remove\": delete uncommitted changes and new commits too."}
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

impl ExternalTools for WorktreeTools {
    /// `exit_worktree` is offered only inside a worktree.
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let inside = self.place.worktree().is_some();
        Box::pin(async move {
            if inside {
                vec![enter_schema(), exit_schema()]
            } else {
                vec![enter_schema()]
            }
        })
    }

    fn handles(&self, name: &str) -> bool {
        matches!(name, ENTER_TOOL | EXIT_TOOL)
    }

    /// Both run git and change where the session writes.
    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        Some(ToolClass::Exec)
    }

    fn timeout(&self, _name: &str) -> Duration {
        Duration::from_secs(300)
    }

    fn ends_turn(&self, _name: &str) -> bool {
        true
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let place = self.place.clone();
        let name = name.to_string();
        Box::pin(async move {
            if name == ENTER_TOOL {
                let wanted = arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                place.enter(wanted).await
            } else {
                let action = arguments
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let discard = arguments
                    .get("discard_changes")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                place.exit(&action, discard).await
            }
        })
    }
}

/// Builds the session's agent for a folder.
pub type Rebuild = Arc<dyn Fn(&Path) -> Result<Arc<dyn TurnProvider>, String> + Send + Sync>;

/// A session's provider that follows it into and out of worktrees.
pub struct Relocating {
    name: String,
    place: Arc<Place>,
    current: Arc<Mutex<Arc<dyn TurnProvider>>>,
    rebuild: Rebuild,
}

impl Relocating {
    pub fn new(first: Arc<dyn TurnProvider>, place: Arc<Place>, rebuild: Rebuild) -> Self {
        Self {
            name: first.name().to_string(),
            place,
            current: Arc::new(Mutex::new(first)),
            rebuild,
        }
    }
}

fn lock_provider(
    current: &Mutex<Arc<dyn TurnProvider>>,
) -> std::sync::MutexGuard<'_, Arc<dyn TurnProvider>> {
    current
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs one part of a turn, passing its events on to the actor and keeping
/// the conversation they add, for the next part after a move.
async fn run_part(
    provider: &dyn TurnProvider,
    request: TurnRequest,
    events: &TurnEventSender,
    cancel: CancellationToken,
) -> Result<(Result<TurnOutcome, CoreError>, Vec<TurnMessage>), CoreError> {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(64);
    let mut transcript = ram_core::TranscriptBuilder::default();
    let mut steps = Vec::new();
    let turn = provider.run_turn(request, sender, cancel);
    tokio::pin!(turn);
    let outcome = loop {
        tokio::select! {
            biased;
            Some(event) = receiver.recv() => {
                transcript.apply_event(&event, &mut steps);
                events
                    .send(event)
                    .await
                    .map_err(|_| CoreError::Provider("the session stopped".to_string()))?;
            }
            outcome = &mut turn => break outcome,
        }
    };
    while let Ok(event) = receiver.try_recv() {
        transcript.apply_event(&event, &mut steps);
        events
            .send(event)
            .await
            .map_err(|_| CoreError::Provider("the session stopped".to_string()))?;
    }
    Ok((outcome, steps))
}

impl TurnProvider for Relocating {
    fn name(&self) -> &str {
        &self.name
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let current = self.current.clone();
        let place = self.place.clone();
        let rebuild = self.rebuild.clone();
        Box::pin(async move {
            let mut request = request;
            let mut usage = TokenUsage::default();
            let mut moves = 0;
            loop {
                let provider = lock_provider(&current).clone();
                let (outcome, steps) =
                    run_part(provider.as_ref(), request.clone(), &events, cancel.clone()).await?;
                let outcome = outcome?;
                usage.add(outcome.usage);
                if !place.take_moved() {
                    return Ok(TurnOutcome {
                        message: outcome.message,
                        usage,
                    });
                }
                let workspace = place.workspace();
                let folder = workspace.clone();
                let builder = rebuild.clone();
                let fresh = tokio::task::spawn_blocking(move || builder(&folder))
                    .await
                    .map_err(|err| CoreError::Provider(err.to_string()))?
                    .map_err(|reason| {
                        CoreError::Provider(format!(
                            "the session could not move to {}: {reason}",
                            workspace.display()
                        ))
                    })?;
                *lock_provider(&current) = fresh;
                // The old agent goes first: its handles keep the folder.
                drop(provider);
                let removal = place.finish_removal().await;
                moves += 1;
                if moves >= MAX_MOVES_PER_TURN {
                    return Ok(TurnOutcome {
                        message: outcome.message,
                        usage,
                    });
                }
                // The fresh agent sees the turn so far: the prompt and every
                // step, the move's own result included.
                let mut asked = TurnMessage::user(std::mem::take(&mut request.prompt));
                asked.images = std::mem::take(&mut request.images);
                request.history.push(asked);
                request.history.extend(steps);
                request.prompt = format!(
                    "[harness] The session moved and now works in {}; the tools work there now. \
                     Your steps so far are above: go on with the task from where you left off.",
                    workspace.display()
                );
                if let Some(removal) = removal {
                    request.prompt.push(' ');
                    request.prompt.push_str(&removal);
                }
            }
        })
    }

    fn session_ended(
        &self,
        reason: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        let provider = lock_provider(&self.current).clone();
        let reason = reason.to_string();
        Box::pin(async move { provider.session_ended(&reason).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }

    #[tokio::test]
    async fn a_resumed_session_opens_in_its_worktree_while_it_exists() {
        let temp = tempfile::tempdir().expect("tempdir");
        let work = temp.path().join("work");
        std::fs::create_dir_all(&work).expect("work");
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
        ] {
            git(&work, &args);
        }
        std::fs::write(work.join("a.txt"), "a\n").expect("seed");
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "seed"]);
        let file = temp.path().join(WORKTREE_FILE);
        let (hooks, _) = Hooks::discover(&work, None, false);
        let open = || {
            Place::new(
                work.clone(),
                temp.path().join("trees"),
                file.clone(),
                hooks.clone(),
            )
        };

        let place = open();
        place.enter(Some("one".to_string())).await.expect("enter");
        assert!(place.take_moved());
        assert!(place.end().take().is_some(), "the turn ends after the move");
        let tree = temp.path().join("trees").join("one");
        assert_eq!(place.workspace(), tree);
        assert!(place.enter(None).await.is_err(), "one worktree at a time");

        assert_eq!(open().workspace(), tree, "resumed in the worktree");
        std::fs::remove_dir_all(&tree).expect("remove");
        assert_eq!(open().workspace(), work, "its folder is gone");
    }
}
