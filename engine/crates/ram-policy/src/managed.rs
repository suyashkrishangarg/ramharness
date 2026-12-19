//! Signed organization-managed policy (C3.7).
//!
//! Loads a root-owned policy file signed with Ed25519, validates its schema,
//! signing key ID, signature, and validity window, enforces `lock_mode` and
//! `disabled_features` above user/project/session config, and produces a
//! deterministic BLAKE3 `policy_hash` for durable session logging and replay.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use ed25519_dalek::Signature;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::Verifier as _;
use ed25519_dalek::VerifyingKey;
use ram_events::EventEnvelope;
use ram_events::kinds;
use ram_tools::ToolClass;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::engine::PolicyRequest;
use crate::mode::PermissionMode;
use crate::rule::Rule;
use crate::rule::RuleSource;

/// Expected schema identifier for managed policy documents.
pub const MANAGED_POLICY_SCHEMA: &str = "ramharness.managed-policy.v1";

/// Domain-separation prefix for signing and hashing canonical policy payloads.
const SIGNATURE_DOMAIN: &[u8] = b"ramharness-managed-policy-v1\n";

/// Errors returned when verifying or loading a managed policy document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManagedPolicyError {
    #[error("unsupported managed policy schema: {found}")]
    UnsupportedSchema { found: String },
    #[error("managed policy is unsigned")]
    Unsigned,
    #[error("managed policy key id {key_id:?} is not in the trust store")]
    UnknownKey { key_id: String },
    #[error("managed policy signature verification failed for key id {key_id:?}")]
    InvalidSignature { key_id: String },
    #[error("managed policy expired at {expires_at_ms} (now: {now_ms})")]
    Expired { expires_at_ms: i64, now_ms: i64 },
    #[error("managed policy is not yet valid until {issued_at_ms} (now: {now_ms})")]
    NotYetValid { issued_at_ms: i64, now_ms: i64 },
    #[error(
        "managed policy validity window is inverted: issued {issued_at_ms} >= expires {expires_at_ms}"
    )]
    InvalidWindow {
        issued_at_ms: i64,
        expires_at_ms: i64,
    },
    #[error("managed policy file ownership/permissions rejected: {reason}")]
    InsecurePermissions { reason: String },
    #[error("managed policy contains an invalid rule: {0}")]
    InvalidRule(String),
    #[error("managed policy encoding error: {0}")]
    InvalidEncoding(String),
    #[error("managed policy I/O error: {0}")]
    Io(String),
}

/// Controls whether file-ownership checks require a root-owned non-writable file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipPolicy {
    /// Enforce OS ownership rules (uid 0 and not group/world-writable on Unix;
    /// absolute path outside relative cwd on Windows).
    RequireSystemOwned,
    /// Skip OS ownership enforcement (for tests and embedded verification).
    SkipForTest,
}

/// The signable body of a managed policy document.
///
/// Field ordering and `BTreeSet` collections ensure deterministic canonical
/// JSON serialization for both signature verification and BLAKE3 hashing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedPolicyPayload {
    pub schema: String,
    pub key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    /// Maximum permission mode allowed. User, project and CLI configs cannot
    /// select a more permissive mode than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_mode: Option<PermissionMode>,
    /// Lowercase feature identifiers disabled by organization policy
    /// (e.g. `network`, `mcp`, `hooks`, `plugins`, `forge`, `browser`, `exec`,
    /// `computer_use`, `danger_full_access`).
    #[serde(default)]
    pub disabled_features: BTreeSet<String>,
    /// Rules enforced at `RuleSource::Managed`. Always evaluated even when the
    /// project is untrusted.
    #[serde(default)]
    pub rules: Vec<Rule>,
}

impl ManagedPolicyPayload {
    /// Produces the domain-separated canonical bytes that are signed and hashed.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ManagedPolicyError> {
        let mut normalized = self.clone();
        normalized.disabled_features = self
            .disabled_features
            .iter()
            .map(|feature| feature.trim().to_ascii_lowercase())
            .filter(|feature| !feature.is_empty())
            .collect();
        for rule in &mut normalized.rules {
            rule.source = RuleSource::Managed;
        }
        let json = serde_json::to_vec(&normalized)
            .map_err(|err| ManagedPolicyError::InvalidEncoding(err.to_string()))?;
        let mut bytes = Vec::with_capacity(SIGNATURE_DOMAIN.len() + json.len());
        bytes.extend_from_slice(SIGNATURE_DOMAIN);
        bytes.extend_from_slice(&json);
        Ok(bytes)
    }

    /// Computes the BLAKE3 hex digest of this payload's canonical bytes.
    pub fn policy_hash(&self) -> Result<String, ManagedPolicyError> {
        let bytes = self.canonical_bytes()?;
        Ok(blake3::hash(&bytes).to_hex().to_string())
    }

    /// Signs this payload with an Ed25519 signing key and returns the envelope.
    pub fn sign(
        &self,
        signing_key: &SigningKey,
    ) -> Result<ManagedPolicyDocument, ManagedPolicyError> {
        let bytes = self.canonical_bytes()?;
        let signature = signing_key.sign(&bytes);
        Ok(ManagedPolicyDocument {
            payload: self.clone(),
            signature: Some(BASE64_STANDARD.encode(signature.to_bytes())),
        })
    }
}

