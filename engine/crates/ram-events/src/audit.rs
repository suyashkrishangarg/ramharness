//! Tamper-evident audit hash chain and signed heads (C3.6).
//!
//! Provides cryptographic audit verification for event sequences:
//! 1. Every event links to the cryptographic hash of its predecessor in an unbroken chain.
//! 2. Tampering, reordering, deletion, or truncation is detected on verification.
//! 3. The latest head hash can be cryptographically signed (`SignedAuditHead`).
//! 4. Audit packages can be exported and verified end-to-end (`AuditExportBundle`).

use blake3::Hasher;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EventEnvelope;

pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Errors occurring during audit verification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuditError {
    #[error("audit chain broken at seq {seq}: expected prev_hash {expected}, found {actual}")]
    BrokenChain {
        seq: u64,
        expected: String,
        actual: String,
    },
    #[error("audit entry at seq {seq} was tampered with: computed {computed}, recorded {recorded}")]
    Tampered {
        seq: u64,
        computed: String,
        recorded: String,
    },
    #[error("non-monotonic sequence at position {position}: expected {expected}, found {actual}")]
    SequenceMismatch {
        position: usize,
        expected: u64,
        actual: u64,
    },
    #[error("signed head mismatch: expected hash {expected}, found {actual}")]
    HeadMismatch { expected: String, actual: String },
    #[error("audit signature verification failed for key id {key_id}")]
    InvalidSignature { key_id: String },
    #[error("audit chain is empty")]
    EmptyChain,
}

/// One cryptographically linked audit entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub session_id: String,
    pub kind: String,
    pub payload_hash: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub recorded_at_ms: i64,
}

impl AuditEntry {
    /// Computes the BLAKE3 entry hash across all fields.
    pub fn compute_hash(
        seq: u64,
        session_id: &str,
        kind: &str,
        payload_hash: &str,
        prev_hash: &str,
        recorded_at_ms: i64,
    ) -> String {
        let mut hasher = Hasher::new();
        hasher.update(b"ramya-audit-entry-v1\n");
        hasher.update(&seq.to_le_bytes());
        hasher.update(session_id.as_bytes());
        hasher.update(kind.as_bytes());
        hasher.update(payload_hash.as_bytes());
        hasher.update(prev_hash.as_bytes());
        hasher.update(&recorded_at_ms.to_le_bytes());
        hasher.finalize().to_hex().to_string()
    }

    /// Verifies that the entry's hash matches its contents.
    pub fn verify_integrity(&self) -> Result<(), AuditError> {
        let computed = Self::compute_hash(
            self.seq,
            &self.session_id,
            &self.kind,
            &self.payload_hash,
            &self.prev_hash,
            self.recorded_at_ms,
        );
        if computed != self.entry_hash {
            return Err(AuditError::Tampered {
                seq: self.seq,
                computed,
                recorded: self.entry_hash.clone(),
            });
        }
        Ok(())
    }
}

/// A tamper-evident cryptographic hash chain for session events.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditChain {
    session_id: String,
    head_hash: String,
    entries: Vec<AuditEntry>,
}

impl AuditChain {
    /// Creates a new audit chain for a session.
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            head_hash: GENESIS_HASH.to_string(),
            entries: Vec::new(),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn head_hash(&self) -> &str {
        &self.head_hash
    }

    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Hashes an event payload canonically.
    pub fn hash_payload(payload: &Value) -> String {
        let canonical = serde_json::to_string(payload).unwrap_or_default();
        blake3::hash(canonical.as_bytes()).to_hex().to_string()
    }

    /// Appends an event to the chain, linking it to the current head hash.
    pub fn append(&mut self, event: &EventEnvelope) -> AuditEntry {
        let prev = self.head_hash.clone();
        let payload_hash = Self::hash_payload(&event.payload);
        let entry_hash = AuditEntry::compute_hash(
            event.seq,
            &event.session_id,
            &event.kind,
            &payload_hash,
            &prev,
            event.recorded_at_ms,
        );

        let entry = AuditEntry {
            seq: event.seq,
            session_id: event.session_id.clone(),
            kind: event.kind.clone(),
            payload_hash,
            prev_hash: prev,
            entry_hash: entry_hash.clone(),
            recorded_at_ms: event.recorded_at_ms,
        };

        self.head_hash = entry_hash;
        self.entries.push(entry.clone());
        entry
    }

    /// Verifies the complete hash chain from genesis to head.
    pub fn verify(&self) -> Result<(), AuditError> {
        let mut expected_prev = GENESIS_HASH.to_string();

        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.seq != idx as u64 {
                return Err(AuditError::SequenceMismatch {
                    position: idx,
                    expected: idx as u64,
                    actual: entry.seq,
                });
            }

            if entry.prev_hash != expected_prev {
                return Err(AuditError::BrokenChain {
                    seq: entry.seq,
                    expected: expected_prev,
                    actual: entry.prev_hash.clone(),
                });
            }

            entry.verify_integrity()?;
            expected_prev = entry.entry_hash.clone();
        }

