//! Durable event tap for `ramharness exec`.
//!
//! The engine owns the event log; the fork's app-server remains the internal
//! transport. This module is the outside-in seam: `codex-exec` depends on
//! `ram-events`, never the reverse. Every notification the in-process client
//! receives is written to the session's segmented log, with canonical kinds for
//! the events the engine reasons about (`turn.*`, `item.*`, compaction) and the
//! upstream wire method for everything else.
//!
//! Durability policy:
//! - `turn.started`, `turn.completed`, `item.started`, `item.completed` and the
//!   session lifecycle events are fsynced before the tap returns.
//! - Other stream deltas are buffered; the turn barrier flushes them.
//!
//! C1.2 hooks the notification stream, which is after the model request and
//! tool spawn. A true pre-spawn write-ahead barrier moves into tool dispatch in
//! C1.4; the synchronous API ([`EventTap::record`] with `durable = true`) is
//! already in place for it.

use codex_app_server_protocol::ServerNotification;
use codex_utils_home_dir::find_codex_home;
use ram_events::DEFAULT_AGENT_ID;
use ram_events::index::IndexWriter;
use ram_events::index::SessionRecord;
use ram_events::index::SessionStatus;
use ram_events::kinds;
use ram_events::segment::SessionLog;
use ram_events::unix_time_ms;
use serde_json::Value;
use serde_json::json;
use std::path::PathBuf;
use tracing::warn;

/// Directory under `RAMHARNESS_HOME` that holds event segments and the index.
pub(crate) const EVENTS_DIR: &str = "ram-events";

/// Writes one exec session to the durable log and keeps the SQLite index warm.
pub(crate) struct EventTap {
    log: SessionLog,
    index: IndexWriter,
    record: SessionRecord,
    finished: bool,
}

impl EventTap {
    /// Opens the tap under the configured ramharness home.
    pub(crate) fn start(session_id: &str, metadata: Value) -> anyhow::Result<Self> {
        let home = find_codex_home().map_err(|err| {
            anyhow::anyhow!("cannot resolve RAMHARNESS_HOME for the event log: {err}")
        })?;
        Self::start_at(home.as_path().join(EVENTS_DIR), session_id, metadata)
    }

    /// Opens the tap under an explicit root (tests and embedded callers).
    pub(crate) fn start_at(
        root: PathBuf,
        session_id: &str,
        metadata: Value,
    ) -> anyhow::Result<Self> {
        let (mut log, recovery) = SessionLog::open(&root, session_id, DEFAULT_AGENT_ID)?;
        let mut record = SessionRecord::started(
            session_id,
            DEFAULT_AGENT_ID,
            log.session_dir().to_string_lossy().to_string(),
        );
        if recovery.torn_tail || !recovery.interrupted_items.is_empty() {
            record.status = SessionStatus::Interrupted;
        }

        log.append_committed(
            kinds::SESSION_STARTED,
            json!({
                "metadata": metadata,
                "recovery": {
                    "torn_tail": recovery.torn_tail,
                    "truncated_bytes": recovery.truncated_bytes,
                    "interrupted_items": recovery.interrupted_items,
                    "segments": recovery.segments,
                },
            }),
        )?;

        let index = IndexWriter::spawn(&root)?;
        record.last_seq = log.last_seq();
        record.event_count = log.event_count();
        record.updated_at_ms = unix_time_ms();
        index.upsert(record.clone());

        Ok(Self {
            log,
            index,
            record,
            finished: false,
        })
    }

    /// Records one server notification, mapping stable methods to canonical
    /// kinds and preserving the wire method for the rest.
    pub(crate) fn record_notification(&mut self, notification: &ServerNotification) {
        let value = match serde_json::to_value(notification) {
            Ok(value) => value,
            Err(err) => {
                warn!("ram-events: cannot encode notification: {err}");
                return;
            }
        };
        let method = value
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("notification")
            .to_string();
        let payload = value.get("params").cloned().unwrap_or(Value::Null);
        let kind = canonical_kind(&method);
        let durable = matches!(
            kind.as_str(),
            kinds::TURN_STARTED
                | kinds::TURN_COMPLETED
                | kinds::ITEM_STARTED
                | kinds::ITEM_COMPLETED
        );
        self.record(&kind, payload, durable);
        if matches!(
            kind.as_str(),
            kinds::TURN_COMPLETED | kinds::CONTEXT_REDUCED
        ) {
            self.refresh_index();
        }
    }

    /// Records an already-serialized engine event.
    pub(crate) fn record(&mut self, kind: &str, payload: Value, durable: bool) {
        match self.log.append(kind, payload) {
            Ok(_) => {
                if durable && let Err(err) = self.log.sync() {
                    warn!("ram-events: durable sync failed after {kind}: {err}");
                }
            }
            Err(err) => warn!("ram-events: append failed for {kind}: {err}"),
        }
    }

    /// Records an approval request or other server-to-client request.
    pub(crate) fn record_server_request<T: serde::Serialize>(&mut self, request: &T) {
        match serde_json::to_value(request) {
            Ok(payload) => self.record(kinds::SERVER_REQUEST, payload, true),
            Err(err) => warn!("ram-events: cannot encode server request: {err}"),
        }
    }

    /// Records a dropped-notification gap reported by the in-process channel.
    pub(crate) fn record_lagged(&mut self, skipped: usize) {
        self.record(kinds::LAGGED, json!({ "skipped": skipped }), true);
        self.refresh_index();
    }

