//! Durable, replayable event log for the ramharness.
//!
//! C1.1 seeded the envelope and a single-file JSONL log. C1.2 delivers the
//! real storage layer:
//!
//! - [`segment`]: append-only segments (`seg-000001.raml`), 64 MB rotation,
//!   zstd compression on rotation, group commit with an explicit synchronous
//!   [`EventSink::sync`] barrier, and torn-tail recovery that truncates the
//!   incomplete frame and marks interrupted item executions.
//! - [`blob`]: BLAKE3 content-addressed storage for payloads above 8 KB, so a
//!   huge tool output never sits inline in the hot log.
//! - [`index`]: a SQLite (WAL mode) session index for lookup, updated off the
//!   append hot path.
//!
//! The envelope is the contract every layer carries. C1.2 adds `session_id`,
//! `agent_id` and `blobs` with serde defaults, so logs written by the C1.1
//! envelope still replay (see `testdata/c1.1/`).

pub mod audit;
pub mod blob;
pub mod encryption;
pub mod index;
pub mod notice;
pub mod retention;
pub mod segment;

pub use audit::{AuditChain, AuditEntry, AuditError, AuditExportBundle, SignedAuditHead};
pub use encryption::{
    EncryptedBlobStore, EncryptionError, EncryptionKey, decrypt_at_rest, encrypt_at_rest,
};
pub use retention::{SessionPurgeReport, purge_session};

use ram_protocol::SchemaVersion;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Event schema version emitted by this build.
pub const EVENT_SCHEMA_VERSION: SchemaVersion = SchemaVersion::new(1, 1);

/// Default agent identity for events written by the engine binary.
pub const DEFAULT_AGENT_ID: &str = "ramharness";

/// Payloads whose serialized JSON exceeds this size move to the blob store.
pub const DEFAULT_BLOB_THRESHOLD_BYTES: usize = 8 * 1024;

/// One immutable record in the session log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub schema_version: SchemaVersion,
    pub event_uid: String,
    /// Session this event belongs to. Defaults for C1.1-era records.
    #[serde(default)]
    pub session_id: String,
    /// Who produced the event (`ramharness` for the engine binary).
    #[serde(default = "default_agent_id")]
    pub agent_id: String,
    /// Monotonic sequence number within the session, starting at zero.
    pub seq: u64,
    pub recorded_at_ms: i64,
    pub kind: String,
    pub payload: Value,
    /// Content-addressed references for an offloaded payload.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blobs: Vec<blob::BlobRef>,
}

fn default_agent_id() -> String {
    DEFAULT_AGENT_ID.to_string()
}

