//! Append-only event envelope and log skeleton.
//!
//! C1.1 provides the envelope, a JSONL log with per-record fsync, replay, and
//! torn-tail recovery. C1.2 replaces the single-file log with segments, a blob
//! store, a SQLite index and group commit; the envelope defined here is the
//! contract those layers carry.

use ram_protocol::SchemaVersion;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Event schema version emitted by this build.
pub const EVENT_SCHEMA_VERSION: SchemaVersion = SchemaVersion::new(1, 0);

/// One immutable record in the session log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub schema_version: SchemaVersion,
    pub event_uid: String,
    pub seq: u64,
    pub recorded_at_ms: i64,
    pub kind: String,
    pub payload: Value,
}

impl EventEnvelope {
    pub fn new(seq: u64, kind: impl Into<String>, payload: Value) -> Self {
        Self {
            schema_version: EVENT_SCHEMA_VERSION,
            event_uid: Uuid::now_v7().to_string(),
            seq,
            recorded_at_ms: unix_time_ms(),
            kind: kind.into(),
            payload,
        }
    }

    /// Rejects records written by an incompatible future schema.
    pub fn validate(&self) -> Result<(), EventLogError> {
        if self.schema_version.major > EVENT_SCHEMA_VERSION.major {
            return Err(EventLogError::UnsupportedSchema {
                found: self.schema_version,
                supported: EVENT_SCHEMA_VERSION,
            });
        }
        Ok(())
    }
}

fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Debug, thiserror::Error)]
pub enum EventLogError {
    #[error("event log i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("event log encode error: {0}")]
    Encode(#[from] serde_json::Error),
    #[error("event log frame {line} is corrupt: {source}")]
    CorruptFrame {
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("event log record uses schema {found}, but this build supports {supported}")]
    UnsupportedSchema {
        found: SchemaVersion,
        supported: SchemaVersion,
    },
}

/// Result of reading a log back.
#[derive(Debug, Default)]
pub struct Replay {
    pub events: Vec<EventEnvelope>,
    /// The final line was incomplete; everything before it is valid.
    pub torn_tail: bool,
    /// Byte length of the valid prefix.
    pub valid_bytes: u64,
}

/// Appends events to one JSONL file.
pub struct EventLog {
    path: PathBuf,
    file: File,
    next_seq: u64,
}

impl EventLog {
    /// Opens or creates a log, recovering a torn final record by truncating it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, EventLogError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let existing = if path.exists() {
            replay(&path)?
        } else {
            Replay::default()
        };

        if existing.torn_tail {
            let file = OpenOptions::new().write(true).open(&path)?;
            file.set_len(existing.valid_bytes)?;
            file.sync_all()?;
        }

        let next_seq = existing
            .events
            .last()
            .map(|event| event.seq.saturating_add(1))
            .unwrap_or(0);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;

        Ok(Self {
            path,
            file,
            next_seq,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Writes one record and fsyncs it before returning.
    pub fn append(
        &mut self,
        kind: impl Into<String>,
        payload: Value,
    ) -> Result<EventEnvelope, EventLogError> {
        let event = EventEnvelope::new(self.next_seq, kind, payload);
        let mut line = serde_json::to_vec(&event)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.sync_data()?;
        self.next_seq = self.next_seq.saturating_add(1);
        Ok(event)
    }
}

/// Reads every valid record from a log.
pub fn replay(path: impl AsRef<Path>) -> Result<Replay, EventLogError> {
    let data = std::fs::read(path.as_ref())?;
    let mut events = Vec::new();
    let mut offset = 0usize;

    while offset < data.len() {
        let Some(relative_end) = data[offset..].iter().position(|byte| *byte == b'\n') else {
            return Ok(Replay {
                events,
                torn_tail: true,
                valid_bytes: offset as u64,
            });
        };
        let end = offset + relative_end + 1;
        let line = &data[offset..end - 1];

        if line.iter().all(u8::is_ascii_whitespace) {
            offset = end;
            continue;
        }

        match serde_json::from_slice::<EventEnvelope>(line) {
            Ok(event) => {
                event.validate()?;
                events.push(event);
                offset = end;
            }
            Err(_) if end == data.len() => {
                return Ok(Replay {
                    events,
                    torn_tail: true,
                    valid_bytes: offset as u64,
                });
            }
            Err(source) => {
                return Err(EventLogError::CorruptFrame {
                    line: events.len() + 1,
                    source,
                });
            }
        }
    }

    Ok(Replay {
        events,
        torn_tail: false,
        valid_bytes: offset as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn log_path(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("events.jsonl")
    }

    #[test]
    fn appends_and_replays_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = log_path(&dir);
        let mut log = EventLog::open(&path).expect("open log");

        let first = log
            .append("turn.started", json!({"turn": 1}))
            .expect("append");
        let second = log
            .append("turn.completed", json!({"turn": 1}))
            .expect("append");

        assert_eq!(first.seq, 0);
        assert_eq!(second.seq, 1);
        assert_ne!(first.event_uid, second.event_uid);

        let replayed = replay(&path).expect("replay");
        assert!(!replayed.torn_tail);
        assert_eq!(replayed.events, vec![first, second]);
    }

    #[test]
    fn reopening_continues_the_sequence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = log_path(&dir);

        let mut log = EventLog::open(&path).expect("open log");
        log.append("a", json!({})).expect("append");
        log.append("b", json!({})).expect("append");
        drop(log);

        let mut log = EventLog::open(&path).expect("reopen log");
        let next = log.append("c", json!({})).expect("append");
        assert_eq!(next.seq, 2);
    }

    #[test]
    fn torn_tail_is_recovered_before_appending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = log_path(&dir);

        let mut log = EventLog::open(&path).expect("open log");
        log.append("complete", json!({"ok": true})).expect("append");
        drop(log);

        let mut bytes = std::fs::read(&path).expect("read log");
        bytes.extend_from_slice(b"{\"schema_version\":{\"major\":1");
        std::fs::write(&path, &bytes).expect("write torn frame");

        let replayed = replay(&path).expect("replay before open");
        assert!(replayed.torn_tail);
        assert_eq!(replayed.events.len(), 1);

        let mut log = EventLog::open(&path).expect("recover log");
        let next = log
            .append("after", json!({}))
            .expect("append after recovery");
        assert_eq!(next.seq, 1);
        drop(log);

        let replayed = replay(&path).expect("replay after recovery");
        assert!(!replayed.torn_tail);
        assert_eq!(replayed.events.len(), 2);
        assert_eq!(replayed.events[1].kind, "after");
    }

    #[test]
    fn a_corrupt_middle_frame_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = log_path(&dir);
        std::fs::write(&path, b"not json\n{\"kind\":\"later\"}\n").expect("write log");

        let err = replay(&path).expect_err("corrupt middle frame must fail");
        match err {
            EventLogError::CorruptFrame { line, .. } => assert_eq!(line, 1),
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn unsupported_major_schema_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = log_path(&dir);
        let line = json!({
            "schema_version": {"major": 2, "minor": 0},
            "event_uid": "018f0000-0000-7000-8000-000000000000",
            "seq": 0,
            "recorded_at_ms": 0,
            "kind": "future",
            "payload": {}
        });
        std::fs::write(
            &path,
            format!("{}\n", serde_json::to_string(&line).expect("encode")),
        )
        .expect("write log");

        let err = replay(&path).expect_err("future schema must be rejected");
        assert!(matches!(
            err,
            EventLogError::UnsupportedSchema { found, supported }
                if found.major == 2 && supported.major == 1
        ));
    }
}
