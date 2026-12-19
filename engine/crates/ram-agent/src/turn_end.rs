//! A request, made by a tool, to end the turn after the current step.
//!
//! `enter_worktree` uses it: the session's tools must be rebuilt for the new
//! folder, so the turn ends after the call and goes on in a fresh agent
//! (ADR 0047).

use std::sync::Mutex;

/// Shared by a loop and the tools that may end its turn.
#[derive(Debug, Default)]
pub struct TurnEnd(Mutex<Option<String>>);

impl TurnEnd {
    /// Ends the turn after this step, with `message` as its reply.
    pub fn request(&self, message: impl Into<String>) {
        *self.lock() = Some(message.into());
    }

    /// The pending request, cleared.
    pub fn take(&self) -> Option<String> {
        self.lock().take()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_taken_once() {
        let end = TurnEnd::default();
        assert_eq!(end.take(), None);
        end.request("moved");
        assert_eq!(end.take().as_deref(), Some("moved"));
        assert_eq!(end.take(), None);
    }
}