    fn refresh_index(&mut self) {
        self.record.last_seq = self.log.last_seq();
        self.record.event_count = self.log.event_count();
        self.record.updated_at_ms = unix_time_ms();
        self.index.upsert(self.record.clone());
    }

    /// Writes the terminal event, flushes the log and updates the index.
    pub(crate) fn finish(mut self, status: SessionStatus) {
        self.record(
            kinds::SESSION_ENDED,
            json!({ "status": status.as_str() }),
            true,
        );
        self.record.status = status;
        self.refresh_index();
        self.index.finish(
            &self.record.session_id,
            status,
            self.log.last_seq(),
            self.log.event_count(),
        );
        self.finished = true;
    }

    /// Path of the session directory (diagnostics).
    pub(crate) fn session_dir(&self) -> PathBuf {
        self.log.session_dir()
    }
}

impl Drop for EventTap {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        // Any early return (`?`) leaves the session marked interrupted, which
        // is exactly what a later resume needs to know.
        let _ = self.log.append(
            kinds::SESSION_ENDED,
            json!({ "status": SessionStatus::Interrupted.as_str() }),
        );
        let _ = self.log.sync();
        self.index.finish(
            &self.record.session_id,
            SessionStatus::Interrupted,
            self.log.last_seq(),
            self.log.event_count(),
        );
    }
}

/// Canonical engine kinds for stable upstream methods; wire method otherwise.
fn canonical_kind(method: &str) -> String {
    match method {
        "turn/started" => kinds::TURN_STARTED,
        "turn/completed" => kinds::TURN_COMPLETED,
        "item/started" => kinds::ITEM_STARTED,
        "item/completed" => kinds::ITEM_COMPLETED,
        "thread/compacted" => kinds::CONTEXT_REDUCED,
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_app_server_protocol::TurnStartedNotification;
    use pretty_assertions::assert_eq;
    use ram_events::segment::replay_session;

    #[test]
    fn canonical_kinds_cover_stable_methods_and_keep_the_wire_name_otherwise() {
        assert_eq!(canonical_kind("turn/started"), kinds::TURN_STARTED);
        assert_eq!(canonical_kind("turn/completed"), kinds::TURN_COMPLETED);
        assert_eq!(canonical_kind("item/started"), kinds::ITEM_STARTED);
        assert_eq!(canonical_kind("item/completed"), kinds::ITEM_COMPLETED);
        assert_eq!(canonical_kind("thread/compacted"), kinds::CONTEXT_REDUCED);
        assert_eq!(
            canonical_kind("item/agentMessage/delta"),
            "item/agentMessage/delta"
        );
    }

    #[test]
    fn a_session_is_written_and_replays_with_lifecycle_events() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tap = EventTap::start_at(
            dir.path().to_path_buf(),
            "thread-tap",
            json!({"model": "test-model", "provider": "test"}),
        )
        .expect("start tap");
        assert_eq!(tap.session_dir(), dir.path().join("thread-tap"));
        tap.finish(SessionStatus::Closed);

        let replay = replay_session(dir.path().join("thread-tap"), true).expect("replay");
        let kinds_seen: Vec<&str> = replay
            .events
            .iter()
            .map(|event| event.kind.as_str())
            .collect();
        assert_eq!(
            kinds_seen,
            vec![kinds::SESSION_STARTED, kinds::SESSION_ENDED]
        );
        assert_eq!(replay.events[0].session_id, "thread-tap");
        assert_eq!(replay.events[1].payload["status"], "closed");
    }

    #[test]
    fn a_notification_is_recorded_with_its_canonical_kind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut tap = EventTap::start_at(
            dir.path().to_path_buf(),
            "thread-note",
            json!({"model": "test-model"}),
        )
        .expect("start tap");
        let notification: ServerNotification = serde_json::from_value(json!({
            "method": "turn/started",
            "params": {
                "threadId": "thread-note",
                "turn": {
                    "id": "turn-1",
                    "status": "inProgress",
                    "items": [],
                    "error": null,
                    "startedAt": null,
                    "completedAt": null,
                    "durationMs": null
                }
            }
        }))
        .expect("notification");
        tap.record_notification(&notification);
        tap.finish(SessionStatus::Closed);

        let replay = replay_session(dir.path().join("thread-note"), false).expect("replay");
        let turn = replay
            .events
            .iter()
            .find(|event| event.kind == kinds::TURN_STARTED)
            .expect("turn.started");
        assert_eq!(turn.payload["turn"]["id"], "turn-1");
    }

    #[test]
    fn an_unfinished_session_is_marked_interrupted_on_drop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tap = EventTap::start_at(
            dir.path().to_path_buf(),
            "thread-drop",
            json!({"model": "test-model"}),
        )
        .expect("start tap");
        drop(tap);

        let replay = replay_session(dir.path().join("thread-drop"), false).expect("replay");
        let ended = replay
            .events
            .iter()
            .find(|event| event.kind == kinds::SESSION_ENDED)
            .expect("session.ended");
        assert_eq!(ended.payload["status"], "interrupted");
    }

    #[test]
    fn the_turn_started_type_is_available_for_typed_callers() {
        // Keeps the notification type import honest if the wire shape changes.
        let _ = std::any::type_name::<TurnStartedNotification>();
    }
}
