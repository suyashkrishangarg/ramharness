//! Errors the control plane returns to a client.
//!
//! Every error carries a stable JSON-RPC code from [`ram_protocol::error_codes`]
//! plus a machine-readable `kind` in `data`, so a script never has to parse the
//! message to decide what happened.

use ram_protocol::ErrorObject;
use ram_protocol::error_codes;

/// Failure of one control-plane request.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("session {0:?} does not exist")]
    SessionNotFound(String),
    #[error("session {0:?} already exists; resume it instead of starting it again")]
    SessionExists(String),
    #[error("session {0:?} is closed")]
    SessionClosed(String),
    #[error("a turn is already running in session {0:?}")]
    TurnBusy(String),
    #[error("unknown method {0:?}")]
    UnknownMethod(String),
    #[error("invalid params: {0}")]
    InvalidParams(String),
    #[error("provider {provider:?} is unavailable: {reason}")]
    ProviderUnavailable { provider: String, reason: String },
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("approval already resolved: {0}")]
    AlreadyResolved(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("MCP sign-in failed: {0}")]
    McpLogin(String),
    #[error("core error: {0}")]
    Core(#[from] ram_core::CoreError),
    #[error("event log error: {0}")]
    Events(#[from] ram_events::EventLogError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

impl ServerError {
    /// Stable JSON-RPC code for this failure.
    pub fn code(&self) -> i32 {
        match self {
            Self::SessionNotFound(_) => error_codes::SESSION_NOT_FOUND,
            Self::SessionExists(_) | Self::InvalidParams(_) => error_codes::INVALID_PARAMS,
            Self::SessionClosed(_) | Self::TurnBusy(_) => error_codes::ENGINE_UNAVAILABLE,
            Self::UnknownMethod(_) => error_codes::METHOD_NOT_FOUND,
            Self::ProviderUnavailable { .. } => error_codes::PROVIDER_UNAVAILABLE,
            Self::Unauthorized(_) => error_codes::UNAUTHORIZED,
            Self::AlreadyResolved(_) => error_codes::ALREADY_RESOLVED,
            Self::Core(ram_core::CoreError::Cancelled) => error_codes::CANCELLED,
            Self::Core(ram_core::CoreError::BudgetExhausted(_)) => error_codes::POLICY_DENIED,
            Self::Core(_)
            | Self::Events(_)
            | Self::Json(_)
            | Self::Io(_)
            | Self::Transport(_)
            | Self::McpLogin(_) => error_codes::INTERNAL_ERROR,
        }
    }

    /// Machine-readable discriminator carried in `error.data.kind`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SessionNotFound(_) => "session_not_found",
            Self::SessionExists(_) => "session_exists",
            Self::SessionClosed(_) => "session_closed",
            Self::TurnBusy(_) => "turn_busy",
            Self::UnknownMethod(_) => "method_not_found",
            Self::InvalidParams(_) => "invalid_params",
            Self::ProviderUnavailable { .. } => "provider_unavailable",
            Self::Unauthorized(_) => "unauthorized",
            Self::AlreadyResolved(_) => "already_resolved",
            Self::Transport(_) => "transport",
            Self::McpLogin(_) => "mcp_login_failed",
            Self::Core(ram_core::CoreError::Cancelled) => "cancelled",
            Self::Core(ram_core::CoreError::BudgetExhausted(_)) => "budget_exhausted",
            Self::Core(_) => "core",
            Self::Events(_) => "event_log",
            Self::Json(_) => "json",
            Self::Io(_) => "io",
        }
    }

    /// The wire error object.
    pub fn to_error_object(&self) -> ErrorObject {
        ErrorObject::with_data(
            self.code(),
            self.to_string(),
            serde_json::json!({ "kind": self.kind() }),
        )
    }
}

/// Why a provider could not be built or could not answer.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error(
        "unknown provider {0:?}; supported providers are raminfer, nim, openai, openrouter, gemini, ollama, compatible and the ones added with `ramharness providers add`"
    )]
    Unknown(String),
    #[error("provider {provider:?} cannot start: {reason}")]
    Setup { provider: String, reason: String },
    #[error(
        "provider {provider:?} needs a key: save one with `ramharness keys add {provider}`, or set {variable}"
    )]
    MissingKey { provider: String, variable: String },
    #[error("provider {provider:?} cannot reach {url}: {reason}")]
    Unreachable {
        provider: String,
        url: String,
        reason: String,
    },
    #[error("provider {provider:?} returned HTTP {status}: {body}")]
    Status {
        provider: String,
        status: u16,
        body: String,
    },
    #[error("provider {provider:?} stream failed: {reason}")]
    Stream { provider: String, reason: String },
    #[error("provider {provider:?} returned an empty reply")]
    Empty { provider: String },
    #[error("provider {provider:?} http error: {source}")]
    Http {
        provider: String,
        #[source]
        source: reqwest::Error,
    },
}

impl From<ProviderError> for ServerError {
    fn from(err: ProviderError) -> Self {
        let provider = provider_name(&err);
        Self::ProviderUnavailable {
            provider,
            reason: err.to_string(),
        }
    }
}

fn provider_name(err: &ProviderError) -> String {
    match err {
        ProviderError::Unknown(provider)
        | ProviderError::MissingKey { provider, .. }
        | ProviderError::Setup { provider, .. }
        | ProviderError::Unreachable { provider, .. }
        | ProviderError::Status { provider, .. }
        | ProviderError::Stream { provider, .. }
        | ProviderError::Empty { provider }
        | ProviderError::Http { provider, .. } => provider.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_session_has_its_own_code_and_kind() {
        let err = ServerError::SessionNotFound("abc".to_string());
        assert_eq!(err.code(), error_codes::SESSION_NOT_FOUND);
        assert_eq!(err.kind(), "session_not_found");
        let object = err.to_error_object();
        assert_eq!(object.data.expect("data")["kind"], "session_not_found");
    }

    #[test]
    fn a_cancelled_turn_maps_to_the_cancelled_code() {
        let err = ServerError::Core(ram_core::CoreError::Cancelled);
        assert_eq!(err.code(), error_codes::CANCELLED);
        assert_eq!(err.kind(), "cancelled");
    }

    #[test]
    fn a_budget_failure_is_a_policy_denial() {
        let err = ServerError::Core(ram_core::CoreError::BudgetExhausted("turns"));
        assert_eq!(err.code(), error_codes::POLICY_DENIED);
    }
}
