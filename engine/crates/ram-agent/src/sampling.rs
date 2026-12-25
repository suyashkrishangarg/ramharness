//! How the model answers: its effort, temperature and every other setting a
//! provider's API takes (ADR 0056).
//!
//! Settings are unset by default, which sends nothing and leaves the
//! provider's own defaults. One table, [`SETTINGS`], says what each is, what
//! it takes and which providers know it; the clients draw their controls from
//! it. A setting that is not in the table is sent as it was given, so a new
//! one works before we know it. A session's settings are shared by its loop,
//! its subagents and the server, and a change applies from the next call.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

/// What a setting takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Number {
        min: f64,
        max: f64,
        step: f64,
    },
    Whole {
        min: i64,
        max: i64,
    },
    Choice(&'static [&'static str]),
    Switch,
    /// Up to four pieces of text.
    Texts,
}

/// One setting a provider's API takes.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    pub name: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    /// Providers whose API documents it (`openrouter` says it per model).
    pub providers: &'static [&'static str],
}

const ALL: &[&str] = &[
    "raminfer",
    "nim",
    "openai",
    "openrouter",
    "gemini",
    "ollama",
    "compatible",
];

/// How long a model thinks, least first. Which of them a model takes is up to
/// it; one it refuses is replaced by the next lower ([`Sampling::lower_effort`]).
pub const EFFORTS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub const SETTINGS: &[Setting] = &[
    Setting {
        name: "effort",
        label: "Effort",
        help: "How long it thinks before it answers",
        kind: Kind::Choice(EFFORTS),
        providers: ALL,
    },
    Setting {
        name: "temperature",
        label: "Temperature",
        help: "Low is steady and exact, high is more varied",
        kind: Kind::Number {
            min: 0.0,
            max: 2.0,
            step: 0.1,
        },
        providers: ALL,
    },
    Setting {
        name: "thinking_budget",
        label: "Thinking limit",
        help: "The most tokens it may spend on thinking",
        kind: Kind::Whole {
            min: 0,
            max: 1_000_000,
        },
        providers: &["nim", "openrouter"],
    },
    Setting {
        name: "top_p",
        label: "Top P",
        help: "Picks only from the likeliest words that add up to this share",
        kind: Kind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.05,
        },
        providers: ALL,
    },
    Setting {
        name: "top_k",
        label: "Top K",
        help: "Picks only from this many of the likeliest words",
        kind: Kind::Whole { min: 0, max: 1000 },
        providers: &["raminfer", "nim", "openrouter", "compatible"],
    },
    Setting {
        name: "min_p",
        label: "Min P",
        help: "Leaves out words this much less likely than the best one",
        kind: Kind::Number {
            min: 0.0,
            max: 1.0,
            step: 0.01,
        },
        providers: &["raminfer", "nim", "openrouter", "compatible"],
    },
    Setting {
        name: "frequency_penalty",
        label: "Frequency penalty",
        help: "Above 0, words it used often become less likely",
        kind: Kind::Number {
            min: -2.0,
            max: 2.0,
            step: 0.1,
        },
        providers: &["nim", "openai", "openrouter", "ollama", "compatible"],
    },
    Setting {
        name: "presence_penalty",
        label: "Presence penalty",
        help: "Above 0, words it used at all become less likely",
        kind: Kind::Number {
            min: -2.0,
            max: 2.0,
            step: 0.1,
        },
        providers: &["nim", "openai", "openrouter", "ollama", "compatible"],
    },
    Setting {
        name: "repetition_penalty",
        label: "Repetition penalty",
        help: "Above 1, it repeats itself less",
        kind: Kind::Number {
            min: 0.0,
            max: 2.0,
            step: 0.05,
        },
        providers: &["nim", "openrouter", "compatible"],
    },
    Setting {
        name: "max_tokens",
        label: "Longest answer",
        help: "The most tokens in one answer, thinking included",
        kind: Kind::Whole {
            min: 1,
            max: 1_000_000,
        },
        providers: ALL,
    },
    Setting {
        name: "stop",
        label: "Stop words",
        help: "It stops writing when it reaches one of these",
        kind: Kind::Texts,
        providers: ALL,
    },
    Setting {
        name: "seed",
        label: "Seed",
        help: "The same number gives closer to the same answer again",
        kind: Kind::Whole {
            min: 0,
            max: i64::MAX,
        },
        providers: &[
            "raminfer",
            "nim",
            "openai",
            "openrouter",
            "ollama",
            "compatible",
        ],
    },
    Setting {
        name: "verbosity",
        label: "Verbosity",
        help: "How much it writes",
        kind: Kind::Choice(&["low", "medium", "high"]),
        providers: &["openai", "openrouter"],
    },
    Setting {
        name: "service_tier",
        label: "Service tier",
        help: "Flex is cheaper and slower, priority costs more and is faster",
        kind: Kind::Choice(&["auto", "default", "flex", "priority"]),
        providers: &["openai"],
    },
    Setting {
        name: "parallel_tool_calls",
        label: "Several tools at once",
        help: "Whether it may ask for more than one tool in a step",
        kind: Kind::Switch,
        providers: &["nim", "openai", "openrouter", "compatible"],
    },
];