/// On-disk JSON envelope for a signed managed policy file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedPolicyDocument {
    pub payload: ManagedPolicyPayload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// Trusted Ed25519 verifying keys keyed by `key_id`.
#[derive(Debug, Default, Clone)]
pub struct ManagedPolicyTrustStore {
    keys: BTreeMap<String, VerifyingKey>,
}

impl ManagedPolicyTrustStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key_id: impl Into<String>, key: VerifyingKey) {
        self.keys.insert(key_id.into(), key);
    }

    pub fn insert_base64(
        &mut self,
        key_id: impl Into<String>,
        public_key_b64: &str,
    ) -> Result<(), ManagedPolicyError> {
        let raw = BASE64_STANDARD
            .decode(public_key_b64.trim())
            .map_err(|err| {
                ManagedPolicyError::InvalidEncoding(format!("public key base64: {err}"))
            })?;
        let array: [u8; 32] = raw.try_into().map_err(|_| {
            ManagedPolicyError::InvalidEncoding("public key must be exactly 32 bytes".to_string())
        })?;
        let key = VerifyingKey::from_bytes(&array).map_err(|err| {
            ManagedPolicyError::InvalidEncoding(format!("invalid Ed25519 public key: {err}"))
        })?;
        self.insert(key_id, key);
        Ok(())
    }

    pub fn get(&self, key_id: &str) -> Option<&VerifyingKey> {
        self.keys.get(key_id)
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// A managed policy that has passed schema, signature, key, expiry and rule
/// verification. Can only be constructed through verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedManagedPolicy {
    payload: ManagedPolicyPayload,
    policy_hash: String,
}

impl VerifiedManagedPolicy {
    /// Verifies an in-memory [`ManagedPolicyDocument`] against `trust_store` at `now_ms`.
    pub fn verify(
        document: &ManagedPolicyDocument,
        trust_store: &ManagedPolicyTrustStore,
        now_ms: i64,
    ) -> Result<Self, ManagedPolicyError> {
        if document.payload.schema != MANAGED_POLICY_SCHEMA {
            return Err(ManagedPolicyError::UnsupportedSchema {
                found: document.payload.schema.clone(),
            });
        }
        if document.payload.issued_at_ms >= document.payload.expires_at_ms {
            return Err(ManagedPolicyError::InvalidWindow {
                issued_at_ms: document.payload.issued_at_ms,
                expires_at_ms: document.payload.expires_at_ms,
            });
        }
        let signature_b64 = document
            .signature
            .as_deref()
            .map(str::trim)
            .filter(|sig| !sig.is_empty())
            .ok_or(ManagedPolicyError::Unsigned)?;

        let key = trust_store.get(&document.payload.key_id).ok_or_else(|| {
            ManagedPolicyError::UnknownKey {
                key_id: document.payload.key_id.clone(),
            }
        })?;

        let sig_bytes = BASE64_STANDARD.decode(signature_b64).map_err(|_| {
            ManagedPolicyError::InvalidSignature {
                key_id: document.payload.key_id.clone(),
            }
        })?;
        let sig_array: [u8; 64] =
            sig_bytes
                .try_into()
                .map_err(|_| ManagedPolicyError::InvalidSignature {
                    key_id: document.payload.key_id.clone(),
                })?;
        let signature = Signature::from_bytes(&sig_array);

        let canonical = document.payload.canonical_bytes()?;
        key.verify(&canonical, &signature)
            .map_err(|_| ManagedPolicyError::InvalidSignature {
                key_id: document.payload.key_id.clone(),
            })?;

        if now_ms < document.payload.issued_at_ms {
            return Err(ManagedPolicyError::NotYetValid {
                issued_at_ms: document.payload.issued_at_ms,
                now_ms,
            });
        }
        if now_ms >= document.payload.expires_at_ms {
            return Err(ManagedPolicyError::Expired {
                expires_at_ms: document.payload.expires_at_ms,
                now_ms,
            });
        }

        let mut normalized = document.payload.clone();
        normalized.disabled_features = document
            .payload
            .disabled_features
            .iter()
            .map(|feature| feature.trim().to_ascii_lowercase())
            .filter(|feature| !feature.is_empty())
            .collect();
        for rule in &mut normalized.rules {
            rule.source = RuleSource::Managed;
            rule.validate()
                .map_err(|err| ManagedPolicyError::InvalidRule(err.to_string()))?;
        }

        let policy_hash = blake3::hash(&canonical).to_hex().to_string();
        Ok(Self {
            payload: normalized,
            policy_hash,
        })
    }

