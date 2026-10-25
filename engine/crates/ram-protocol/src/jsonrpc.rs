//! Versioned JSON-RPC 2.0 wire types for the Ramya engine protocol.
//!
//! The wire shape follows JSON-RPC 2.0: a request carries `jsonrpc`, `id`,
//! `method` and optional `params`; a response carries `jsonrpc`, `id` and
//! exactly one of `result`/`error`; a notification is a request without an
//! `id`. Every type derives [`schemars::JsonSchema`] and the combined schema is
//! committed as `schema/ram-protocol.schema.json` (see [`crate::schema`]).

use crate::CURRENT_SCHEMA_VERSION;
use crate::SchemaVersion;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// The JSON-RPC version string carried by every request and response.
pub const JSONRPC_VERSION: &str = "2.0";

/// Correlation id: an opaque string or number, never null.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::String(s) => write!(f, "{s}"),
        }
    }
}

/// A malformed request or response payload.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("`jsonrpc` must be \"2.0\", found {0:?}")]
    BadVersion(String),
    #[error("`method` must be a non-empty string")]
    EmptyMethod,
    #[error("a response carries `result` or `error`, never both and never neither")]
    BadResponseShape,
}

/// A JSON-RPC request object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: RequestId,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcRequest {
    pub fn new(id: RequestId, method: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            method: method.into(),
            params: None,
        }
    }

    /// Checks the wire invariants that hold for every request.
    pub fn validate(&self) -> Result<(), WireError> {
        if self.jsonrpc != JSONRPC_VERSION {
            return Err(WireError::BadVersion(self.jsonrpc.clone()));
        }
        if self.method.is_empty() {
            return Err(WireError::EmptyMethod);
        }
        Ok(())
    }
}

/// A JSON-RPC response object: `result` or `error`, exactly one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: RequestId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<crate::ErrorObject>,
}

impl JsonRpcResponse {
    pub fn result(id: RequestId, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: RequestId, error: crate::ErrorObject) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }

    /// Checks the wire invariants that hold for every response.
    pub fn validate(&self) -> Result<(), WireError> {
        if self.jsonrpc != JSONRPC_VERSION {
            return Err(WireError::BadVersion(self.jsonrpc.clone()));
        }
        if self.result.is_some() == self.error.is_some() {
            return Err(WireError::BadResponseShape);
        }
        Ok(())
    }
}

/// A JSON-RPC notification: a request without an id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcNotification {
    pub fn new(method: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            method: method.into(),
            params: None,
        }
    }

    /// Checks the wire invariants that hold for every notification.
    pub fn validate(&self) -> Result<(), WireError> {
        if self.jsonrpc != JSONRPC_VERSION {
            return Err(WireError::BadVersion(self.jsonrpc.clone()));
        }
        if self.method.is_empty() {
            return Err(WireError::EmptyMethod);
        }
        Ok(())
    }
}

/// What an engine can do. Unknown capabilities in a peer's hello are ignored.
///
/// Capabilities are additive only: a field is never removed, only deprecated.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Capabilities {
    /// The engine streams durable events to subscribers.
    pub event_streaming: bool,
    /// The engine persists events to a durable append-only log.
    pub durable_event_log: bool,
    /// Large payloads are offloaded to a content-addressed blob store.
    pub blob_storage: bool,
    /// Torn-tail recovery marks interrupted tool executions.
    pub interrupted_tool_marking: bool,
}

impl Capabilities {
    /// The capabilities this build of the engine advertises.
    pub const ENGINE: Self = Self {
        event_streaming: true,
        durable_event_log: true,
        blob_storage: true,
        interrupted_tool_marking: true,
    };

    /// True when every capability in `other` is also present here.
    pub fn supports(&self, other: &Self) -> bool {
        (self.event_streaming || !other.event_streaming)
            && (self.durable_event_log || !other.durable_event_log)
            && (self.blob_storage || !other.blob_storage)
            && (self.interrupted_tool_marking || !other.interrupted_tool_marking)
    }
}

impl std::ops::BitAnd for Capabilities {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self {
            event_streaming: self.event_streaming && other.event_streaming,
            durable_event_log: self.durable_event_log && other.durable_event_log,
            blob_storage: self.blob_storage && other.blob_storage,
            interrupted_tool_marking: self.interrupted_tool_marking
                && other.interrupted_tool_marking,
        }
    }
}

/// Handshake sent by the client to the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Hello {
    /// Must be [`crate::PROTOCOL_NAME`].
    pub protocol: String,
    pub schema_version: SchemaVersion,
    #[serde(default)]
    pub capabilities: Capabilities,
}

