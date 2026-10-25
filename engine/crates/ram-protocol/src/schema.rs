//! Committed JSON Schema for the engine protocol, plus the drift check.
//!
//! The schema is generated from the Rust types with `schemars` and committed to
//! `schema/ram-protocol.schema.json`. `cargo test -p ram-protocol` fails when
//! the committed file and the generated schema disagree, so a wire change
//! cannot ship without updating the schema.
//!
//! Regenerate after an intentional wire change:
//!
//! ```powershell
//! cd engine
//! cargo test -p ram-protocol --offline write_the_committed_schema -- --ignored
//! ```

use schemars::schema_for;
use serde_json::Value;

/// Path of the committed schema, relative to the crate root.
pub const SCHEMA_PATH: &str = "schema/ram-protocol.schema.json";

/// Generates the whole protocol schema as one JSON object.
pub fn protocol_schema() -> Value {
    let request = schema_for!(crate::jsonrpc::JsonRpcRequest);
    let response = schema_for!(crate::jsonrpc::JsonRpcResponse);
    let notification = schema_for!(crate::jsonrpc::JsonRpcNotification);
    let hello = schema_for!(crate::jsonrpc::Hello);
    let welcome = schema_for!(crate::jsonrpc::Welcome);
    let error = schema_for!(crate::ErrorObject);
    let capabilities = schema_for!(crate::jsonrpc::Capabilities);

    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Ramya engine protocol",
        "description": format!(
            "Versioned JSON-RPC 2.0 vocabulary for {} schema {}.",
            crate::PROTOCOL_NAME,
            crate::CURRENT_SCHEMA_VERSION,
        ),
        "protocol": crate::PROTOCOL_NAME,
        "schema_version": crate::CURRENT_SCHEMA_VERSION,
        "definitions": {
            "JsonRpcRequest": request,
            "JsonRpcResponse": response,
            "JsonRpcNotification": notification,
            "Hello": hello,
            "Welcome": welcome,
            "ErrorObject": error,
            "Capabilities": capabilities,
        },
        "error_codes": crate::ERROR_REGISTRY
            .iter()
            .map(|spec| serde_json::json!({
                "code": spec.code,
                "name": spec.name,
                "description": spec.description,
            }))
            .collect::<Vec<_>>(),
    })
}

/// Renders the schema the way it is committed: pretty, sorted keys, trailing
/// newline, LF line endings on every platform.
pub fn render_protocol_schema() -> String {
    let mut rendered = serde_json::to_string_pretty(&protocol_schema())
        .unwrap_or_else(|err| panic!("protocol schema must serialize: {err}"));
    rendered.push('\n');
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;

    fn committed_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SCHEMA_PATH)
    }

    /// Fails when the committed schema drifted from the Rust types.
    #[test]
    fn the_committed_schema_matches_the_types() {
        let expected = render_protocol_schema();
        let actual = std::fs::read_to_string(committed_path()).unwrap_or_else(|err| {
            panic!(
                "cannot read {SCHEMA_PATH}: {err}\n\
                 regenerate it with: cargo test -p ram-protocol --offline \
                 write_the_committed_schema -- --ignored"
            )
        });
        assert_eq!(
            actual.replace("\r\n", "\n"),
            expected,
            "committed protocol schema is stale; regenerate it with \
             `cargo test -p ram-protocol --offline write_the_committed_schema -- --ignored`"
        );
    }

    /// Regenerates the committed schema. Ignored so CI only ever checks it.
    #[test]
    #[ignore = "writes the committed schema file"]
    fn write_the_committed_schema() {
        let path = committed_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create schema dir");
        }
        std::fs::write(&path, render_protocol_schema()).expect("write schema");
    }
}
