//! Agent teams: the part the loop needs (ADR 0046).
//!
//! Every member of a team (the lead and each teammate) has an [`Inbox`].
//! Messages sent to a member wait there. While the member's turn runs, the
//! loop reads them before each step as one logged note, so the model sees
//! them and a resumed session has them.
//!
//! A lead whose teammates are still working does not end its turn when its
//! model gives a final answer. It waits for the next message, reads it, and
//! goes on, so `run` and `chat` alike see the team's work through. Esc
//! still interrupts.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// The most messages kept for one member; older ones are counted, not kept.
const MAX_LETTERS: usize = 200;

/// A lead waits at most this long for a message before ending its turn.
pub const LEAD_WAIT: Duration = Duration::from_secs(30 * 60);

/// One member's messages.
#[derive(Default)]
pub struct Inbox {
    letters: Mutex<(VecDeque<(String, String)>, usize)>,
    notify: Notify,
}

impl std::fmt::Debug for Inbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inbox")
            .field("waiting", &self.lock().0.len())
            .finish()
    }
}

impl Inbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, (VecDeque<(String, String)>, usize)> {
        self.letters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Leaves a message from `from`.
    pub fn push(&self, from: &str, text: &str) {
        {
            let mut letters = self.lock();
            if letters.0.len() >= MAX_LETTERS {
                letters.0.pop_front();
                letters.1 += 1;
            }
            letters.0.push_back((from.to_string(), text.to_string()));
        }
        self.notify.notify_waiters();
        self.notify.notify_one();
    }

    pub fn is_empty(&self) -> bool {
        self.lock().0.is_empty()
    }

    /// Every waiting message as one text, oldest first; `None` when there
    /// is none.
    pub fn take(&self) -> Option<String> {
        let (letters, dropped) = {
            let mut letters = self.lock();
            let taken: Vec<(String, String)> = letters.0.drain(..).collect();
            (taken, std::mem::take(&mut letters.1))
        };
        if letters.is_empty() {
            return None;
        }
        let mut text: Vec<String> = Vec::new();
        if dropped > 0 {
            text.push(format!("[team] {dropped} older messages were dropped"));
        }
        for (from, body) in letters {
            text.push(format!("[message from {from}] {body}"));
        }
        Some(text.join("\n\n"))
    }

    /// Waits until a message is waiting (at once if one is), the token is
    /// cancelled, or `limit` passes. True when one is waiting.
    pub async fn wait(&self, cancel: &CancellationToken, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let notified = self.notify.notified();
            if !self.is_empty() {
                return true;
            }
            tokio::select! {
                () = notified => {}
                () = cancel.cancelled() => return false,
                () = tokio::time::sleep_until(deadline) => return !self.is_empty(),
            }
        }
    }
}

/// What a session needs to take part in a team.
#[derive(Clone)]
pub struct TeamLink {
    /// This member's messages.
    pub inbox: Arc<Inbox>,
    /// For the lead: the teammates still working, by name. A lead does not
    /// end its turn while this is not empty. A teammate's is always empty.
    pub working: Arc<dyn Fn() -> Vec<String> + Send + Sync>,
}

impl std::fmt::Debug for TeamLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamLink")
            .field("inbox", &self.inbox)
            .finish_non_exhaustive()
    }
}

impl TeamLink {
    /// A teammate's link: it never waits for others.
    pub fn member(inbox: Arc<Inbox>) -> Self {
        Self {
            inbox,
            working: Arc::new(Vec::new),
        }
    }

    /// For a final answer: the next message to go on with, waiting for one
    /// while teammates work. `None`: the turn may end.
    pub async fn next_for_lead(&self, cancel: &CancellationToken) -> Option<String> {
        loop {
            if let Some(text) = self.inbox.take() {
                return Some(text);
            }
            if (self.working)().is_empty() || cancel.is_cancelled() {
                return None;
            }
            if !self.inbox.wait(cancel, LEAD_WAIT).await {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_lead_waits_for_working_teammates_and_not_for_idle_ones() {
        let inbox = Arc::new(Inbox::default());
        let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let link = TeamLink {
            inbox: inbox.clone(),
            working: {
                let busy = busy.clone();
                Arc::new(move || {
                    if busy.load(std::sync::atomic::Ordering::SeqCst) {
                        vec!["alice".to_string()]
                    } else {
                        Vec::new()
                    }
                })
            },
        };
        let cancel = CancellationToken::new();
        let later = {
            let (inbox, busy) = (inbox.clone(), busy.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                busy.store(false, std::sync::atomic::Ordering::SeqCst);
                inbox.push("alice", "done: 42");
            })
        };
        assert_eq!(
            link.next_for_lead(&cancel).await.as_deref(),
            Some("[message from alice] done: 42")
        );
        later.await.expect("join");
        // Nobody working and nothing waiting: the turn may end.
        assert_eq!(link.next_for_lead(&cancel).await, None);
        // A cancelled wait ends too.
        busy.store(true, std::sync::atomic::Ordering::SeqCst);
        cancel.cancel();
        assert_eq!(link.next_for_lead(&cancel).await, None);
    }

    #[test]
    fn messages_are_read_once_and_in_order() {
        let inbox = Inbox::default();
        assert_eq!(inbox.take(), None);
        inbox.push("bob", "one");
        inbox.push("lead", "two");
        assert_eq!(
            inbox.take().as_deref(),
            Some("[message from bob] one\n\n[message from lead] two")
        );
        assert_eq!(inbox.take(), None);
        for n in 0..(MAX_LETTERS + 3) {
            inbox.push("bob", &n.to_string());
        }
        let text = inbox.take().expect("text");
        assert!(
            text.starts_with("[team] 3 older messages were dropped"),
            "{text}"
        );
    }
}
