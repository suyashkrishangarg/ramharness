//! The models each provider offers, for model pickers (`ramharness models`).

use std::time::Duration;

use ram_agent::sampling::EFFORTS;
use ram_agent::sampling::SETTINGS;
use serde_json::Value;
use serde_json::json;

use super::ProviderSpec;
use super::chatgpt;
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

/// Reads the list of a ChatGPT plan, which has another shape and says which
/// models are meant to be chosen. Its order is OpenAI's own, best first.
fn parse_plan(answer: &Value) -> Vec<ModelInfo> {
    let words = |entry: &Value, key: &str, inner: &str| -> Option<Vec<String>> {
        let list = entry[key].as_array()?.iter();
        Some(
            list.filter_map(|item| item.as_str().or_else(|| item[inner].as_str()))
                .map(str::to_string)
                .collect(),
        )
    };
    answer["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["visibility"] == "list")
        .filter_map(|entry| {
            let levels = words(entry, "supported_reasoning_levels", "effort");
            let settings = SETTINGS
                .iter()
                .filter(|setting| setting.taken_by(chatgpt::NAME))
                .map(|setting| setting.name)
                .filter(|name| *name != "verbosity" || entry["support_verbosity"] != false)
                .collect();
            Some(ModelInfo {
                id: entry["slug"].as_str()?.to_string(),
                name: entry["display_name"].as_str().map(str::to_string),
                context_window: entry["context_window"].as_u64(),
                reasoning: levels.as_ref().map(|levels| !levels.is_empty()),
                vision: words(entry, "input_modalities", "type")
                    .map(|kinds| kinds.iter().any(|kind| kind == "image")),
                settings: Some(settings),
                efforts: levels.map(|levels| {
                    EFFORTS
                        .iter()
                        .copied()
                        .filter(|ours| {
                            let theirs = if *ours == "off" { "none" } else { *ours };
                            levels.iter().any(|level| level == theirs)
                        })
                        .collect()
                }),
                ..ModelInfo::default()
            })
        })
        .collect()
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
    let plan = spec.name() == chatgpt::NAME;
    let key = if plan {
        let home = super::user_home().ok_or("there is no home folder")?;
        Some(chatgpt::token(&home).await?)
    } else {
        let keys = spec.key().map_err(|err| err.to_string())?;
        ram_agent::keys::Keys::new(keys.as_deref()).pick()
    };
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
        let what = if plan { "sign-in" } else { "key" };
        return Err(format!("refused the {what} (HTTP {})", status.as_u16()));
    }
    if !status.is_success() {
        return Err(format!("answered HTTP {}", status.as_u16()));
    }
    let answer: Value = response
        .json()
        .await
        .map_err(|err| format!("sent an unreadable list: {}", err.without_url()))?;
    Ok(if plan {
        parse_plan(&answer)
    } else {
        parse(&answer)
    })
}

/// Whether this answer means that the key is wrong, and not something else
/// about the request: Gemini says so with a 400, and a 403 can also mean that
/// a good key may not use one model.
fn is_refusal(status: u16, body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    match status {
        401 => true,
        403 => !body.contains("model"),
        400 => body.contains("api key") || body.contains("api_key"),
        _ => false,
    }
}

/// The ends of those of `keys` that `provider` does not accept; none when it
/// cannot be asked. Some providers list their models for anyone, so each key
/// is tried with a chat that has no messages: a good key gets a complaint
/// about that, and nothing is used up.
pub async fn refused_keys(provider: &str, keys: &str) -> Vec<String> {
    let Ok(spec) = ProviderSpec::parse(provider, None) else {
        return Vec::new();
    };
    let (Some(base), Some(model)) = (spec.base_url(), spec.model()) else {
        return Vec::new();
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return Vec::new();
    };
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let ask = json!({ "model": model, "messages": [], "max_tokens": 1 });
    let tried = ram_agent::keys::split(keys).into_iter().map(|key| {
        let request = client.post(&url).bearer_auth(&key).json(&ask);
        async move {
            let response = request.send().await.ok()?;
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            is_refusal(status, &body).then(|| super::keys::end(&key))
        }
    });
    let tried = futures::future::join_all(tried).await;
    tried.into_iter().flatten().collect()
}

/// Every provider (or the one named) with its models, all asked at once.
/// A provider without its key is listed as not configured and not asked.
/// The one named also has its keys tried: `refused` has the ends of those
/// that it does not accept.
pub async fn catalog(only: Option<&str>) -> Result<Value, super::ProviderError> {
    // `nvidia` is `nim`: the list knows it by its own name.
    let known = only
        .map(|name| ProviderSpec::parse(name, None))
        .transpose()?;
    let only = known.as_ref().map(ProviderSpec::name);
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
                let (listed, refused) = futures::join!(list(&spec), async {
                    match (only, spec.key()) {
                        (Some(name), Ok(Some(keys))) => refused_keys(name, &keys).await,
                        _ => Vec::new(),
                    }
                });
                if !refused.is_empty() {
                    entry["refused"] = json!(refused);
                }
                match listed {
                    Ok(models) => {
                        named.retain(|own| models.iter().all(|model| model.id != own.id));
                        named.extend(models);
                        // Which models a plan has changes; ours may be gone.
                        if spec.name() == chatgpt::NAME
                            && let Some(first) = named.first()
                            && named
                                .iter()
                                .all(|model| Some(model.id.as_str()) != spec.model())
                        {
                            entry["default_model"] = json!(first.id);
                        }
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
    fn a_wrong_key_is_told_from_other_complaints() {
        assert!(is_refusal(401, ""));
        assert!(is_refusal(403, r#"{"detail":"Authorization failed"}"#));
        assert!(is_refusal(
            400,
            r#"{"message":"Please pass a valid API key"}"#
        ));
        assert!(!is_refusal(403, "this project has no access to the model"));
        assert!(!is_refusal(400, "The 'messages' field cannot be empty"));
        assert!(!is_refusal(429, "slow down"));
    }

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
    fn a_plans_list_keeps_its_order_and_what_may_be_chosen() {
        let models = parse_plan(&json!({"models": [
            {"slug": "gpt-z", "display_name": "GPT Z", "visibility": "list",
             "context_window": 272000, "support_verbosity": false,
             "supported_reasoning_levels": [{"effort": "none"}, {"effort": "high"}],
             "input_modalities": ["text", "image"]},
            {"slug": "gpt-hidden", "visibility": "hide"},
            {"slug": "gpt-a", "display_name": "GPT A", "visibility": "list"},
        ]}));
        assert_eq!(
            models.iter().map(ModelInfo::json).collect::<Vec<_>>(),
            [
                json!({"id": "gpt-z", "name": "GPT Z", "context_window": 272000,
                       "reasoning": true, "vision": true,
                       "settings": ["effort", "parallel_tool_calls"], "efforts": ["off", "high"]}),
                json!({"id": "gpt-a", "name": "GPT A",
                       "settings": ["effort", "verbosity", "parallel_tool_calls"]}),
            ]
        );
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_empty() {
        assert!(parse(&json!({"detail": "no"})).is_empty());
    }
}
