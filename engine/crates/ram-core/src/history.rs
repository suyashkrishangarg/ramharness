//! Rebuilding the conversation a resumed session starts from.
//!
//! The log is the only durable record of what a session did, so a resume that
//! trusted anything else would drift from what replay shows. This module turns
//! `turn.started`/`turn.completed` pairs back into [`TurnMessage`]s, which the
//! caller seeds into [`crate::SessionConfig::with_history`].
//!
//! A turn that failed or was cancelled contributes its prompt but no reply:
//! that is what the model saw, and inventing an empty assistant message would
//! teach it the wrong shape.

use std::path::Path;

use ram_events::kinds;
use ram_events::segment::replay_session;

use crate::error::CoreError;
use crate::provider::TurnMessage;

/// What a previous run of a session left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionHistory {
    /// Prompts and completed replies, oldest first.
    pub messages: Vec<TurnMessage>,
    /// Number of turns the session has started.
    pub turns: u32,
    /// Sequence number of the last durable event, if the log has any.
    pub last_seq: Option<u64>,
}

impl SessionHistory {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.turns == 0
    }
}

/// Reads `root/session_id` and rebuilds its conversation.
///
/// A missing session directory is not an error at this layer: it produces an
/// empty history, and the caller decides whether resuming an unknown session is
/// a failure.
pub fn history_from_log(
    root: impl AsRef<Path>,
    session_id: &str,
) -> Result<SessionHistory, CoreError> {
    ram_events::validate_session_id(session_id)?;
    let session_dir = root.as_ref().join(session_id);
    if !session_dir.is_dir() {
        return Ok(SessionHistory::default());
    }
    let replay = replay_session(&session_dir, true)?;
    let mut history = SessionHistory {
        last_seq: replay.events.last().map(|event| event.seq),
        ..SessionHistory::default()
    };
    for event in &replay.events {
        match event.kind.as_str() {
            kinds::TURN_STARTED => {
                if let Some(prompt) = event.payload.get("prompt").and_then(|value| value.as_str()) {
                    history.messages.push(TurnMessage::user(prompt));
                    history.turns = history.turns.saturating_add(1);
                }
            }
            kinds::TURN_COMPLETED => {
                if let Some(message) = event
                    .payload
                    .get("message")
                    .and_then(|value| value.as_str())
                {
                    history.messages.push(TurnMessage::assistant(message));
                }
            }
            _ => {}
        }
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ram_events::segment::SessionLog;
    use serde_json::json;

    #[test]
    fn a_missing_session_has_no_history() {
        let temp = tempfile::tempdir().expect("tempdir");
        let history = history_from_log(temp.path(), "absent").expect("history");
        assert!(history.is_empty());
        assert_eq!(history.last_seq, None);
    }

    #[test]
    fn completed_turns_become_messages_and_failed_turns_keep_only_the_prompt() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (mut log, _) = SessionLog::open(temp.path(), "history", "agent").expect("open log");
        log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
            .expect("session started");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t1", "turn_index": 1, "prompt": "first"}),
        )
        .expect("turn 1");
        log.append(
            kinds::TURN_COMPLETED,
            json!({"turn_id": "t1", "message": "reply one", "usage": {}}),
        )
        .expect("reply 1");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t2", "turn_index": 2, "prompt": "second"}),
        )
        .expect("turn 2");
        log.append(
            kinds::TURN_FAILED,
            json!({"turn_id": "t2", "reason": "error", "error": "boom"}),
        )
        .expect("failure");
        log.sync().expect("sync");

        let history = history_from_log(temp.path(), "history").expect("history");
        assert_eq!(history.turns, 2);
        assert_eq!(
            history.messages,
            vec![
                TurnMessage::user("first"),
                TurnMessage::assistant("reply one"),
                TurnMessage::user("second"),
            ]
        );
        assert_eq!(history.last_seq, Some(4));
    }
}
