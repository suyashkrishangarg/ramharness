//! Policy decision journal and event emitter (C3.4).
//!
//! Emits one policy decision event per tool call and maintains a queryable
//! decision log that reconstructs why each call was allowed, asked, or denied.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ram_events::{EventEnvelope, kinds};
use ram_tools::ToolClass;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::capability::CapabilityToken;
use crate::engine::Decision;
use crate::rule::Rule;

/// One recorded policy decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyDecisionRecord {
    pub call_id: String,
    pub tool: String,
    pub class: ToolClass,
    pub decision: Decision,
    pub reason: String,
    pub rule: Option<Rule>,
    pub token: Option<CapabilityToken>,
    pub timestamp_ms: i64,
}

impl PolicyDecisionRecord {
    /// Formats this record as a canonical `policy.decision` event payload.
    pub fn to_event_payload(&self) -> Value {
        json!({
            "call_id": self.call_id,
            "tool": self.tool,
            "class": self.class.as_str(),
            "decision": match self.decision {
                Decision::Allow => "allow",
                Decision::Ask => "ask",
                Decision::Deny => "deny",
            },
            "reason": self.reason,
            "rule": self.rule,
            "token_id": self.token.as_ref().map(|t| t.token_id.clone()),
            "timestamp_ms": self.timestamp_ms,
        })
    }

    /// Emits a durable `EventEnvelope` for this decision.
    pub fn to_envelope(&self, seq: u64, session_id: impl Into<String>) -> EventEnvelope {
        let mut envelope = EventEnvelope::new(seq, kinds::POLICY_DECISION, self.to_event_payload());
        envelope.session_id = session_id.into();
        envelope
    }
}

/// An in-memory, thread-safe decision journal.
#[derive(Debug, Clone, Default)]
pub struct DecisionLog {
    records: Arc<Mutex<Vec<PolicyDecisionRecord>>>,
}

impl DecisionLog {
    pub fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Appends a decision record.
    pub fn record(&self, entry: PolicyDecisionRecord) {
        if let Ok(mut lock) = self.records.lock() {
            lock.push(entry);
        }
    }

    /// Retrieves a decision record by call_id.
    pub fn get(&self, call_id: &str) -> Option<PolicyDecisionRecord> {
        let lock = self.records.lock().ok()?;
        lock.iter().find(|r| r.call_id == call_id).cloned()
    }

    /// Returns a copy of all recorded decisions in insertion order.
    pub fn all(&self) -> Vec<PolicyDecisionRecord> {
        self.records.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// Returns the number of recorded decisions.
    pub fn len(&self) -> usize {
        self.records.lock().map(|l| l.len()).unwrap_or(0)
    }

    /// True if no decisions have been recorded.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Exports all records as a JSON fixture structure suitable for audit verification.
    pub fn export_fixtures(&self) -> Value {
        let all = self.all();
        let fixtures: Vec<Value> = all
            .iter()
            .map(PolicyDecisionRecord::to_event_payload)
            .collect();
        json!({
            "count": fixtures.len(),
            "decisions": fixtures,
        })
    }
}

pub fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_log_records_and_reconstructs_allow_decision() {
        let log = DecisionLog::new();
        let record = PolicyDecisionRecord {
            call_id: "call-100".into(),
            tool: "read".into(),
            class: ToolClass::ReadOnly,
            decision: Decision::Allow,
            reason: "workspace read allowed".into(),
            rule: None,
            token: None,
            timestamp_ms: 123456789,
        };

        log.record(record);
        assert_eq!(log.len(), 1);

        let retrieved = log.get("call-100").expect("record should exist");
        assert_eq!(retrieved.decision, Decision::Allow);
        assert_eq!(retrieved.reason, "workspace read allowed");

        let event = retrieved.to_envelope(1, "ses-1");
        assert_eq!(event.kind, kinds::POLICY_DECISION);
        assert_eq!(event.session_id, "ses-1");
    }
}
