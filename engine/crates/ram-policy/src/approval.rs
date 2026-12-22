//! The approval state machine.
//!
//! One approval has exactly one resolution. The first client to resolve it
//! wins; every later client receives [`ApprovalError::AlreadyResolved`] with
//! the winning outcome. A waiter blocks until a client resolves the approval
//! or the request's timeout elapses. A timeout is recorded as `TimedOut` and
//! fails closed: a late approval cannot flip it.
//!
//! An approval may carry edited arguments. The caller must prepare the call
//! again with the edited JSON so path confinement, protected paths and the
//! sandbox policy are re-checked before anything executes.

use std::collections::HashMap;
use std::fmt;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// How long a client has to answer an approval before it fails closed.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A unique approval identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ApprovalId(u64);

impl ApprovalId {
    pub const fn from_u64(id: u64) -> Self {
        Self(id)
    }

    pub fn next() -> Self {
        Self(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ApprovalId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "approval-{}", self.0)
    }
}

/// What the client is asked to approve.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    pub call_id: String,
    pub tool: String,
    pub summary: String,
    pub arguments: Value,
    pub timeout: Duration,
}

impl ApprovalRequest {
    pub fn new(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        summary: impl Into<String>,
        arguments: Value,
        timeout: Duration,
    ) -> Self {
        Self {
            id: ApprovalId::next(),
            call_id: call_id.into(),
            tool: tool.into(),
            summary: summary.into(),
            arguments,
            timeout,
        }
    }

    pub fn with_default_timeout(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        summary: impl Into<String>,
        arguments: Value,
    ) -> Self {
        Self::new(call_id, tool, summary, arguments, DEFAULT_APPROVAL_TIMEOUT)
    }
}

/// A client's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Approve the call, optionally replacing its JSON arguments.
    Approve {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arguments: Option<Value>,
    },
    /// Deny the call with an optional reason.
    Deny {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl ApprovalDecision {
    pub fn approve() -> Self {
        Self::Approve { arguments: None }
    }

    pub fn approve_with(arguments: Value) -> Self {
        Self::Approve {
            arguments: Some(arguments),
        }
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: Some(reason.into()),
        }
    }

    pub fn deny_without_reason() -> Self {
        Self::Deny { reason: None }
    }
}

/// The single resolution of an approval.
#[derive(Debug, Clone, PartialEq)]
pub enum ApprovalOutcome {
    Approved {
        /// The arguments the call must run with. This is the edited value when
        /// the client supplied one, otherwise the original arguments.
        arguments: Value,
        /// True when the client replaced the arguments.
        edited: bool,
        client: String,
    },
    Denied {
        reason: Option<String>,
        client: String,
    },
    /// The deadline passed with no answer. This is a denial.
    TimedOut,
    /// The session or the call was cancelled.
    Cancelled,
}

impl ApprovalOutcome {
    pub fn is_approved(&self) -> bool {
        matches!(self, Self::Approved { .. })
    }

    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Denied { .. } | Self::TimedOut | Self::Cancelled)
    }

    pub fn approved_arguments(&self) -> Option<&Value> {
        match self {
            Self::Approved { arguments, .. } => Some(arguments),
            _ => None,
        }
    }

    pub fn client(&self) -> Option<&str> {
        match self {
            Self::Approved { client, .. } | Self::Denied { client, .. } => Some(client),
            Self::TimedOut | Self::Cancelled => None,
        }
    }
}

/// Why an approval call failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ApprovalError {
    #[error("approval {id} is unknown")]
    Unknown { id: ApprovalId },
    #[error("approval {id} was already resolved: {outcome:?}")]
    AlreadyResolved {
        id: ApprovalId,
        outcome: ApprovalOutcome,
    },
    #[error("approval {id} is already registered")]
    Duplicate { id: ApprovalId },
    #[error("the client that answers approvals is gone")]
    Closed,
    #[error("the approval registry lock is poisoned")]
    Poisoned,
}

/// In-memory approval registry.
///
/// The registry is shared by every connected client. It holds no session
/// state beyond the pending approvals, so a restart simply drops them; the
/// caller must treat a missing approval as denied.
#[derive(Debug, Default)]
pub struct ApprovalRegistry {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    entries: HashMap<ApprovalId, Entry>,
    /// Nobody is left to answer.
    closed: bool,
}

