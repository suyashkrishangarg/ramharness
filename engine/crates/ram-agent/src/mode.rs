//! A session's mode, switchable while it runs: plan mode and the permission
//! mode. A client changes it between turns (`session/mode` in `serve`); the
//! next turn reads it, and the model is told of the change by a logged note,
//! so a replayed session sees exactly what the live one saw.

use std::sync::Arc;
use std::sync::Mutex;

use ram_policy::PermissionMode;
use ram_policy::PolicyEngine;

/// Builds the policy for a permission mode: `None` means no mode (the
/// sandbox and the settings rules alone).
pub type PolicyFactory =
    Box<dyn Fn(Option<PermissionMode>) -> Result<Option<Arc<PolicyEngine>>, String> + Send + Sync>;

/// What a session may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    /// Read and reply with a plan; change nothing.
    pub plan: bool,
    /// The permission mode; `None` lets the sandbox be the only boundary.
    pub permission: Option<PermissionMode>,
}

impl Mode {
    /// How permissive the permission mode is: a client may not raise it
    /// above what the server was started with.
    fn rank(permission: Option<PermissionMode>) -> u8 {
        match permission {
            Some(PermissionMode::ReadOnly) => 0,
            Some(PermissionMode::WorkspaceWrite) => 1,
            Some(PermissionMode::DangerFullAccess) => 2,
            None => 3,
        }
    }

    /// Whether `self`'s permission mode is no more permissive than `cap`'s.
    pub fn within(self, cap: Option<PermissionMode>) -> bool {
        Self::rank(self.permission) <= Self::rank(cap)
    }

    /// Whether the session works outside the sandbox: full access, once
    /// there is no plan left to approve.
    pub fn is_full_access(self) -> bool {
        self.permission == Some(PermissionMode::DangerFullAccess) && !self.plan
    }

    /// The name a client knows a permission mode by.
    pub fn permission_name(permission: Option<PermissionMode>) -> &'static str {
        permission.map_or("sandbox-only", PermissionMode::as_str)
    }

    /// The note that tells the model about this mode. Its first line is
    /// fixed, so [`Mode::from_note`] reads it back from the log.
    pub fn note(self) -> String {
        let mut text = format!(
            "{NOTE_PREFIX}plan mode {}, permissions {}.",
            if self.plan { "on" } else { "off" },
            Self::permission_name(self.permission)
        );
        text.push_str(if self.plan {
            "\nPlan the work, do not do it: read and search, run only read-only commands, and \
             reply with the plan. Edits are refused."
        } else {
            "\nPlan mode is off: carry the work out; edits and commands are allowed again, \
             subject to the permissions."
        });
        match self.permission {
            Some(PermissionMode::ReadOnly) => text.push_str(
                "\nRead-only: writes and commands that change things need the user's approval.",
            ),
            Some(PermissionMode::WorkspaceWrite) => text.push_str(
                "\nWorkspace-write: edits in the workspace run; other commands need approval.",
            ),
            Some(PermissionMode::DangerFullAccess) if !self.plan => text.push_str(
                "\nFull access: there is no sandbox. Commands run as the user on their real \
                 computer, the file tools take any path on it, and the internet is on. This \
                 replaces what you were told about working only in the workspace.",
            ),
            Some(PermissionMode::DangerFullAccess) | None => {}
        }
        text
    }

    /// The mode a [`Mode::note`] describes.
    pub fn from_note(text: &str) -> Option<Self> {
        let line = text.lines().next()?.strip_prefix(NOTE_PREFIX)?;
        let rest = line.strip_prefix("plan mode ")?;
        let (plan, rest) = if let Some(rest) = rest.strip_prefix("on, ") {
            (true, rest)
        } else {
            (false, rest.strip_prefix("off, ")?)
        };
        let name = rest.strip_prefix("permissions ")?.strip_suffix('.')?;
        let permission = match name {
            "sandbox-only" => None,
            other => Some(PermissionMode::parse(other)?),
        };
        Some(Self { plan, permission })
    }
}

