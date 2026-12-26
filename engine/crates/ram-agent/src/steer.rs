//! Steering: messages the user sends while a turn runs (ADR 0049). The
//! loop reads them before its next model call, and once more before it
//! ends the turn, so a late one is answered in the same turn.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

/// Starts what the user sent while the agent worked.
pub const SENT_MEANWHILE: &str = "[the user, while you worked]";

/// One session's steering queue.
#[derive(Debug, Default)]
pub struct Steering {
    queue: Mutex<Vec<String>>,
    /// Turns running now (one, in practice).
    running: AtomicUsize,
}

/// Marks a turn as running until it is finished or dropped.
pub struct Running {
    steering: Arc<Steering>,
    closed: std::sync::atomic::AtomicBool,
}

impl Running {
    /// The turn is about to end: the queued messages, or, when there are
    /// none, steering closes in the same step, so a message sent from now
    /// on is refused (and sent as a prompt) rather than lost.
    pub fn finish(&self) -> Option<String> {
        let mut queue = self.steering.lock();
        if queue.is_empty() {
            self.close();
            return None;
        }
        Some(Steering::join(&mut queue))
    }

    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.steering.running.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Drop for Running {
    /// The turn ended without taking its messages: it was cancelled or
    /// failed between a steer arriving and the next model call. They belong
    /// to that turn, so they are dropped with it; left queued, they would be
    /// read into the next turn as a stale `[the user, while you worked]`
    /// note, after the user had already moved on.
    fn drop(&mut self) {
        let mut queue = self.steering.lock();
        self.close();
        if self.steering.running.load(Ordering::SeqCst) == 0 {
            queue.clear();
        }
    }
}

impl Steering {
    /// Queues `text` for the running turn; `false` when no turn runs, and
    /// nothing is queued.
    pub fn push(&self, text: &str) -> bool {
        let mut queue = self.lock();
        if self.running.load(Ordering::SeqCst) == 0 {
            return false;
        }
        queue.push(text.trim().to_string());
        true
    }

    /// The queued messages as one note, cleared.
    pub fn take(&self) -> Option<String> {
        let mut queue = self.lock();
        if queue.is_empty() {
            return None;
        }
        Some(Self::join(&mut queue))
    }

    fn join(queue: &mut Vec<String>) -> String {
        let lines: Vec<String> = queue
            .drain(..)
            .map(|text| format!("{SENT_MEANWHILE} {text}"))
            .collect();
        lines.join("\n")
    }

    /// Marks a turn as running.
    pub fn begin(self: &Arc<Self>) -> Running {
        let _queue = self.lock();
        self.running.fetch_add(1, Ordering::SeqCst);
        Running {
            steering: self.clone(),
            closed: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_taken_only_while_a_turn_runs() {
        let steering = Arc::new(Steering::default());
        assert!(!steering.push("too early"), "no turn runs");
        assert_eq!(steering.take(), None);
        {
            let _running = steering.begin();
            assert!(steering.push("use tabs"));
            assert!(steering.push(" and keep it short "));
            assert_eq!(
                steering.take().as_deref(),
                Some(
                    "[the user, while you worked] use tabs\n[the user, while you worked] and keep it short"
                )
            );
            assert_eq!(steering.take(), None);
        }
        assert!(!steering.push("after"), "the turn ended");
    }

    #[test]
    fn a_finishing_turn_takes_the_last_messages_or_closes() {
        let steering = Arc::new(Steering::default());
        let running = steering.begin();
        assert!(steering.push("one more thing"));
        assert_eq!(
            running.finish().as_deref(),
            Some("[the user, while you worked] one more thing")
        );
        assert!(steering.push("still open"), "the turn went on");
        assert!(running.finish().is_some());
        assert_eq!(running.finish(), None);
        assert!(!steering.push("too late"), "closed with the last check");
        assert_eq!(running.finish(), None);
        drop(running);
        // Closing twice did not leave the count below zero.
        let _again = steering.begin();
        assert!(steering.push("next turn"));
    }

    #[test]
    fn a_cancelled_turn_leaves_no_steer_for_the_next_one() {
        let steering = Arc::new(Steering::default());
        let running = steering.begin();
        assert!(steering.push("wait, use tabs"));
        // Cancelled before the loop read it: the turn is dropped.
        drop(running);
        let next = steering.begin();
        assert_eq!(
            steering.take(),
            None,
            "the old steer leaked into the next turn"
        );
        assert_eq!(next.finish(), None);
    }
}