#[derive(Debug)]
struct Entry {
    request: ApprovalRequest,
    deadline: Instant,
    resolution: Option<ApprovalOutcome>,
}

impl ApprovalRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a request and returns its id.
    pub fn register(&self, request: ApprovalRequest) -> Result<ApprovalId, ApprovalError> {
        let id = request.id;
        let deadline = Instant::now() + request.timeout;
        let mut state = self.state.lock().map_err(|_| ApprovalError::Poisoned)?;
        if state.closed {
            return Err(ApprovalError::Closed);
        }
        if state.entries.contains_key(&id) {
            return Err(ApprovalError::Duplicate { id });
        }
        state.entries.insert(
            id,
            Entry {
                request,
                deadline,
                resolution: None,
            },
        );
        Ok(id)
    }

    /// Resolves a pending approval. The first client wins.
    pub fn resolve(
        &self,
        id: ApprovalId,
        client: impl Into<String>,
        decision: ApprovalDecision,
    ) -> Result<ApprovalOutcome, ApprovalError> {
        let client = client.into();
        let mut state = self.state.lock().map_err(|_| ApprovalError::Poisoned)?;
        let now = Instant::now();
        let entry = state
            .entries
            .get_mut(&id)
            .ok_or(ApprovalError::Unknown { id })?;
        if let Some(outcome) = &entry.resolution {
            return Err(ApprovalError::AlreadyResolved {
                id,
                outcome: outcome.clone(),
            });
        }
        if now >= entry.deadline {
            let outcome = ApprovalOutcome::TimedOut;
            entry.resolution = Some(outcome.clone());
            self.changed.notify_all();
            return Err(ApprovalError::AlreadyResolved { id, outcome });
        }

        let outcome = match decision {
            ApprovalDecision::Approve { arguments } => {
                let edited = arguments
                    .as_ref()
                    .is_some_and(|candidate| candidate != &entry.request.arguments);
                let arguments = arguments.unwrap_or_else(|| entry.request.arguments.clone());
                ApprovalOutcome::Approved {
                    arguments,
                    edited,
                    client,
                }
            }
            ApprovalDecision::Deny { reason } => ApprovalOutcome::Denied { reason, client },
        };
        entry.resolution = Some(outcome.clone());
        self.changed.notify_all();
        Ok(outcome)
    }

    /// Blocks until the approval is resolved or its deadline passes.
    ///
    /// A timeout is recorded so a later approval cannot change the answer.
    pub fn wait(&self, id: ApprovalId) -> Result<ApprovalOutcome, ApprovalError> {
        let mut state = self.state.lock().map_err(|_| ApprovalError::Poisoned)?;
        loop {
            let now = Instant::now();
            let (resolution, deadline) = {
                let entry = state
                    .entries
                    .get(&id)
                    .ok_or(ApprovalError::Unknown { id })?;
                (entry.resolution.clone(), entry.deadline)
            };
            if let Some(outcome) = resolution {
                return Ok(outcome);
            }
            if now >= deadline {
                let outcome = ApprovalOutcome::TimedOut;
                if let Some(entry) = state.entries.get_mut(&id) {
                    entry.resolution = Some(outcome.clone());
                }
                self.changed.notify_all();
                return Ok(outcome);
            }
            let remaining = deadline.saturating_duration_since(now);
            let (next, _) = self
                .changed
                .wait_timeout(state, remaining)
                .map_err(|_| ApprovalError::Poisoned)?;
            state = next;
        }
    }

    /// Cancels every pending approval and refuses new ones, for when the
    /// client that answers them is gone. Waiting out the timeout would keep
    /// the process alive for as long as that is.
    pub fn close(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.closed = true;
        for entry in state.entries.values_mut() {
            entry.resolution.get_or_insert(ApprovalOutcome::Cancelled);
        }
        self.changed.notify_all();
    }

    /// Cancels a pending approval, waking every waiter.
    pub fn cancel(&self, id: ApprovalId) -> Result<ApprovalOutcome, ApprovalError> {
        let mut state = self.state.lock().map_err(|_| ApprovalError::Poisoned)?;
        let entry = state
            .entries
            .get_mut(&id)
            .ok_or(ApprovalError::Unknown { id })?;
        if let Some(outcome) = &entry.resolution {
            return Err(ApprovalError::AlreadyResolved {
                id,
                outcome: outcome.clone(),
            });
        }
        let outcome = ApprovalOutcome::Cancelled;
        entry.resolution = Some(outcome.clone());
        self.changed.notify_all();
        Ok(outcome)
    }

    /// Every unresolved, unexpired request, in id order.
    ///
    /// An expired request is transitioned to `TimedOut` here even when no
    /// waiter is blocked, so a client cannot list and then approve a stale
    /// prompt.
    pub fn pending(&self) -> Result<Vec<ApprovalRequest>, ApprovalError> {
        let mut state = self.state.lock().map_err(|_| ApprovalError::Poisoned)?;
        let now = Instant::now();
        let mut expired = false;
        let mut requests = Vec::new();
        for entry in state.entries.values_mut() {
            if entry.resolution.is_some() {
                continue;
            }
            if now >= entry.deadline {
                entry.resolution = Some(ApprovalOutcome::TimedOut);
                expired = true;
                continue;
            }
            requests.push(entry.request.clone());
        }
        if expired {
            self.changed.notify_all();
        }
        requests.sort_by_key(|request| request.id);
        Ok(requests)
    }

    /// Removes a resolved entry. The caller calls this once it has consumed
    /// the outcome, so the registry does not grow without bound.
    pub fn forget(&self, id: ApprovalId) -> Option<ApprovalOutcome> {
        let mut state = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.entries.remove(&id).and_then(|entry| entry.resolution)
    }

    pub fn len(&self) -> usize {
        match self.state.lock() {
            Ok(state) => state.entries.len(),
            Err(poisoned) => poisoned.into_inner().entries.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Barrier;
    use std::thread;

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn request(timeout: Duration) -> ApprovalRequest {
        ApprovalRequest::new(
            "call-1",
            "bash",
            "run `cargo test`",
            json!({ "command": "cargo test" }),
            timeout,
        )
    }

    #[test]
    fn an_approval_returns_the_original_arguments() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");

        let outcome = registry
            .resolve(id, "client-a", ApprovalDecision::approve())
            .expect("resolve");

        assert_eq!(
            outcome,
            ApprovalOutcome::Approved {
                arguments: json!({ "command": "cargo test" }),
                edited: false,
                client: "client-a".to_string(),
            }
        );
        assert!(outcome.is_approved());
    }

    #[test]
    fn an_approval_can_replace_the_arguments() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");

        let outcome = registry
            .resolve(
                id,
                "client-a",
                ApprovalDecision::approve_with(json!({ "command": "cargo test --lib" })),
            )
            .expect("resolve");

        assert_eq!(
            outcome.approved_arguments(),
            Some(&json!({ "command": "cargo test --lib" }))
        );
        assert!(matches!(
            outcome,
            ApprovalOutcome::Approved { edited: true, .. }
        ));
    }

    #[test]
    fn a_denial_returns_the_reason() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");

        let outcome = registry
            .resolve(id, "client-a", ApprovalDecision::deny("not now"))
            .expect("resolve");

        assert_eq!(
            outcome,
            ApprovalOutcome::Denied {
                reason: Some("not now".to_string()),
                client: "client-a".to_string(),
            }
        );
        assert!(outcome.is_denied());
    }

    #[test]
    fn a_timeout_fails_closed() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_millis(30)))
            .expect("register");

        let outcome = registry.wait(id).expect("wait");

        assert_eq!(outcome, ApprovalOutcome::TimedOut);
        assert!(outcome.is_denied());
        assert_eq!(
            registry.resolve(id, "late-client", ApprovalDecision::approve()),
            Err(ApprovalError::AlreadyResolved {
                id,
                outcome: ApprovalOutcome::TimedOut,
            })
        );
    }

    #[test]
    fn resolving_after_the_deadline_is_rejected_even_without_a_waiter() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_millis(20)))
            .expect("register");
        thread::sleep(Duration::from_millis(60));

        let error = registry
            .resolve(id, "late-client", ApprovalDecision::approve())
            .expect_err("the deadline passed");

        assert_eq!(
            error,
            ApprovalError::AlreadyResolved {
                id,
                outcome: ApprovalOutcome::TimedOut,
            }
        );
    }

    #[test]
    fn two_clients_resolve_one_approval_once() {
        let registry = Arc::new(ApprovalRegistry::new());
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        let barrier = Arc::new(Barrier::new(3));

        let mut handles = Vec::new();
        for client in ["client-a", "client-b"] {
            let registry = Arc::clone(&registry);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                registry.resolve(id, client, ApprovalDecision::approve())
            }));
        }
        barrier.wait();

        let mut winners = 0usize;
        let mut losers = 0usize;
        for handle in handles {
            match handle.join().expect("client") {
                Ok(_) => winners += 1,
                Err(ApprovalError::AlreadyResolved { .. }) => losers += 1,
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }

        assert_eq!(winners, 1);
        assert_eq!(losers, 1);
        assert!(registry.wait(id).expect("wait").is_approved());
    }

    #[test]
    fn a_waiter_wakes_when_a_client_resolves() {
        let registry = Arc::new(ApprovalRegistry::new());
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        let waiter = {
            let registry = Arc::clone(&registry);
            thread::spawn(move || registry.wait(id))
        };
        thread::sleep(Duration::from_millis(30));
        registry
            .resolve(id, "client-a", ApprovalDecision::deny_without_reason())
            .expect("resolve");

        let outcome = waiter.join().expect("waiter").expect("wait");
        assert_eq!(
            outcome,
            ApprovalOutcome::Denied {
                reason: None,
                client: "client-a".to_string(),
            }
        );
    }

    #[test]
    fn a_cancelled_approval_wakes_a_waiter_and_is_denied() {
        let registry = Arc::new(ApprovalRegistry::new());
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        let waiter = {
            let registry = Arc::clone(&registry);
            thread::spawn(move || registry.wait(id))
        };
        thread::sleep(Duration::from_millis(30));
        registry.cancel(id).expect("cancel");

        let outcome = waiter.join().expect("waiter").expect("wait");
        assert_eq!(outcome, ApprovalOutcome::Cancelled);
        assert!(outcome.is_denied());
    }

    #[test]
    fn unknown_approvals_are_rejected() {
        let registry = ApprovalRegistry::new();
        let id = ApprovalId::next();
        assert_eq!(
            registry.resolve(id, "client-a", ApprovalDecision::approve()),
            Err(ApprovalError::Unknown { id })
        );
        assert_eq!(registry.wait(id), Err(ApprovalError::Unknown { id }));
    }

    #[test]
    fn pending_lists_only_unresolved_requests() {
        let registry = ApprovalRegistry::new();
        let first = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        let second = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        registry
            .resolve(first, "client-a", ApprovalDecision::approve())
            .expect("resolve");

        let pending = registry.pending().expect("pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, second);
    }

    #[test]
    fn pending_excludes_an_expired_request() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_millis(20)))
            .expect("register");
        thread::sleep(Duration::from_millis(60));

        assert!(registry.pending().expect("pending").is_empty());
        assert_eq!(
            registry.resolve(id, "late-client", ApprovalDecision::approve()),
            Err(ApprovalError::AlreadyResolved {
                id,
                outcome: ApprovalOutcome::TimedOut,
            })
        );
    }

    #[test]
    fn forget_removes_a_resolved_entry() {
        let registry = ApprovalRegistry::new();
        let id = registry
            .register(request(Duration::from_secs(5)))
            .expect("register");
        registry
            .resolve(id, "client-a", ApprovalDecision::approve())
            .expect("resolve");

        assert!(registry.forget(id).is_some());
        assert!(registry.is_empty());
        assert_eq!(registry.wait(id), Err(ApprovalError::Unknown { id }));
    }

    #[test]
    fn decisions_round_trip_through_json() {
        let approve = ApprovalDecision::approve_with(json!({ "command": "cargo test" }));
        let value = serde_json::to_value(&approve).expect("serialize");
        assert_eq!(value["decision"], "approve");
        let parsed: ApprovalDecision = serde_json::from_value(value).expect("deserialize");
        assert_eq!(parsed, approve);

        let deny = ApprovalDecision::deny("no");
        let value = serde_json::to_value(&deny).expect("serialize");
        assert_eq!(value["decision"], "deny");
        let parsed: ApprovalDecision = serde_json::from_value(value).expect("deserialize");
        assert_eq!(parsed, deny);
    }
}
