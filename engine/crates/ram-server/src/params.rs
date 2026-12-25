//! Typed method parameters.
//!
//! Parameters are decoded from the request's `params` value. A method with no
//! required parameters accepts an absent `params`; an object with unknown
//! fields is rejected so a typo in a script fails loudly instead of being
//! silently ignored.

use ram_protocol::SchemaVersion;
use ram_protocol::jsonrpc::Hello;
use serde::Deserialize;
use serde_json::Value;

use crate::error::ServerError;

/// Decodes `params` as `T`, treating an absent value as `{}`.
pub(crate) fn decode<T>(params: Option<Value>) -> Result<T, ServerError>
where
    T: serde::de::DeserializeOwned + Default,
{
    let value = params.unwrap_or(Value::Object(serde_json::Map::new()));
    serde_json::from_value(value).map_err(|err| ServerError::InvalidParams(err.to_string()))
}

/// `initialize`: either absent (the client takes the defaults) or a full
/// [`Hello`] handshake.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeParams {
    pub protocol: Option<String>,
    pub schema_version: Option<SchemaVersion>,
    #[serde(default)]
    pub capabilities: ram_protocol::jsonrpc::Capabilities,
}

impl InitializeParams {
    /// Converts a partial handshake into the protocol's [`Hello`].
    pub fn into_hello(self) -> Result<Option<Hello>, ServerError> {
        let Some(schema_version) = self.schema_version else {
            return Ok(None);
        };
        let protocol = self
            .protocol
            .unwrap_or_else(|| ram_protocol::PROTOCOL_NAME.to_string());
        Ok(Some(Hello {
            protocol,
            schema_version,
            capabilities: self.capabilities,
        }))
    }
}

/// `session/start`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartParams {
    /// Generated when absent.
    pub session_id: Option<String>,
    pub agent_id: Option<String>,
    /// Provider name; defaults to the server's configured provider.
    pub provider: Option<String>,
}

/// `session/resume`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeParams {
    pub session_id: String,
    /// Provider name, as for `session/start`: the chat may use another one
    /// than the server's, which may have no key.
    #[serde(default)]
    pub provider: Option<String>,
}

/// `session/cancel`, `session/end`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionParams {
    pub session_id: String,
}

/// `session/fork`: a new session that starts as a copy of another.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForkParams {
    pub session_id: String,
    /// The `seq` of the `turn.started` to stop before; absent copies every
    /// finished turn.
    #[serde(default)]
    pub before_seq: Option<u64>,
}

/// `session/title`: a short name for a chat.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitleParams {
    pub session_id: String,
    /// `provider:model` that is asked.
    pub model: String,
}

/// `session/jobs`: what runs in the background, after stopping `stop`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsParams {
    pub session_id: String,
    #[serde(default)]
    pub stop: Option<String>,
}

/// `session/steer`: words for the session's running turn.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SteerParams {
    pub session_id: String,
    pub message: String,
}

/// `team/message`: a message from the user to one of the session's
/// teammates.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamMessageParams {
    pub session_id: String,
    pub to: String,
    pub message: String,
}

/// `session/mode`: either field changes that part of the mode; neither
/// only reads it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeParams {
    pub session_id: String,
    pub plan: Option<bool>,
    /// `read-only`, `workspace-write`, `danger-full-access` or
    /// `sandbox-only` (no permission mode).
    pub permission_mode: Option<String>,
}

/// `session/rewind`: restore the workspace to a checkpoint a turn took
/// before it first changed files (ADR 0011).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewindParams {
    pub session_id: String,
    /// The checkpoint id from a `checkpoint.created` event; the latest when
    /// absent.
    #[serde(default)]
    pub checkpoint: Option<u64>,
    /// Restore the files; without it only the plan is returned.
    #[serde(default)]
    pub apply: bool,
}

/// `session/model`: switch a session's model from its next turn.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddDirParams {
    pub session_id: String,
    /// The folder, absolute or relative to the workspace.
    pub directory: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelParams {
    pub session_id: String,
    /// `provider:model`, or `provider` for its default model.
    pub model: String,
    /// Answers a `PreModelSwitch` hook that asks for confirmation.
    #[serde(default)]
    pub confirm: bool,
    /// Whether the model takes images, when the client knows (the model
    /// list says so for some providers); else its name decides.
    #[serde(default)]
    pub vision: Option<bool>,
    /// The model's context window in tokens, when the client knows it.
    #[serde(default)]
    pub context_window: Option<u64>,
}

