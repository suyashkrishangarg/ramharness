//! The routing config file (`ramharness.routing.v1`, ADR 0025).
//!
//! ```json
//! {
//!   "schema": "ramharness.routing.v1",
//!   "default": "nim:qwen/qwen4-35b-a3b",
//!   "fallbacks": ["openrouter:z-ai/glm-5.3:free"],
//!   "summarizer": "nim:nvidia/nemotron-3.5-bolt-e4b",
//!   "escalate_to": "nim:qwen/qwen4-35b-a3b",
//!   "variants": { "nim:nvidia/nemotron-3.5-bolt-e4b": "variants/bolt.json" },
//!   "models": { "haiku": "nim:nvidia/nemotron-3.5-bolt-e4b", "opus": "nim:qwen/qwen4-35b-a3b" }
//! }
//! ```
//!
//! It is read from `--routing FILE`, else from `.ramharness/routing.json` in
//! the user's home folder (or `RAMHARNESS_USER_HOME`). Never from a
//! workspace: a cloned repository must not choose which provider receives
//! its code. Command-line flags win over the file. Variant paths are
//! relative to the file's folder. A variant key is `provider:model` or a
//! bare `provider` (any model of it); the exact key wins. `models` names
//! routes for the `model:` line of custom agents (`.claude/agents`), so an
//! agent written for Claude Code (`model: haiku`) runs on a chosen route.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;

use crate::ProviderSpec;

pub const SCHEMA: &str = "ramharness.routing.v1";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingConfig {
    #[serde(default)]
    pub schema: Option<String>,
    /// The route used when no provider is given on the command line.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub fallbacks: Vec<String>,
    #[serde(default)]
    pub summarizer: Option<String>,
    #[serde(default)]
    pub escalate_to: Option<String>,
    /// Route -> variant file.
    #[serde(default)]
    pub variants: BTreeMap<String, String>,
    /// Agent model name -> route, for custom agents' `model:` line.
    #[serde(default)]
    pub models: BTreeMap<String, String>,
    /// The folder relative variant paths start from.
    #[serde(skip)]
    pub base: PathBuf,
}

impl RoutingConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("routing file {}: {err}", path.display()))?;
        let mut config: Self = serde_json::from_str(&text)
            .map_err(|err| format!("routing file {}: {err}", path.display()))?;
        if let Some(schema) = &config.schema
            && schema != SCHEMA
        {
            return Err(format!(
                "routing file {}: schema must be {SCHEMA:?}, got {schema:?}",
                path.display()
            ));
        }
        config.base = path.parent().map(Path::to_path_buf).unwrap_or_default();
        for route in config
            .default
            .iter()
            .chain(&config.fallbacks)
            .chain(&config.summarizer)
            .chain(&config.escalate_to)
            .chain(config.variants.keys())
            .chain(config.models.values())
        {
            ProviderSpec::parse_route(route)
                .map_err(|err| format!("routing file {}: {route:?}: {err}", path.display()))?;
        }
        Ok(config)
    }

    /// The home folder's routing file, if there is one.
    pub fn discover() -> Result<Option<Self>, String> {
        match crate::provider::user_home().map(|home| home.join(".ramharness").join("routing.json"))
        {
            Some(path) if path.is_file() => Self::load(&path).map(Some),
            _ => Ok(None),
        }
    }

    /// The variant file for `route`: the exact `provider:model` key, else the
    /// bare provider key.
    pub fn variant_for(&self, route: &ProviderSpec) -> Option<PathBuf> {
        let key = route.route_key();
        let provider = key.split_once(':').map_or(key.as_str(), |(name, _)| name);
        self.variants
            .get(&key)
            .or_else(|| self.variants.get(provider))
            .map(|path| self.base.join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("routing.json");
        std::fs::write(&path, text).unwrap_or_else(|err| panic!("write: {err}"));
        path
    }

    #[test]
    fn a_config_loads_and_finds_variants_by_route() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("tempdir: {err}"));
        let path = write(
            dir.path(),
            r#"{"schema": "ramharness.routing.v1", "default": "nim:qwen/qwen4-35b-a3b",
                "fallbacks": ["openrouter:z-ai/glm-5.3:free"],
                "variants": {"nim:nvidia/nemotron-3.5-bolt-e4b": "v/bolt.json", "gemini": "v/gemini.json"}}"#,
        );
        let config = RoutingConfig::load(&path).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.default.as_deref(), Some("nim:qwen/qwen4-35b-a3b"));
        let bolt = ProviderSpec::parse_route("nim:nvidia/nemotron-3.5-bolt-e4b")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            config.variant_for(&bolt),
            Some(dir.path().join("v/bolt.json"))
        );
        let gemini = ProviderSpec::parse_route("gemini:gemini-3.5-flash-lite")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            config.variant_for(&gemini),
            Some(dir.path().join("v/gemini.json"))
        );
        let qwen = ProviderSpec::parse_route("nim:qwen/qwen4-35b-a3b")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.variant_for(&qwen), None);
    }

    #[test]
    fn bad_configs_are_refused() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("tempdir: {err}"));
        for text in [
            r#"{"schema": "ramharness.routing.v9"}"#,
            r#"{"default": "nosuchprovider:x"}"#,
            r#"{"fallback": ["nim"]}"#,
            r#"{"models": {"haiku": "nosuchprovider:x"}}"#,
        ] {
            let path = write(dir.path(), text);
            assert!(RoutingConfig::load(&path).is_err(), "{text}");
        }
    }
}