impl EventEnvelope {
    pub fn new(seq: u64, kind: impl Into<String>, payload: Value) -> Self {
        Self {
            schema_version: EVENT_SCHEMA_VERSION,
            event_uid: Uuid::now_v7().to_string(),
            session_id: String::new(),
            agent_id: default_agent_id(),
            seq,
            recorded_at_ms: unix_time_ms(),
            kind: kind.into(),
            payload,
            blobs: Vec::new(),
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

    /// True when the payload lives in the blob store.
    pub fn is_offloaded(&self) -> bool {
        self.payload
            .get(blob::BLOB_MARKER_KEY)
            .is_some_and(|marker| !marker.is_null())
    }
}

pub fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Canonical ramharness event kinds.
///
/// The engine tap maps fork notifications onto these kinds where the semantics
/// are stable, and keeps the upstream wire method for everything else. Recovery
/// pairs `item.started` with `item.completed`/`item.failed`; anything still
/// open at a torn tail is marked with `tool.interrupted`.
pub mod kinds {
    pub const SESSION_STARTED: &str = "session.started";
    /// A new actor took over a session that already has durable events.
    pub const SESSION_RESUMED: &str = "session.resumed";
    pub const SESSION_ENDED: &str = "session.ended";
    pub const LOG_RECOVERED: &str = "log.recovered";
    pub const SERVER_REQUEST: &str = "server.request";
    pub const LAGGED: &str = "event.lagged";
    pub const TURN_STARTED: &str = "turn.started";
    pub const TURN_COMPLETED: &str = "turn.completed";
    pub const TURN_FAILED: &str = "turn.failed";
    pub const TURN_CANCELLED: &str = "turn.cancelled";
    /// Recovery closed a turn whose process died before it could finish.
    pub const TURN_INTERRUPTED: &str = "turn.interrupted";
    pub const ITEM_STARTED: &str = "item.started";
    pub const ITEM_DELTA: &str = "item.delta";
    /// The model's reasoning as it streams, when the provider sends it.
    /// For people to read; replay does not send it back to the model.
    pub const REASONING_DELTA: &str = "reasoning.delta";
    /// The model is still writing a tool call (`tool`, `target`, `bytes`).
    pub const TOOL_INPUT: &str = "tool.input";
    /// A model call is tried again (`limited`, `wait_secs`, `attempt`,
    /// `attempts`, `reason`).
    pub const MODEL_RETRY: &str = "model.retry";
    pub const ITEM_COMPLETED: &str = "item.completed";
    pub const ITEM_FAILED: &str = "item.failed";
    /// A tool plan passed policy and is about to spawn. Logged and synced
    /// before the process starts, so replay knows a side effect may exist.
    pub const TOOL_STARTED: &str = "tool.started";
    /// A tool finished and its result was reduced for the model.
    pub const TOOL_COMPLETED: &str = "tool.completed";
    /// A tool failed for a reason other than policy, such as a non-zero exit.
    pub const TOOL_FAILED: &str = "tool.failed";
    /// Policy refused the call before execution; nothing was spawned.
    pub const TOOL_DENIED: &str = "tool.denied";
    pub const TOOL_INTERRUPTED: &str = "tool.interrupted";
    /// Policy decision evaluated for a tool call (C3.4).
    pub const POLICY_DECISION: &str = "policy.decision";
    /// Active managed organization policy loaded for the session, carrying its BLAKE3 hash (C3.7).
    pub const POLICY_LOADED: &str = "policy.loaded";
    /// A message from the engine to the model and the client, such as the
    /// notice recorded when a session resumes after an unclean shutdown.
    pub const SYSTEM_NOTICE: &str = "system.notice";
    /// Text the harness adds to the conversation as a user message, from a
    /// hook (prompt context, a Stop reason) or the job list (ADR 0022).
    pub const CONTEXT_NOTE: &str = "context.note";
    /// Emitted when compaction reduces context, so replay can reconstruct why
    /// the visible history is shorter than the transcript (C2 compaction).
    pub const CONTEXT_REDUCED: &str = "context.reduced";
    /// One model call inside a turn finished, with its usage and cache hits.
    pub const MODEL_CALL: &str = "model.call";
    /// The workspace was snapshotted before a turn's first change.
    pub const CHECKPOINT_CREATED: &str = "checkpoint.created";
}

/// A destination for engine events.
///
/// Implementors decide where events go; [`segment::SessionLog`] is the durable
/// implementation. `sync` is the write-ahead barrier: call it before spawning a
/// tool process so `item.started`/`tool.started` is durable first.
pub trait EventSink: Send {
    fn record(&mut self, kind: &str, payload: &Value) -> Result<(), EventLogError>;
    fn sync(&mut self) -> Result<(), EventLogError>;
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
    #[error("event sequence went backwards: previous {previous}, found {found}")]
    NonMonotonicSequence { previous: u64, found: u64 },
    #[error("invalid session id {0:?}: only ASCII letters, digits, '-' and '_' are allowed")]
    InvalidSessionId(String),
    #[error("unrecognized segment file name {0:?}")]
    BadSegmentName(String),
    #[error("blob {hash} is missing from the store")]
    BlobMissing { hash: String },
    #[error("blob {hash} is corrupt: expected {expected} bytes, found {actual}")]
    BlobSizeMismatch {
        hash: String,
        expected: u64,
        actual: u64,
    },
    #[error("session index error: {0}")]
    Index(#[from] sqlx::Error),
}

/// Rejects session ids that could escape the sessions root as a path segment.
pub fn validate_session_id(session_id: &str) -> Result<(), EventLogError> {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(EventLogError::InvalidSessionId(session_id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn an_envelope_carries_session_agent_and_no_blobs_by_default() {
        let event = EventEnvelope::new(3, kinds::TURN_STARTED, json!({"turn": "t-1"}));
        assert_eq!(event.schema_version, EVENT_SCHEMA_VERSION);
        assert_eq!(event.agent_id, DEFAULT_AGENT_ID);
        assert_eq!(event.seq, 3);
        assert!(event.blobs.is_empty());
        assert!(!event.is_offloaded());
        assert_ne!(
            event.event_uid,
            EventEnvelope::new(3, "x", json!({})).event_uid
        );
    }

    #[test]
    fn a_c1_1_envelope_still_deserializes() {
        let legacy = json!({
            "schema_version": {"major": 1, "minor": 0},
            "event_uid": "018f0000-0000-7000-8000-000000000000",
            "seq": 0,
            "recorded_at_ms": 0,
            "kind": "legacy",
            "payload": {"ok": true}
        });
        let event: EventEnvelope =
            serde_json::from_value(legacy).expect("legacy envelope must deserialize");
        assert_eq!(event.session_id, "");
        assert_eq!(event.agent_id, DEFAULT_AGENT_ID);
        assert!(event.blobs.is_empty());
        assert!(event.validate().is_ok());
    }

    #[test]
    fn session_ids_cannot_escape_the_root() {
        assert!(validate_session_id("thread-1_abc").is_ok());
        for bad in ["", "..", "../x", "a/b", "a\\b", "a b"] {
            assert!(
                validate_session_id(bad).is_err(),
                "{bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn future_major_schemas_are_rejected() {
        let mut event = EventEnvelope::new(0, "x", json!({}));
        event.schema_version = SchemaVersion::new(2, 0);
        assert!(matches!(
            event.validate(),
            Err(EventLogError::UnsupportedSchema { .. })
        ));
    }
}