    /// Loads, ownership-checks, parses and verifies a managed policy JSON file.
    pub fn load_file(
        path: &Path,
        trust_store: &ManagedPolicyTrustStore,
        ownership: OwnershipPolicy,
        now_ms: i64,
    ) -> Result<Self, ManagedPolicyError> {
        if ownership == OwnershipPolicy::RequireSystemOwned {
            verify_file_ownership(path)?;
        }
        let raw = std::fs::read_to_string(path).map_err(|err| {
            ManagedPolicyError::Io(format!("cannot read {}: {err}", path.display()))
        })?;
        let document: ManagedPolicyDocument = serde_json::from_str(&raw)
            .map_err(|err| ManagedPolicyError::InvalidEncoding(err.to_string()))?;
        Self::verify(&document, trust_store, now_ms)
    }

    /// BLAKE3 hex digest of the canonical policy payload.
    pub fn policy_hash(&self) -> &str {
        &self.policy_hash
    }

    pub fn key_id(&self) -> &str {
        &self.payload.key_id
    }

    pub fn organization(&self) -> Option<&str> {
        self.payload.organization.as_deref()
    }

    pub fn lock_mode(&self) -> Option<PermissionMode> {
        self.payload.lock_mode
    }

    pub fn issued_at_ms(&self) -> i64 {
        self.payload.issued_at_ms
    }

    pub fn expires_at_ms(&self) -> i64 {
        self.payload.expires_at_ms
    }

    pub fn disabled_features(&self) -> &BTreeSet<String> {
        &self.payload.disabled_features
    }

    pub fn rules(&self) -> &[Rule] {
        &self.payload.rules
    }

    /// True when the named feature is disabled by this policy.
    pub fn is_feature_disabled(&self, feature: &str) -> bool {
        self.payload
            .disabled_features
            .contains(&feature.trim().to_ascii_lowercase())
    }

    /// Returns the disabled feature name blocking this request, if any.
    pub fn blocked_feature_for(&self, request: &PolicyRequest) -> Option<&'static str> {
        let class_feature = match request.class {
            ToolClass::Mcp => Some("mcp"),
            ToolClass::Hook => Some("hooks"),
            ToolClass::Plugin => Some("plugins"),
            ToolClass::Forge => Some("forge"),
            ToolClass::Browser => Some("browser"),
            ToolClass::Exec => Some("exec"),
            ToolClass::ReadOnly | ToolClass::Write => None,
        };
        if let Some(feature) = class_feature
            && self.is_feature_disabled(feature)
        {
            return Some(feature);
        }
        let tool = request.tool.as_str();
        if matches!(tool, "web_fetch" | "web_search") && self.is_feature_disabled("network") {
            return Some("network");
        }
        if tool == "computer" && self.is_feature_disabled("computer_use") {
            return Some("computer_use");
        }
        None
    }

    /// Serializes the metadata recorded in a durable `policy.loaded` event.
    pub fn to_event_payload(&self) -> Value {
        let disabled: Vec<&str> = self
            .payload
            .disabled_features
            .iter()
            .map(String::as_str)
            .collect();
        serde_json::json!({
            "schema": self.payload.schema,
            "policy_hash": self.policy_hash,
            "key_id": self.payload.key_id,
            "organization": self.payload.organization,
            "issued_at_ms": self.payload.issued_at_ms,
            "expires_at_ms": self.payload.expires_at_ms,
            "lock_mode": self.payload.lock_mode.map(PermissionMode::as_str),
            "disabled_features": disabled,
            "rule_count": self.payload.rules.len(),
        })
    }

    /// Wraps this policy's metadata in a canonical `policy.loaded` event envelope.
    pub fn to_event_envelope(&self, seq: u64) -> EventEnvelope {
        EventEnvelope::new(seq, kinds::POLICY_LOADED, self.to_event_payload())
    }
}

/// Extracts the most recent active managed `policy_hash` from a replayed event log.
pub fn replay_active_policy_hash(events: &[EventEnvelope]) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|event| event.kind == kinds::POLICY_LOADED)
        .and_then(|event| event.payload.get("policy_hash"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn verify_file_ownership(path: &Path) -> Result<(), ManagedPolicyError> {
    if !path.is_absolute() {
        return Err(ManagedPolicyError::InsecurePermissions {
            reason: format!("managed policy path must be absolute: {}", path.display()),
        });
    }
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|err| ManagedPolicyError::Io(format!("cannot stat {}: {err}", path.display())))?;
    if metadata.file_type().is_symlink() {
        return Err(ManagedPolicyError::InsecurePermissions {
            reason: format!(
                "managed policy file must not be a symlink: {}",
                path.display()
            ),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.uid() != 0 {
            return Err(ManagedPolicyError::InsecurePermissions {
                reason: format!(
                    "managed policy file must be owned by root (uid 0), found uid {}",
                    metadata.uid()
                ),
            });
        }
        if (metadata.mode() & 0o022) != 0 {
            return Err(ManagedPolicyError::InsecurePermissions {
                reason: format!(
                    "managed policy file must not be group- or world-writable (mode {:o})",
                    metadata.mode() & 0o777
                ),
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
    }
    Ok(())
}