/// Body fields the harness itself writes.
const RESERVED: &[&str] = &[
    "ignored",
    "messages",
    "model",
    "n",
    "session_id",
    "stream",
    "stream_options",
    "tool_choice",
    "tools",
];

impl Setting {
    pub fn named(name: &str) -> Option<&'static Self> {
        SETTINGS.iter().find(|setting| setting.name == name)
    }

    /// Whether `provider`'s API takes it. One the user added is a compatible
    /// server.
    pub fn taken_by(&self, provider: &str) -> bool {
        // A ChatGPT plan's route refuses the rest (`responses`).
        if provider == "chatgpt" {
            return matches!(self.name, "effort" | "verbosity" | "parallel_tool_calls");
        }
        let provider = if ALL.contains(&provider) {
            provider
        } else {
            "compatible"
        };
        self.providers.contains(&provider)
    }

    /// For clients: what to draw. `raminfer` and others share the shape.
    pub fn json(&self) -> Value {
        let mut value = json!({
            "name": self.name,
            "label": self.label,
            "help": self.help,
        });
        let kind = match self.kind {
            Kind::Number { min, max, step } => {
                json!({"kind": "number", "min": min, "max": max, "step": step})
            }
            Kind::Whole { min, max } => json!({"kind": "whole", "min": min, "max": max}),
            Kind::Choice(choices) => json!({"kind": "choice", "choices": choices}),
            Kind::Switch => json!({"kind": "switch"}),
            Kind::Texts => json!({"kind": "texts"}),
        };
        if let (Value::Object(value), Value::Object(kind)) = (&mut value, kind) {
            value.extend(kind);
        }
        value
    }

    /// The value as it is kept, or what is allowed.
    fn check(&self, value: &Value) -> Result<Value, String> {
        let name = self.name;
        match self.kind {
            Kind::Number { min, max, .. } => value
                .as_f64()
                .filter(|number| (min..=max).contains(number))
                // Keeps 0.1 + 0.2 from reaching a provider as 0.30000000000000004.
                .map(|number| json!((number * 1000.0).round() / 1000.0))
                .ok_or_else(|| format!("{name} {value} is not between {min} and {max}")),
            Kind::Whole { min, max } => value
                .as_i64()
                .filter(|number| (min..=max).contains(number))
                .map(|number| json!(number))
                .ok_or_else(|| format!("{name} {value} is not a whole number from {min} up")),
            Kind::Choice(choices) => {
                let word = value.as_str().unwrap_or_default().trim().to_lowercase();
                let word = match (name, word.as_str()) {
                    ("effort", "none") => "off",
                    (_, word) => word,
                };
                choices
                    .contains(&word)
                    .then(|| json!(word))
                    .ok_or_else(|| format!("unknown {name} {value}; use {}", choices.join(", ")))
            }
            Kind::Switch => value
                .is_boolean()
                .then(|| value.clone())
                .ok_or_else(|| format!("{name} is true or false")),
            Kind::Texts => {
                let list: Vec<Value> = match value {
                    Value::String(text) => vec![json!(text)],
                    Value::Array(list) => list.clone(),
                    _ => Vec::new(),
                };
                let fine = (1..=4).contains(&list.len())
                    && list
                        .iter()
                        .all(|item| item.as_str().is_some_and(|text| !text.is_empty()));
                fine.then(|| json!(list))
                    .ok_or_else(|| format!("{name} takes one to four pieces of text"))
            }
        }
    }
}

/// One session's settings by name; an absent one is the provider's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sampling(BTreeMap<String, Value>);

