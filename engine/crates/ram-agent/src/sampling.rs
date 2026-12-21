//! How the model answers: its reasoning effort and temperature (ADR 0056).
//!
//! Both are unset by default, which sends nothing and leaves the provider's
//! own defaults. A session's settings are shared by its loop, its subagents
//! and the server, and a change applies from the next model call.

use std::sync::Mutex;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

/// How long a reasoning model thinks before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    /// Answer without thinking first, where the model allows it.
    Off,
    Low,
    Medium,
    High,
    /// The most the provider offers.
    Max,
}

impl Effort {
    pub const NAMES: &'static str = "off, low, medium, high or max";

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "max" | "xhigh" => Some(Self::Max),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Max => "max",
        }
    }

    /// The word a provider's `reasoning_effort` uses.
    fn wire(self, provider: &str) -> &'static str {
        match self {
            Self::Off => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            // Only these two have a step above `high`.
            Self::Max if matches!(provider, "openai" | "openrouter") => "xhigh",
            Self::Max => "high",
        }
    }
}

/// The sampling temperature, 0 to 2, kept in hundredths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Temperature(u16);

impl Temperature {
    pub fn new(value: f64) -> Option<Self> {
        (0.0..=2.0)
            .contains(&value)
            .then(|| Self((value * 100.0).round() as u16))
    }

    pub fn value(self) -> f64 {
        f64::from(self.0) / 100.0
    }
}

/// One session's settings; `None` is the provider's default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sampling {
    pub effort: Option<Effort>,
    pub temperature: Option<Temperature>,
}

impl Sampling {
    /// Reads the two settings as a client or a flag gives them.
    pub fn parse(effort: Option<&str>, temperature: Option<f64>) -> Result<Self, String> {
        Ok(Self {
            effort: effort
                .map(|text| {
                    Effort::parse(text)
                        .ok_or_else(|| format!("unknown effort {text:?}; use {}", Effort::NAMES))
                })
                .transpose()?,
            temperature: temperature
                .map(|value| {
                    Temperature::new(value)
                        .ok_or_else(|| format!("temperature {value} is not between 0 and 2"))
                })
                .transpose()?,
        })
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// `{effort, temperature}` with only the settings that are set.
    pub fn json(&self) -> Map<String, Value> {
        let mut map = Map::new();
        if let Some(effort) = self.effort {
            map.insert("effort".to_string(), json!(effort.as_str()));
        }
        if let Some(temperature) = self.temperature {
            map.insert("temperature".to_string(), json!(temperature.value()));
        }
        map
    }

    /// Adds the settings to a Chat Completions body, in the provider's words.
    pub(crate) fn add_to_body(self, provider: &str, body: &mut Map<String, Value>) {
        if let Some(effort) = self.effort {
            let word = effort.wire(provider);
            if provider == "openrouter" {
                // One shape for every model behind it.
                body.insert("reasoning".to_string(), json!({ "effort": word }));
            } else {
                body.insert("reasoning_effort".to_string(), json!(word));
            }
        }
        if let Some(temperature) = self.temperature {
            body.insert("temperature".to_string(), json!(temperature.value()));
        }
    }

    /// What is left after a provider refused a request with `error`: without
    /// the setting the error names, or without either when it names neither.
    pub(crate) fn without_refused(self, error: &str) -> Self {
        let error = error.to_ascii_lowercase();
        let temperature = self.temperature.is_some() && error.contains("temperature");
        let effort = self.effort.is_some()
            && ["reasoning", "effort", "thinking"]
                .iter()
                .any(|word| error.contains(word));
        if !temperature && !effort {
            return Self::default();
        }
        Self {
            effort: self.effort.filter(|_| !effort),
            temperature: self.temperature.filter(|_| !temperature),
        }
    }
}

/// A session's settings, changed between model calls.
#[derive(Debug, Default)]
pub struct SharedSampling(Mutex<Sampling>);

impl SharedSampling {
    pub fn new(sampling: Sampling) -> Self {
        Self(Mutex::new(sampling))
    }

    pub fn get(&self) -> Sampling {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn set(&self, sampling: Sampling) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sampling;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn body(sampling: Sampling, provider: &str) -> Value {
        let mut body = Map::new();
        sampling.add_to_body(provider, &mut body);
        Value::Object(body)
    }

    #[test]
    fn unset_settings_send_nothing() {
        assert_eq!(body(Sampling::default(), "nim"), json!({}));
    }

    #[test]
    fn each_provider_gets_its_own_words() {
        let max = Sampling::parse(Some("max"), Some(0.2)).expect("valid");
        assert_eq!(
            body(max, "openai"),
            json!({"reasoning_effort": "xhigh", "temperature": 0.2})
        );
        assert_eq!(
            body(max, "nim"),
            json!({"reasoning_effort": "high", "temperature": 0.2})
        );
        let off = Sampling::parse(Some("off"), None).expect("valid");
        assert_eq!(
            body(off, "openrouter"),
            json!({"reasoning": {"effort": "none"}})
        );
        assert_eq!(body(off, "gemini"), json!({"reasoning_effort": "none"}));
    }

    #[test]
    fn a_refusal_drops_the_setting_it_names() {
        let both = Sampling::parse(Some("low"), Some(1.0)).expect("valid");
        let left = both.without_refused("Unsupported value: 'temperature' does not support 1");
        assert_eq!(left.json(), *json!({"effort": "low"}).as_object().unwrap());
        let left = both.without_refused("Unknown name \"reasoning_effort\"");
        assert_eq!(
            left.json(),
            *json!({"temperature": 1.0}).as_object().unwrap()
        );
        assert!(both.without_refused("bad request").is_default());
    }

    #[test]
    fn wrong_values_say_what_is_allowed() {
        assert!(
            Sampling::parse(Some("huge"), None)
                .unwrap_err()
                .contains("off, low, medium")
        );
        assert!(Sampling::parse(None, Some(2.5)).is_err());
        assert!(Sampling::parse(None, Some(f64::NAN)).is_err());
    }
}