/// The note's `source` in the log.
pub const NOTE_SOURCE: &str = "mode";

const NOTE_PREFIX: &str = "The user changed this session's mode: ";

struct State {
    mode: Mode,
    /// The mode the model was last told of; a turn that starts in another
    /// mode logs a note first.
    told: Mode,
    policy: Option<Arc<PolicyEngine>>,
    factory: Option<PolicyFactory>,
    /// Session permission entries (`allow`, `Bash(npm test)`) a hook's
    /// `updatedPermissions` added, and the rules they stand for.
    session_entries: Vec<(String, String)>,
    session_rules: Vec<ram_policy::rule::Rule>,
    /// `policy` with the session rules, built once per change.
    merged: Option<Arc<PolicyEngine>>,
}

impl State {
    fn effective(&mut self) -> Option<Arc<PolicyEngine>> {
        if self.session_rules.is_empty() {
            return self.policy.clone();
        }
        if self.merged.is_none() {
            self.merged = self
                .policy
                .as_ref()
                .map(|policy| Arc::new(policy.with_added_rules(self.session_rules.clone())));
        }
        self.merged.clone()
    }
}

/// The session's current mode, shared by the loop and its controller.
pub struct ModeSwitch {
    state: Mutex<State>,
    listener: std::sync::OnceLock<Listener>,
}

/// Told of every change of mode, whoever made it.
type Listener = Box<dyn Fn(Mode) + Send + Sync>;

impl std::fmt::Debug for ModeSwitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        f.debug_struct("ModeSwitch")
            .field("mode", &state.mode)
            .field("told", &state.told)
            .finish_non_exhaustive()
    }
}

impl Default for ModeSwitch {
    fn default() -> Self {
        Self::new(Mode::default(), None)
    }
}

impl ModeSwitch {
    /// A switch in `mode` with its policy already built.
    pub fn new(mode: Mode, policy: Option<Arc<PolicyEngine>>) -> Self {
        Self {
            state: Mutex::new(State {
                mode,
                told: mode,
                policy,
                factory: None,
                session_entries: Vec::new(),
                session_rules: Vec::new(),
                merged: None,
            }),
            listener: std::sync::OnceLock::new(),
        }
    }

