//! Model providers behind the [`ram_core::TurnProvider`] seam.
//!
//! Two providers ship in C1.5:
//!
//! - [`echo`] is deterministic and offline. Scripts and tests use it to prove
//!   the CLI, the server and resume without a network or a key.
//! - [`openai`] speaks the OpenAI-compatible Chat Completions wire protocol.
//!   NIM is the development provider: requests go straight to the provider,
//!   there is no gateway in the engine path, and the key is read from the
//!   environment at build time, never stored in a session.

pub mod echo;
pub mod openai;

use std::sync::Arc;

use ram_core::TurnProvider;

use crate::error::ProviderError;

pub use echo::EchoProvider;
pub use openai::OpenAiCompatibleProvider;

/// Provider id recorded in `session.started`.
pub const NIM_PROVIDER_NAME: &str = "nim";
/// NIM's OpenAI-compatible base URL. Development and testing only.
pub const NIM_BASE_URL: &str = "https://integrate.api.nvidia.com/v1";
/// Environment variable that holds the NIM key.
pub const NIM_ENV_KEY: &str = "NVIDIA_API_KEY";
/// Primary development model.
pub const NIM_DEFAULT_MODEL: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";
/// Smaller, faster development model.
pub const NIM_LIGHTNING_MODEL: &str = "nvidia/nemotron-3.5-lightning-30b-a3b";
/// Overrides [`NIM_BASE_URL`] for a local compatible server.
pub const NIM_BASE_URL_ENV: &str = "RAMHARNESS_NIM_BASE_URL";

/// Which provider a session runs against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderSpec {
    /// Deterministic offline provider.
    Echo,
    /// OpenAI-compatible Chat Completions provider.
    Nim { base_url: String, model: String },
}

impl ProviderSpec {
    /// Resolves a provider name.
    pub fn parse(name: &str, model: Option<&str>) -> Result<Self, ProviderError> {
        match name {
            "echo" => Ok(Self::Echo),
            NIM_PROVIDER_NAME => Ok(Self::Nim {
                base_url: std::env::var(NIM_BASE_URL_ENV)
                    .unwrap_or_else(|_| NIM_BASE_URL.to_string()),
                model: model.unwrap_or(NIM_DEFAULT_MODEL).to_string(),
            }),
            other => Err(ProviderError::Unknown(other.to_string())),
        }
    }

    /// Stable provider name, also recorded in the session log.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Echo => "echo",
            Self::Nim { .. } => NIM_PROVIDER_NAME,
        }
    }

    /// Model id, when the provider has one.
    pub fn model(&self) -> Option<&str> {
        match self {
            Self::Echo => None,
            Self::Nim { model, .. } => Some(model),
        }
    }

    /// Base URL, when the provider is remote.
    pub fn base_url(&self) -> Option<&str> {
        match self {
            Self::Echo => None,
            Self::Nim { base_url, .. } => Some(base_url),
        }
    }

    /// Environment variable that must hold the key, when one is needed.
    pub fn key_env(&self) -> Option<&'static str> {
        match self {
            Self::Echo => None,
            Self::Nim { .. } => Some(NIM_ENV_KEY),
        }
    }

    /// Whether the provider can run right now.
    pub fn is_configured(&self) -> bool {
        match self.key_env() {
            None => true,
            Some(variable) => std::env::var_os(variable).is_some_and(|value| !value.is_empty()),
        }
    }

    /// Builds the provider instance a session will run against.
    pub fn build(&self) -> Result<Arc<dyn TurnProvider>, ProviderError> {
        match self {
            Self::Echo => Ok(Arc::new(EchoProvider::new())),
            Self::Nim { base_url, model } => {
                let key = std::env::var(NIM_ENV_KEY).map_err(|_| ProviderError::MissingKey {
                    provider: NIM_PROVIDER_NAME.to_string(),
                    variable: NIM_ENV_KEY.to_string(),
                })?;
                if key.trim().is_empty() {
                    return Err(ProviderError::MissingKey {
                        provider: NIM_PROVIDER_NAME.to_string(),
                        variable: NIM_ENV_KEY.to_string(),
                    });
                }
                Ok(Arc::new(OpenAiCompatibleProvider::new(
                    NIM_PROVIDER_NAME,
                    base_url.clone(),
                    model.clone(),
                    key,
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_is_always_configured() {
        let spec = ProviderSpec::parse("echo", None).expect("echo");
        assert_eq!(spec.name(), "echo");
        assert!(spec.is_configured());
        assert!(spec.model().is_none());
        assert!(spec.build().is_ok());
    }

    #[test]
    fn nim_defaults_to_the_primary_model_and_reports_its_key() {
        let spec = ProviderSpec::parse("nim", None).expect("nim");
        assert_eq!(spec.name(), "nim");
        assert_eq!(spec.model(), Some(NIM_DEFAULT_MODEL));
        assert_eq!(spec.key_env(), Some(NIM_ENV_KEY));
        assert_eq!(spec.base_url(), Some(NIM_BASE_URL));
    }

    #[test]
    fn an_unknown_provider_is_rejected_by_name() {
        let err = ProviderSpec::parse("openai", None).expect_err("unknown provider");
        assert!(matches!(err, ProviderError::Unknown(name) if name == "openai"));
    }
}