/// `session/settings`: how the model answers, from its next call. The values
/// replace all that were set; an absent one is the provider's default.
#[derive(Debug, Default, Deserialize)]
pub struct SettingsParams {
    pub session_id: String,
    /// By name, as `ram_agent::sampling::SETTINGS` lists them.
    #[serde(flatten)]
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// `mcp/login` and `mcp/logout`: an HTTP MCP server by name.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerParams {
    pub name: String,
}

/// `session/prompt`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptParams {
    pub session_id: String,
    pub prompt: String,
    /// Images sent with the prompt, as `data:image/...;base64,` URLs (PNG,
    /// JPEG, GIF or WebP; at most [`MAX_PROMPT_IMAGES`], each at most 5 MB).
    #[serde(default)]
    pub images: Vec<String>,
}

/// How many images one prompt may carry.
pub const MAX_PROMPT_IMAGES: usize = 20;

/// Checks `session/prompt` images; the error says which one and why.
pub fn check_prompt_images(images: &[String]) -> Result<(), String> {
    if images.len() > MAX_PROMPT_IMAGES {
        return Err(format!(
            "{} images sent; a prompt may carry at most {MAX_PROMPT_IMAGES}",
            images.len()
        ));
    }
    for (index, url) in images.iter().enumerate() {
        let number = index + 1;
        let data = ["png", "jpeg", "gif", "webp"]
            .iter()
            .find_map(|kind| url.strip_prefix(&format!("data:image/{kind};base64,")))
            .ok_or_else(|| {
                format!("image {number} is not a data:image/(png|jpeg|gif|webp);base64, URL")
            })?;
        let bytes = data.len() / 4 * 3;
        if bytes as u64 > ram_agent::image::MAX_IMAGE_BYTES {
            return Err(format!(
                "image {number} is {} KB; images up to {} KB can be sent",
                bytes / 1024,
                ram_agent::image::MAX_IMAGE_BYTES / 1024
            ));
        }
        if data.is_empty()
            || !data
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            return Err(format!("image {number} is not valid base64"));
        }
    }
    Ok(())
}

/// `session/events`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsParams {
    pub session_id: String,
    /// First sequence number to return; defaults to the whole session.
    #[serde(default)]
    pub since: Option<u64>,
}

/// `session/list`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    pub limit: u32,
}

impl Default for ListParams {
    fn default() -> Self {
        Self {
            limit: default_limit(),
        }
    }
}

/// `session/attach`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachParams {
    pub session_id: String,
    pub client_id: Option<String>,
}

/// `approval/request`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequestParams {
    pub session_id: String,
    pub tool: String,
    pub summary: String,
    pub arguments: Value,
    pub timeout_secs: Option<u64>,
}

/// `approval/resolve`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalResolveParams {
    pub approval_id: u64,
    pub decision: String,
    pub arguments: Option<Value>,
    pub reason: Option<String>,
}

/// `ping`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PingParams {}

fn default_limit() -> u32 {
    50
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_params_decode_to_defaults() {
        let params: ListParams = decode(None).expect("defaults");
        assert_eq!(params.limit, 50);
        let start: StartParams = decode(None).expect("defaults");
        assert!(start.session_id.is_none());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let err = decode::<SessionParams>(Some(serde_json::json!({
            "session_id": "a",
            "extra": true,
        })))
        .expect_err("unknown field must fail");
        assert_eq!(err.kind(), "invalid_params");
    }

    #[test]
    fn initialize_without_a_schema_takes_the_defaults() {
        let params: InitializeParams = decode(None).expect("defaults");
        assert!(params.into_hello().expect("hello").is_none());
    }

    #[test]
    fn initialize_with_a_schema_builds_a_hello() {
        let params: InitializeParams = decode(Some(serde_json::json!({
            "schema_version": {"major": 1, "minor": 0},
        })))
        .expect("params");
        let hello = params.into_hello().expect("hello").expect("a handshake");
        assert_eq!(hello.protocol, ram_protocol::PROTOCOL_NAME);
        assert_eq!(hello.schema_version, SchemaVersion::new(1, 0));
    }
}