impl Hello {
    pub fn new(schema_version: SchemaVersion, capabilities: Capabilities) -> Self {
        Self {
            protocol: crate::PROTOCOL_NAME.to_string(),
            schema_version,
            capabilities,
        }
    }
}

/// Handshake sent by the engine in reply to a [`Hello`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Welcome {
    pub schema_version: SchemaVersion,
    pub capabilities: Capabilities,
}

/// Validates a [`Hello`] and answers with the negotiated schema version and
/// the capabilities both peers share.
pub fn negotiate_handshake(hello: &Hello) -> Result<Welcome, crate::NegotiationError> {
    if hello.protocol != crate::PROTOCOL_NAME {
        return Err(crate::NegotiationError::UnknownProtocol {
            found: hello.protocol.clone(),
            expected: crate::PROTOCOL_NAME.to_string(),
        });
    }
    let schema_version = crate::negotiate(hello.schema_version, CURRENT_SCHEMA_VERSION)?;
    Ok(Welcome {
        schema_version,
        capabilities: Capabilities::ENGINE & hello.capabilities,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error_codes;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_request_round_trips_and_validates() {
        let request = {
            let mut it = JsonRpcRequest::new(RequestId::Number(7), "turn/start");
            it.params = Some(serde_json::json!({"thread_id": "t-1"}));
            it
        };
        let json = serde_json::to_value(&request).expect("serialize request");
        let decoded: JsonRpcRequest = serde_json::from_value(json).expect("deserialize request");
        assert_eq!(decoded, request);
        assert!(request.validate().is_ok());

        let mut bad = request;
        bad.jsonrpc = "1.0".to_string();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_response_carries_exactly_one_of_result_or_error() {
        let ok = JsonRpcResponse::result(
            RequestId::String("abc".to_string()),
            serde_json::Value::Bool(true),
        );
        assert!(ok.validate().is_ok());
        let err = JsonRpcResponse::error(
            RequestId::Number(1),
            crate::ErrorObject::new(error_codes::POLICY_DENIED, "denied"),
        );
        assert!(err.validate().is_ok());
        assert_ne!(ok, err);

        let both = JsonRpcResponse {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: RequestId::Number(2),
            result: Some(serde_json::Value::Null),
            error: Some(crate::ErrorObject::new(error_codes::INTERNAL_ERROR, "boom")),
        };
        assert!(both.validate().is_err());

        let mut neither = both.clone();
        neither.result = None;
        neither.error = None;
        assert!(neither.validate().is_err());

        let mut result_only = both;
        result_only.error = None;
        assert!(result_only.validate().is_ok());
    }

    #[test]
    fn capabilities_intersect_and_advertise() {
        let ours = Capabilities::ENGINE;
        assert!(ours.supports(&ours));

        let client = Capabilities {
            durable_event_log: true,
            ..Capabilities::default()
        };
        assert_eq!(ours & client, client);

        let bigger = Capabilities {
            durable_event_log: true,
            event_streaming: true,
            blob_storage: true,
            interrupted_tool_marking: true,
        };
        assert!(ours.supports(&bigger));

        let unsupported = Capabilities {
            event_streaming: true,
            durable_event_log: true,
            blob_storage: true,
            interrupted_tool_marking: false,
        };
        assert!(ours.supports(&unsupported));

        let empty = Capabilities::default();
        assert!(ours.supports(&empty));
        assert!(!empty.supports(&ours));
    }

    #[test]
    fn a_handshake_negotiates_and_intersects_capabilities() {
        let hello = Hello::new(
            SchemaVersion::new(1, 9),
            Capabilities {
                event_streaming: true,
                durable_event_log: true,
                blob_storage: true,
                interrupted_tool_marking: false,
            },
        );
        let welcome = negotiate_handshake(&hello).expect("handshake");
        assert_eq!(welcome.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            welcome.capabilities,
            Capabilities {
                event_streaming: true,
                durable_event_log: true,
                blob_storage: true,
                interrupted_tool_marking: false,
            }
        );

        let mut wrong_protocol = hello.clone();
        wrong_protocol.protocol = "something-else".to_string();
        assert!(matches!(
            negotiate_handshake(&wrong_protocol),
            Err(crate::NegotiationError::UnknownProtocol { .. })
        ));

        let mut future_major = hello;
        future_major.schema_version = SchemaVersion::new(2, 0);
        assert!(matches!(
            negotiate_handshake(&future_major),
            Err(crate::NegotiationError::MajorMismatch { .. })
        ));
    }
}