impl Sampling {
    /// Reads settings as a client or a flag gives them. `null` unsets one.
    pub fn parse(given: &Map<String, Value>) -> Result<Self, String> {
        let mut settings = BTreeMap::new();
        for (name, value) in given {
            if value.is_null() {
                continue;
            }
            if RESERVED.contains(&name.as_str()) {
                return Err(format!("{name} is set by ramharness"));
            }
            let value = match Setting::named(name) {
                Some(setting) => setting.check(value)?,
                None => value.clone(),
            };
            settings.insert(name.clone(), value);
        }
        Ok(Self(settings))
    }

    /// `value` as typed on a command line: JSON where it is JSON, else text.
    pub fn typed(value: &str) -> Value {
        serde_json::from_str(value).unwrap_or_else(|_| json!(value))
    }

    pub(crate) fn effort(&self) -> Option<&str> {
        self.0.get("effort").and_then(Value::as_str)
    }

    /// The same without a thought before the answer.
    pub(crate) fn unthinking(&self) -> Self {
        let mut quick = self.clone();
        quick.0.insert("effort".to_string(), json!("off"));
        quick.0.remove("thinking_budget");
        quick
    }

    /// With the next lower effort, or without one when the model takes no
    /// level near it.
    pub(crate) fn lower_effort(&self) -> Self {
        let mut left = self.clone();
        let next = match self.effort() {
            Some("max") => "xhigh",
            Some("xhigh") => "high",
            Some("minimal") => "low",
            _ => {
                left.0.remove("effort");
                return left;
            }
        };
        left.0.insert("effort".to_string(), json!(next));
        left
    }

    pub fn is_default(&self) -> bool {
        self.0.is_empty()
    }

    /// The settings that are set, by name.
    pub fn json(&self) -> Map<String, Value> {
        self.0.clone().into_iter().collect()
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub(crate) fn without<'a>(&self, names: impl IntoIterator<Item = &'a String>) -> Self {
        let mut left = self.clone();
        for name in names {
            left.0.remove(name);
        }
        left
    }

    /// Adds the settings to a Chat Completions body, in the provider's words.
    pub(crate) fn add_to_body(&self, provider: &str, body: &mut Map<String, Value>) {
        let mut reasoning = Map::new();
        for (name, value) in &self.0 {
            match (name.as_str(), provider) {
                ("effort", _) => {
                    let word = match value.as_str().unwrap_or_default() {
                        "off" => "none",
                        word => word,
                    };
                    if provider == "openrouter" {
                        // One shape for every model behind it.
                        reasoning.insert("effort".to_string(), json!(word));
                    } else {
                        body.insert("reasoning_effort".to_string(), json!(word));
                    }
                }
                ("thinking_budget", "openrouter") => {
                    // It takes a limit or an effort, not both; the limit is exact.
                    reasoning.remove("effort");
                    reasoning.insert("max_tokens".to_string(), value.clone());
                }
                ("thinking_budget", _) => {
                    body.insert("reasoning_budget".to_string(), value.clone());
                }
                ("max_tokens", "openai") => {
                    body.insert("max_completion_tokens".to_string(), value.clone());
                }
                _ => {
                    body.insert(name.clone(), value.clone());
                }
            }
        }
        if !reasoning.is_empty() {
            body.insert("reasoning".to_string(), Value::Object(reasoning));
        }
    }

