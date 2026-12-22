//! The models each provider offers, for model pickers (`ramharness models`).

use std::time::Duration;

use ram_agent::sampling::EFFORTS;
use ram_agent::sampling::SETTINGS;
use serde_json::Value;
use serde_json::json;

use super::ProviderSpec;
use super::custom;
use super::families;

const TIMEOUT: Duration = Duration::from_secs(12);
/// A local server is either there at once or not running.
const LOCAL_CONNECT: Duration = Duration::from_millis(800);

/// One model of a provider's list. Fields besides the id are known only
/// when the provider says them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    /// Whether it takes a reasoning effort.
    pub reasoning: Option<bool>,
    /// Whether it takes images.
    pub vision: Option<bool>,
    pub free: Option<bool>,
    /// When it came out, in Unix seconds.
    pub created: Option<u64>,
    /// The settings it takes, by our names.
    pub settings: Option<Vec<&'static str>>,
    /// The effort levels it takes, least first.
    pub efforts: Option<Vec<&'static str>>,
}

impl ModelInfo {
    fn json(&self) -> Value {
        let mut value = json!({ "id": self.id });
        if let Some(name) = &self.name {
            value["name"] = json!(name);
        }
        if let Some(window) = self.context_window {
            value["context_window"] = json!(window);
        }
        for (key, flag) in [
            ("reasoning", self.reasoning),
            ("vision", self.vision),
            ("free", self.free),
        ] {
            if let Some(flag) = flag {
                value[key] = json!(flag);
            }
        }
        if let Some(created) = self.created {
            value["created"] = json!(created);
        }
        if let Some(settings) = &self.settings {
            value["settings"] = json!(settings);
        }
        if let Some(efforts) = &self.efforts {
            value["efforts"] = json!(efforts);
        }
        value
    }
}

