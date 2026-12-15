//! Versioned protocol vocabulary shared by every ramharness surface.
//!
//! C1.1 seeded this crate with the schema version and the JSON-RPC error
//! registry. C1.2 adds the JSON-RPC 2.0 wire types, capability negotiation and
//! the committed JSON Schema with its drift check.

pub mod jsonrpc;
pub mod schema;

use serde::Deserialize;
use serde::Serialize;

/// Protocol name reported during a handshake.
pub const PROTOCOL_NAME: &str = "ramharness";

/// Schema version carried by every event and protocol envelope.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
pub struct SchemaVersion {
    pub major: u16,
    pub minor: u16,
}

impl SchemaVersion {
    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
}

/// Schema version emitted by this build.
///
/// C1.2 is a minor bump: the event envelope gained `session_id`, `agent_id`
/// and `blobs` with serde defaults, and the wire vocabulary gained the
/// JSON-RPC request/response/notification and handshake types.
pub const CURRENT_SCHEMA_VERSION: SchemaVersion = SchemaVersion::new(1, 1);

impl std::fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NegotiationError {
    #[error("incompatible schema major version: peer {peer}, local {local}")]
    MajorMismatch {
        peer: SchemaVersion,
        local: SchemaVersion,
    },
    #[error("unknown protocol {found:?}, expected {expected:?}")]
    UnknownProtocol { found: String, expected: String },
}

/// Picks the newest minor version both peers understand.
///
/// A major mismatch is fatal: the wire vocabulary changed incompatibly.
pub fn negotiate(
    peer: SchemaVersion,
    local: SchemaVersion,
) -> Result<SchemaVersion, NegotiationError> {
    if peer.major != local.major {
        return Err(NegotiationError::MajorMismatch { peer, local });
    }
    Ok(SchemaVersion::new(local.major, peer.minor.min(local.minor)))
}

/// One entry in the stable JSON-RPC error registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorSpec {
    pub code: i32,
    pub name: &'static str,
    pub description: &'static str,
}

/// Standard JSON-RPC codes plus ramharness-specific engine codes.
///
/// Registry entries are append-only: a shipped code is never renumbered.
pub mod error_codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;

    pub const ENGINE_UNAVAILABLE: i32 = -32001;
    pub const POLICY_DENIED: i32 = -32002;
    pub const CANCELLED: i32 = -32003;
    /// The named session does not exist under the engine's session root.
    pub const SESSION_NOT_FOUND: i32 = -32004;
    /// The configured model provider cannot run (missing key, unreachable host).
    pub const PROVIDER_UNAVAILABLE: i32 = -32005;
    /// The client request lacks valid authorization credentials.
    pub const UNAUTHORIZED: i32 = -32006;
    /// The approval has already been resolved or timed out.
    pub const ALREADY_RESOLVED: i32 = -32007;
}

pub const ERROR_REGISTRY: &[ErrorSpec] = &[
    ErrorSpec {
        code: error_codes::PARSE_ERROR,
        name: "parse_error",
        description: "the request was not valid JSON",
    },
    ErrorSpec {
        code: error_codes::INVALID_REQUEST,
        name: "invalid_request",
        description: "the JSON value was not a valid request object",
    },
    ErrorSpec {
        code: error_codes::METHOD_NOT_FOUND,
        name: "method_not_found",
        description: "the requested method is not implemented",
    },
    ErrorSpec {
        code: error_codes::INVALID_PARAMS,
        name: "invalid_params",
        description: "the method parameters are missing or malformed",
    },
    ErrorSpec {
        code: error_codes::INTERNAL_ERROR,
        name: "internal_error",
        description: "the engine failed while handling the request",
    },
    ErrorSpec {
        code: error_codes::ENGINE_UNAVAILABLE,
        name: "engine_unavailable",
        description: "the engine is starting, stopping or has crashed",
    },
    ErrorSpec {
        code: error_codes::POLICY_DENIED,
        name: "policy_denied",
        description: "the policy engine denied the requested operation",
    },
    ErrorSpec {
        code: error_codes::CANCELLED,
        name: "cancelled",
        description: "the operation was cancelled by the caller",
    },
    ErrorSpec {
        code: error_codes::SESSION_NOT_FOUND,
        name: "session_not_found",
        description: "the named session does not exist",
    },
    ErrorSpec {
        code: error_codes::PROVIDER_UNAVAILABLE,
        name: "provider_unavailable",
        description: "the configured model provider cannot run",
    },
    ErrorSpec {
        code: error_codes::UNAUTHORIZED,
        name: "unauthorized",
        description: "missing or invalid authorization credentials",
    },
    ErrorSpec {
        code: error_codes::ALREADY_RESOLVED,
        name: "already_resolved",
        description: "the approval has already been resolved or timed out",
    },
];

pub fn error_spec(code: i32) -> Option<&'static ErrorSpec> {
    ERROR_REGISTRY.iter().find(|spec| spec.code == code)
}

/// JSON-RPC error object as it appears on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ErrorObject {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl ErrorObject {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(code: i32, message: impl Into<String>, data: serde_json::Value) -> Self {
        Self {
            code,
            message: message.into(),
            data: Some(data),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn negotiates_the_lowest_common_minor_version() {
        let local = SchemaVersion::new(1, 4);
        assert_eq!(
            negotiate(SchemaVersion::new(1, 2), local),
            Ok(SchemaVersion::new(1, 2))
        );
        assert_eq!(
            negotiate(SchemaVersion::new(1, 9), local),
            Ok(SchemaVersion::new(1, 4))
        );
        assert_eq!(negotiate(local, local), Ok(local));
    }

    #[test]
    fn rejects_a_major_version_mismatch() {
        let err = negotiate(SchemaVersion::new(2, 0), CURRENT_SCHEMA_VERSION)
            .expect_err("major mismatch must fail");
        assert_eq!(
            err,
            NegotiationError::MajorMismatch {
                peer: SchemaVersion::new(2, 0),
                local: CURRENT_SCHEMA_VERSION,
            }
        );
    }

    #[test]
    fn error_registry_codes_are_unique_and_resolvable() {
        let mut codes: Vec<i32> = ERROR_REGISTRY.iter().map(|spec| spec.code).collect();
        codes.sort_unstable();
        let unique = {
            let mut sorted = codes.clone();
            sorted.dedup();
            sorted
        };
        assert_eq!(codes, unique, "duplicate error code in the registry");
        for spec in ERROR_REGISTRY {
            assert_eq!(error_spec(spec.code), Some(spec));
            assert!(!spec.name.is_empty());
        }
        assert_eq!(error_spec(-1), None);
    }

    #[test]
    fn error_object_round_trips_and_omits_absent_data() {
        let err = ErrorObject::new(error_codes::POLICY_DENIED, "denied");
        let json = serde_json::to_value(&err).expect("serialize error object");
        assert_eq!(
            json,
            serde_json::json!({"code": -32002, "message": "denied"})
        );
        let decoded: ErrorObject = serde_json::from_value(json).expect("deserialize error object");
        assert_eq!(decoded, err);

        let with_data = ErrorObject::with_data(-32001, "down", serde_json::json!({"retry": 5}));
        let json = serde_json::to_value(&with_data).expect("serialize error object");
        assert_eq!(json["data"]["retry"], 5);
    }
}