    /// What is left after a provider refused a request with `error`: without
    /// the settings the error names, or without any when it names none. An
    /// effort few models take is lowered first.
    pub(crate) fn without_refused(&self, error: &str) -> Self {
        let error = error.to_ascii_lowercase();
        let named = |name: &String| match name.as_str() {
            "effort" => ["reasoning_effort", "effort", "thinking"]
                .iter()
                .any(|word| error.contains(word)),
            "thinking_budget" => error.contains("budget"),
            "max_tokens" => error.contains("max_tokens") || error.contains("max_completion_tokens"),
            other => error.contains(other),
        };
        let refused: Vec<&String> = self.0.keys().filter(|name| named(name)).collect();
        let steps = matches!(self.effort(), Some("max" | "xhigh" | "minimal"));
        if refused.is_empty() {
            return if steps {
                self.lower_effort()
            } else {
                Self::default()
            };
        }
        if steps && refused.iter().any(|name| *name == "effort") {
            let others: Vec<&String> = refused
                .into_iter()
                .filter(|name| *name != "effort")
                .collect();
            return self.lower_effort().without(others);
        }
        self.without(refused)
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
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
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

    fn settings(value: Value) -> Sampling {
        Sampling::parse(value.as_object().expect("an object")).expect("valid settings")
    }

    fn body(value: Value, provider: &str) -> Value {
        let mut body = Map::new();
        settings(value).add_to_body(provider, &mut body);
        Value::Object(body)
    }

    #[test]
    fn unset_settings_send_nothing() {
        assert_eq!(body(json!({"effort": null}), "nim"), json!({}));
    }

    #[test]
    fn each_provider_gets_its_own_words() {
        let given = json!({"effort": "max", "temperature": 0.2, "max_tokens": 9});
        assert_eq!(
            body(given.clone(), "openai"),
            json!({"reasoning_effort": "max", "temperature": 0.2, "max_completion_tokens": 9})
        );
        assert_eq!(
            body(given, "nim"),
            json!({"reasoning_effort": "max", "temperature": 0.2, "max_tokens": 9})
        );
        assert_eq!(
            body(json!({"effort": "off"}), "openrouter"),
            json!({"reasoning": {"effort": "none"}})
        );
        let limited = json!({"effort": "low", "thinking_budget": 500});
        assert_eq!(
            body(limited.clone(), "openrouter"),
            json!({"reasoning": {"max_tokens": 500}})
        );
        assert_eq!(
            body(limited, "nim"),
            json!({"reasoning_effort": "low", "reasoning_budget": 500})
        );
    }

    #[test]
    fn a_setting_we_do_not_know_is_sent_as_it_is() {
        assert_eq!(
            body(json!({"top_a": 0.1, "logit_bias": {"5": 1}}), "openrouter"),
            json!({"top_a": 0.1, "logit_bias": {"5": 1}})
        );
    }

    #[test]
    fn a_refusal_drops_only_the_settings_it_names() {
        let both = settings(json!({"effort": "low", "temperature": 1.0, "min_p": 0.1}));
        let left = both.without_refused("Unsupported value: 'temperature' does not support 1");
        assert_eq!(left, settings(json!({"effort": "low", "min_p": 0.1})));
        let left = both
            .without_refused("The min_p and logit_bias sampling parameters are not yet supported");
        assert_eq!(left, settings(json!({"effort": "low", "temperature": 1.0})));
        let left = both.without_refused("Unknown name \"reasoning_effort\"");
        assert_eq!(left, settings(json!({"temperature": 1.0, "min_p": 0.1})));
        assert!(both.without_refused("bad request").is_default());
    }

    #[test]
    fn an_effort_few_models_take_is_lowered_before_it_is_dropped() {
        let given = settings(json!({"effort": "max", "top_p": 0.9}));
        let lower = given.without_refused("Invalid request");
        assert_eq!(lower, settings(json!({"effort": "xhigh", "top_p": 0.9})));
        let lower = lower.without_refused("Thinking level XHIGH is not supported");
        assert_eq!(lower, settings(json!({"effort": "high", "top_p": 0.9})));
        assert!(lower.without_refused("Invalid request").is_default());
    }

    #[test]
    fn an_added_provider_takes_what_a_compatible_server_takes() {
        let takes = |name: &str, provider: &str| {
            Setting::named(name).is_some_and(|setting| setting.taken_by(provider))
        };
        assert!(takes("min_p", "groq") && takes("effort", "groq"));
        assert!(!takes("service_tier", "groq") && takes("service_tier", "openai"));
    }

    #[test]
    fn wrong_values_say_what_is_allowed() {
        for (given, said) in [
            (json!({"effort": "huge"}), "off, minimal, low"),
            (json!({"temperature": 2.5}), "between 0 and 2"),
            (json!({"top_k": 1.5}), "whole number"),
            (json!({"stop": []}), "one to four"),
            (json!({"parallel_tool_calls": "yes"}), "true or false"),
            (json!({"messages": []}), "set by ramharness"),
        ] {
            let error = Sampling::parse(given.as_object().expect("an object")).unwrap_err();
            assert!(error.contains(said), "{error}");
        }
    }

    #[test]
    fn typed_values_are_json_or_text() {
        assert_eq!(Sampling::typed("0.5"), json!(0.5));
        assert_eq!(Sampling::typed("high"), json!("high"));
        assert_eq!(Sampling::typed("[\"a\"]"), json!(["a"]));
    }
}