/// Reads an OpenAI-style `GET /models` answer, keeping the models that chat.
fn parse(answer: &Value) -> Vec<ModelInfo> {
    let mut models: Vec<ModelInfo> = answer["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            // Gemini lists `models/<id>` and takes the bare id.
            let id = entry["id"].as_str()?;
            let id = id.strip_prefix("models/").unwrap_or(id);
            if !chats(id) {
                return None;
            }
            let has = |pointer: &str, word: &str| {
                entry
                    .pointer(pointer)
                    .and_then(Value::as_array)
                    .map(|list| list.iter().any(|item| item.as_str() == Some(word)))
            };
            Some(ModelInfo {
                id: id.to_string(),
                name: ["name", "display_name"]
                    .iter()
                    .find_map(|key| entry[*key].as_str())
                    .filter(|name| *name != id)
                    .map(str::to_string),
                context_window: ["context_length", "context_window", "max_model_len"]
                    .iter()
                    .find_map(|key| entry[*key].as_u64()),
                reasoning: has("/supported_parameters", "reasoning"),
                vision: has("/architecture/input_modalities", "image"),
                free: entry
                    .pointer("/pricing/prompt")
                    .and_then(Value::as_str)
                    .map(|price| price.parse::<f64>() == Ok(0.0)),
                created: entry["created"].as_u64(),
                settings: entry["supported_parameters"].as_array().map(|named| {
                    let takes = |word: &str| named.iter().any(|item| item.as_str() == Some(word));
                    SETTINGS
                        .iter()
                        .map(|setting| setting.name)
                        .filter(|name| match *name {
                            "effort" | "thinking_budget" => takes("reasoning"),
                            other => takes(other),
                        })
                        .collect()
                }),
                efforts: entry
                    .pointer("/reasoning/supported_efforts")
                    .and_then(Value::as_array)
                    .map(|said| {
                        EFFORTS
                            .iter()
                            .copied()
                            .filter(|ours| {
                                let theirs = if *ours == "off" { "none" } else { *ours };
                                said.iter().any(|item| item.as_str() == Some(theirs))
                            })
                            .collect()
                    }),
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    // One date for every model (NVIDIA's list) says nothing about any of them.
    if models
        .windows(2)
        .all(|pair| pair[0].created == pair[1].created)
    {
        for model in &mut models {
            model.created = None;
        }
    }
    models
}

/// Drops ids whose name says they embed, rank, draw, speak or moderate.
fn chats(id: &str) -> bool {
    const OTHER: &[&str] = &[
        "embed",
        "rerank",
        "whisper",
        "tts",
        "dall-e",
        "image-gen",
        "gpt-image",
        "imagen",
        "veo",
        "sora",
        "moderation",
        "guard",
        "transcribe",
        "realtime",
        "retriever",
        "reward",
        "bge-",
        "clip",
        "stable-diffusion",
        "parakeet",
        "canary",
        "lyria",
        "-audio",
        "gliner",
        "translate",
        "-detector",
    ];
    let id = id.to_ascii_lowercase();
    !OTHER.iter().any(|word| id.contains(word))
}

/// `provider`'s models, or why they cannot be listed.
async fn list(spec: &ProviderSpec) -> Result<Vec<ModelInfo>, String> {
    let base = spec.base_url().ok_or("this provider has no models")?;
    let key = spec.key().map_err(|err| err.to_string())?;
    let local = base.contains("127.0.0.1") || base.contains("localhost");
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(if local { LOCAL_CONNECT } else { TIMEOUT })
        .build()
        .map_err(|err| err.to_string())?;
    let mut request = client.get(format!("{}/models", base.trim_end_matches('/')));
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(|err| {
        if local && err.is_connect() {
            "not running".to_string()
        } else {
            format!("could not be reached: {}", err.without_url())
        }
    })?;
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(format!("refused the key (HTTP {})", status.as_u16()));
    }
    if !status.is_success() {
        return Err(format!("answered HTTP {}", status.as_u16()));
    }
    let answer: Value = response
        .json()
        .await
        .map_err(|err| format!("sent an unreadable list: {}", err.without_url()))?;
    Ok(parse(&answer))
}

/// Every provider (or the one named) with its models, all asked at once.
/// A provider without its key is listed as not configured and not asked.
pub async fn catalog(only: Option<&str>) -> Result<Value, super::ProviderError> {
    if let Some(name) = only {
        ProviderSpec::parse(name, None)?;
    }
    let added = super::user_home()
        .and_then(|home| custom::load(&home).ok())
        .unwrap_or_default();
    let added = &added;
    let asked = families()
        .into_iter()
        .filter(|family| only.is_none_or(|name| name == family.name))
        .filter_map(|family| ProviderSpec::parse(family.name, None).ok())
        .map(|spec| async move {
            let configured = spec.is_configured();
            let mut entry = json!({
                "name": spec.name(),
                "configured": configured,
                "default_model": spec.model(),
                "settings": SETTINGS
                    .iter()
                    .filter(|setting| setting.taken_by(spec.name()))
                    .map(|setting| {
                        let mut said = setting.json();
                        // Gemini's API has no level above `xhigh`.
                        if setting.name == "effort" && spec.name() == "gemini" {
                            said["choices"] = json!(EFFORTS[..EFFORTS.len() - 1]);
                        }
                        said
                    })
                    .collect::<Vec<_>>(),
                "models": [],
            });
            // Models the user named, for a server that lists none or not all.
            let mut named: Vec<ModelInfo> = Vec::new();
            if let Some(own) = added.get(spec.name()) {
                entry["title"] = json!(own.title.as_deref().unwrap_or(spec.name()));
                entry["base_url"] = json!(own.base_url);
                entry["key_env"] = json!(spec.key_env());
                entry["added"] = json!(own.models);
                named.extend(own.models.iter().map(|id| ModelInfo {
                    id: id.clone(),
                    ..ModelInfo::default()
                }));
            }
            if configured {
                match list(&spec).await {
                    Ok(models) => {
                        named.retain(|own| models.iter().all(|model| model.id != own.id));
                        named.extend(models);
                    }
                    Err(error) => entry["error"] = json!(error),
                }
            }
            entry["models"] = named.iter().map(ModelInfo::json).collect();
            entry
        });
    Ok(json!({ "providers": futures::future::join_all(asked).await }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn reads_what_a_provider_says_and_drops_models_that_do_not_chat() {
        let models = parse(&json!({"data": [
            {"id": "z/plain", "created": 5},
            {"id": "a/rich", "created": 7, "name": "Rich", "context_length": 200000,
             "supported_parameters": ["reasoning", "tools"],
             "reasoning": {"supported_efforts": ["xhigh", "low", "none", "new"]},
             "architecture": {"input_modalities": ["text"]},
             "pricing": {"prompt": "0"}},
            {"id": "models/gemini-3.5-flash"},
            {"id": "text-embedding-3-small"},
            {"id": "z/plain"},
        ]}));
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a/rich", "gemini-3.5-flash", "z/plain"]);
        assert_eq!(
            models[0].json(),
            json!({"id": "a/rich", "name": "Rich", "context_window": 200000,
                   "reasoning": true, "vision": false, "free": true, "created": 7,
                   "settings": ["effort", "thinking_budget"],
                   "efforts": ["off", "low", "xhigh"]})
        );
        assert_eq!(models[2].json(), json!({"id": "z/plain", "created": 5}));
        let same = parse(&json!({"data": [{"id": "a", "created": 1}, {"id": "b", "created": 1}]}));
        assert_eq!(same[0].json(), json!({"id": "a"}));
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_empty() {
        assert!(parse(&json!({"detail": "no"})).is_empty());
    }
}