        if !self.entries.is_empty() && self.head_hash != expected_prev {
            return Err(AuditError::HeadMismatch {
                expected: expected_prev,
                actual: self.head_hash.clone(),
            });
        }

        Ok(())
    }

    /// Cryptographically signs the current head of the audit chain.
    pub fn sign_head(
        &self,
        key_id: &str,
        secret_key: &[u8],
    ) -> Result<SignedAuditHead, AuditError> {
        if self.entries.is_empty() {
            return Err(AuditError::EmptyChain);
        }

        let last = self.entries.last().ok_or(AuditError::EmptyChain)?;
        let now_ms = crate::unix_time_ms();
        let signature = compute_head_signature(
            &self.session_id,
            last.seq,
            &last.entry_hash,
            now_ms,
            key_id,
            secret_key,
        );

        Ok(SignedAuditHead {
            session_id: self.session_id.clone(),
            head_seq: last.seq,
            head_hash: last.entry_hash.clone(),
            signed_at_ms: now_ms,
            key_id: key_id.to_string(),
            signature,
        })
    }

    /// Exports the complete audit bundle for external compliance verification.
    pub fn export_bundle(
        &self,
        key_id: &str,
        secret_key: &[u8],
    ) -> Result<AuditExportBundle, AuditError> {
        let signed_head = self.sign_head(key_id, secret_key)?;
        Ok(AuditExportBundle {
            export_version: "1.0".to_string(),
            session_id: self.session_id.clone(),
            exported_at_ms: crate::unix_time_ms(),
            entries: self.entries.clone(),
            signed_head,
        })
    }
}

/// A cryptographically signed audit head record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedAuditHead {
    pub session_id: String,
    pub head_seq: u64,
    pub head_hash: String,
    pub signed_at_ms: i64,
    pub key_id: String,
    pub signature: String,
}

impl SignedAuditHead {
    /// Verifies the signature of this head using the secret or verification key.
    pub fn verify_signature(&self, secret_key: &[u8]) -> Result<(), AuditError> {
        let expected = compute_head_signature(
            &self.session_id,
            self.head_seq,
            &self.head_hash,
            self.signed_at_ms,
            &self.key_id,
            secret_key,
        );
        if expected != self.signature {
            return Err(AuditError::InvalidSignature {
                key_id: self.key_id.clone(),
            });
        }
        Ok(())
    }
}

/// An exportable audit package verifying end-to-end provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditExportBundle {
    pub export_version: String,
    pub session_id: String,
    pub exported_at_ms: i64,
    pub entries: Vec<AuditEntry>,
    pub signed_head: SignedAuditHead,
}

impl AuditExportBundle {
    /// Re-verifies all hashes, links, and the head signature in this bundle.
    pub fn verify(&self, secret_key: &[u8]) -> Result<(), AuditError> {
        if self.entries.is_empty() {
            return Err(AuditError::EmptyChain);
        }

        let mut expected_prev = GENESIS_HASH.to_string();

        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.seq != idx as u64 {
                return Err(AuditError::SequenceMismatch {
                    position: idx,
                    expected: idx as u64,
                    actual: entry.seq,
                });
            }

            if entry.prev_hash != expected_prev {
                return Err(AuditError::BrokenChain {
                    seq: entry.seq,
                    expected: expected_prev,
                    actual: entry.prev_hash.clone(),
                });
            }

            entry.verify_integrity()?;
            expected_prev = entry.entry_hash.clone();
        }

        // Verify head matches the last entry
        let last = self.entries.last().ok_or(AuditError::EmptyChain)?;
        if self.signed_head.head_hash != last.entry_hash || self.signed_head.head_seq != last.seq {
            return Err(AuditError::HeadMismatch {
                expected: last.entry_hash.clone(),
                actual: self.signed_head.head_hash.clone(),
            });
        }

        // Verify cryptographic signature
        self.signed_head.verify_signature(secret_key)?;
        Ok(())
    }
}

fn compute_head_signature(
    session_id: &str,
    head_seq: u64,
    head_hash: &str,
    signed_at_ms: i64,
    key_id: &str,
    secret_key: &[u8],
) -> String {
    let mut key_32 = [0u8; 32];
    if secret_key.len() >= 32 {
        key_32.copy_from_slice(&secret_key[..32]);
    } else {
        key_32[..secret_key.len()].copy_from_slice(secret_key);
    }

    let mut hasher = Hasher::new_keyed(&key_32);
    hasher.update(b"ramharness-signed-audit-head-v1\n");
    hasher.update(session_id.as_bytes());
    hasher.update(&head_seq.to_le_bytes());
    hasher.update(head_hash.as_bytes());
    hasher.update(&signed_at_ms.to_le_bytes());
    hasher.update(key_id.as_bytes());
    hasher.finalize().to_hex().to_string()
}
