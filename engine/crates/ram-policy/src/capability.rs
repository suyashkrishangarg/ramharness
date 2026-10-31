//! Cryptographic capability tokens for tool grants (C3.4).
//!
//! Every tool call that is granted permission by the policy engine receives an
//! unforgeable capability token. The dispatcher and execution layers verify this
//! token before executing any tool or spawning any process, ensuring that no
//! execution path can skip policy evaluation.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ram_tools::Resource;
use ram_tools::ToolClass;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Capability token verification error.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityError {
    #[error("capability token signature is invalid or tampered with")]
    InvalidSignature,
    #[error("capability token has expired (expires_at: {expires_at_ms}, now: {now_ms})")]
    Expired { expires_at_ms: i64, now_ms: i64 },
    #[error("capability token call_id mismatch: expected {expected}, found {actual}")]
    CallIdMismatch { expected: String, actual: String },
    #[error("capability token tool mismatch: expected {expected}, found {actual}")]
    ToolMismatch { expected: String, actual: String },
    #[error("capability token class mismatch: expected {expected:?}, found {actual:?}")]
    ClassMismatch {
        expected: ToolClass,
        actual: ToolClass,
    },
    #[error("capability token does not permit resource {0}")]
    ResourceNotPermitted(String),
}

/// An unforgeable capability token granting execution for one prepared call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityToken {
    pub token_id: String,
    pub call_id: String,
    pub tool: String,
    pub class: ToolClass,
    pub resources: Vec<Resource>,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub signature: String,
}

impl CapabilityToken {
    /// Mints a signed capability token.
    pub fn mint(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        class: ToolClass,
        resources: Vec<Resource>,
        ttl_ms: i64,
        secret: &[u8; 32],
    ) -> Self {
        let call_id = call_id.into();
        let tool = tool.into();
        let now = current_time_ms();
        let expires_at_ms = now + ttl_ms;

        let token_id = format!(
            "cap-{call_id}-{}",
            &blake3::hash(format!("{tool}:{now}").as_bytes()).to_hex()[..12]
        );

        let signature = compute_signature(
            &token_id,
            &call_id,
            &tool,
            class,
            &resources,
            created_at_ms(now),
            expires_at_ms,
            secret,
        );

        Self {
            token_id,
            call_id,
            tool,
            class,
            resources,
            created_at_ms: now,
            expires_at_ms,
            signature,
        }
    }

    /// Verifies the capability token against the expected call parameters and secret.
    pub fn verify(
        &self,
        expected_call_id: &str,
        expected_tool: &str,
        expected_class: ToolClass,
        secret: &[u8; 32],
    ) -> Result<(), CapabilityError> {
        let now = current_time_ms();
        if now > self.expires_at_ms {
            return Err(CapabilityError::Expired {
                expires_at_ms: self.expires_at_ms,
                now_ms: now,
            });
        }

        if self.call_id != expected_call_id {
            return Err(CapabilityError::CallIdMismatch {
                expected: expected_call_id.to_string(),
                actual: self.call_id.clone(),
            });
        }

        if self.tool != expected_tool {
            return Err(CapabilityError::ToolMismatch {
                expected: expected_tool.to_string(),
                actual: self.tool.clone(),
            });
        }

        if self.class != expected_class {
            return Err(CapabilityError::ClassMismatch {
                expected: expected_class,
                actual: self.class,
            });
        }

        let expected_signature = compute_signature(
            &self.token_id,
            &self.call_id,
            &self.tool,
            self.class,
            &self.resources,
            self.created_at_ms,
            self.expires_at_ms,
            secret,
        );

        if self.signature != expected_signature {
            return Err(CapabilityError::InvalidSignature);
        }

        Ok(())
    }

    /// Verifies that a specific target path is covered by this token's resource grants.
    pub fn verify_path_permitted(&self, path: &Path) -> Result<(), CapabilityError> {
        for res in &self.resources {
            if let Some(granted) = res.path_ref()
                && (path.starts_with(granted) || path == granted)
            {
                return Ok(());
            }
        }
        Err(CapabilityError::ResourceNotPermitted(
            path.display().to_string(),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_signature(
    token_id: &str,
    call_id: &str,
    tool: &str,
    class: ToolClass,
    resources: &[Resource],
    created_at_ms: i64,
    expires_at_ms: i64,
    secret: &[u8; 32],
) -> String {
    let mut hasher = blake3::Hasher::new_keyed(secret);
    hasher.update(token_id.as_bytes());
    hasher.update(b"|");
    hasher.update(call_id.as_bytes());
    hasher.update(b"|");
    hasher.update(tool.as_bytes());
    hasher.update(b"|");
    hasher.update(class.as_str().as_bytes());
    hasher.update(b"|");
    hasher.update(&created_at_ms.to_le_bytes());
    hasher.update(b"|");
    hasher.update(&expires_at_ms.to_le_bytes());
    hasher.update(b"|");

    for res in resources {
        if let Some(p) = res.path_ref() {
            hasher.update(p.to_string_lossy().as_bytes());
        }
        hasher.update(res.access().as_str().as_bytes());
    }

    hasher.finalize().to_hex().to_string()
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn created_at_ms(t: i64) -> i64 {
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use ram_tools::ResourceAccess;
    use std::path::PathBuf;

    #[test]
    fn capability_token_mints_and_verifies_cleanly() {
        let secret = [42u8; 32];
        let token = CapabilityToken::mint(
            "call-001",
            "read",
            ToolClass::ReadOnly,
            vec![Resource::path(
                PathBuf::from("/work/file.txt"),
                ResourceAccess::Read,
            )],
            60_000,
            &secret,
        );

        assert_eq!(token.call_id, "call-001");
        assert_eq!(token.tool, "read");
        assert_eq!(token.class, ToolClass::ReadOnly);

        assert!(
            token
                .verify("call-001", "read", ToolClass::ReadOnly, &secret)
                .is_ok()
        );
    }

    #[test]
    fn capability_token_detects_tampering() {
        let secret = [42u8; 32];
        let mut token = CapabilityToken::mint(
            "call-002",
            "edit",
            ToolClass::Write,
            vec![],
            60_000,
            &secret,
        );

        // Tamper with tool class
        token.class = ToolClass::Exec;
        let err = token
            .verify("call-002", "edit", ToolClass::Exec, &secret)
            .unwrap_err();
        assert_eq!(err, CapabilityError::InvalidSignature);
    }

    #[test]
    fn capability_token_detects_expiry() {
        let secret = [42u8; 32];
        let mut token = CapabilityToken::mint(
            "call-003",
            "bash",
            ToolClass::Exec,
            vec![],
            -1000, // already expired
            &secret,
        );
        token.expires_at_ms = current_time_ms() - 100;

        let err = token
            .verify("call-003", "bash", ToolClass::Exec, &secret)
            .unwrap_err();
        assert!(matches!(err, CapabilityError::Expired { .. }));
    }
}