    /// Calls `listener` after every change: a client's, an approved plan's
    /// or a hook's. The first one set stays.
    pub fn on_change(&self, listener: impl Fn(Mode) + Send + Sync + 'static) {
        let _ = self.listener.set(Box::new(listener));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Sets the starting mode, its policy and how to build the policy of
    /// another mode. `told` is the mode the log last stated, when a resumed
    /// session's log says one; the first turn notes any difference.
    pub fn install(
        &self,
        mode: Mode,
        policy: Option<Arc<PolicyEngine>>,
        factory: PolicyFactory,
        told: Option<Mode>,
    ) {
        let mut state = self.lock();
        state.mode = mode;
        // The prompt describes the sandbox, so a session that starts in full
        // access is told there is none.
        state.told = told.unwrap_or(if mode.is_full_access() {
            Mode::default()
        } else {
            mode
        });
        state.policy = policy;
        state.merged = None;
        state.factory = Some(factory);
    }

    /// The session permission entries, as `(behavior, entry)`.
    pub fn session_entries(&self) -> Vec<(String, String)> {
        self.lock().session_entries.clone()
    }

    /// Replaces the session permission entries and their rules; they apply
    /// from the next turn, in every permission mode.
    pub fn set_session_rules(
        &self,
        entries: Vec<(String, String)>,
        rules: Vec<ram_policy::rule::Rule>,
    ) {
        let mut state = self.lock();
        state.session_entries = entries;
        state.session_rules = rules;
        state.merged = None;
    }

    pub fn mode(&self) -> Mode {
        self.lock().mode
    }

    /// Switches to `mode` from the next turn on. The policy is built first,
    /// so a mode that cannot be built (one a managed policy forbids)
    /// changes nothing.
    pub fn set(&self, mode: Mode) -> Result<(), String> {
        let mut state = self.lock();
        if state.mode.permission != mode.permission {
            let policy = match &state.factory {
                Some(factory) => factory(mode.permission)?,
                None if mode.permission.is_none() => None,
                None => return Err("this session cannot change its permission mode".to_string()),
            };
            state.policy = policy;
            state.merged = None;
        }
        let changed = state.mode != mode;
        state.mode = mode;
        drop(state);
        if changed && let Some(listener) = self.listener.get() {
            listener(mode);
        }
        Ok(())
    }

    /// What a starting turn runs with: its mode, the policy, and the note
    /// to log first when the mode changed since the model was last told.
    pub(crate) fn begin_turn(&self) -> (Mode, Option<Arc<PolicyEngine>>, Option<String>) {
        let mut state = self.lock();
        let note = (state.mode != state.told).then(|| state.mode.note());
        (state.mode, state.effective(), note)
    }

    /// Records that the model was told of `mode` (logged in a note).
    pub(crate) fn told(&self, mode: Mode) {
        self.lock().told = mode;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reads_back_as_its_mode() {
        for plan in [false, true] {
            for permission in [
                None,
                Some(PermissionMode::ReadOnly),
                Some(PermissionMode::WorkspaceWrite),
                Some(PermissionMode::DangerFullAccess),
            ] {
                let mode = Mode { plan, permission };
                assert_eq!(Mode::from_note(&mode.note()), Some(mode));
            }
        }
        assert_eq!(Mode::from_note("Plan mode is on"), None);
    }

    #[test]
    fn a_session_that_starts_in_full_access_is_told_there_is_no_sandbox() {
        let start = |plan| {
            let switch = ModeSwitch::default();
            let mode = Mode {
                plan,
                permission: Some(PermissionMode::DangerFullAccess),
            };
            switch.install(mode, None, Box::new(|_| Ok(None)), None);
            switch.begin_turn().2
        };
        assert!(start(false).unwrap().contains("there is no sandbox"));
        assert_eq!(start(true), None, "a plan is made inside the sandbox");
    }

    #[test]
    fn a_client_cannot_raise_the_permissions() {
        let read_only = Mode {
            plan: false,
            permission: Some(PermissionMode::ReadOnly),
        };
        let open = Mode::default();
        assert!(read_only.within(Some(PermissionMode::WorkspaceWrite)));
        assert!(!open.within(Some(PermissionMode::WorkspaceWrite)));
        assert!(open.within(None));
    }

    #[test]
    fn a_turn_notes_only_a_real_change() {
        let switch = ModeSwitch::default();
        assert_eq!(switch.begin_turn().2, None);
        switch
            .set(Mode {
                plan: true,
                permission: None,
            })
            .unwrap();
        switch.set(Mode::default()).unwrap();
        assert_eq!(switch.begin_turn().2, None, "back where it was: no note");
        switch
            .set(Mode {
                plan: true,
                permission: None,
            })
            .unwrap();
        let (mode, _, note) = switch.begin_turn();
        assert!(mode.plan);
        assert!(note.unwrap().contains("plan mode on"));
        switch.told(mode);
        assert_eq!(switch.begin_turn().2, None);
        assert!(
            switch
                .set(Mode {
                    plan: false,
                    permission: Some(PermissionMode::ReadOnly)
                })
                .is_err(),
            "no factory: the permission mode is fixed"
        );
    }

    #[test]
    fn a_change_is_told_once_and_only_when_it_is_one() {
        let switch = ModeSwitch::default();
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        switch.on_change(move |mode| log.lock().expect("log").push(mode.plan));
        let planning = Mode {
            plan: true,
            permission: None,
        };
        switch.set(planning).expect("plan on");
        switch.set(planning).expect("the same again");
        switch.set(Mode::default()).expect("plan off");
        assert_eq!(*seen.lock().expect("log"), [true, false]);
    }
}
