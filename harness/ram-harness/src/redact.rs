//! Redaction for trace bundles and gateway logs.
//!
//! The Harness Lab records prompts, responses and harness events so a run can be
//! replayed. It must never record a credential. Every string written to a trace
//! goes through [`Redactor::redact`], which removes the known environment
//! secrets and any token that looks like a provider key.

/// Prefixes that introduce a credential inline, with the minimum token length
/// that makes the match credible. Short words such as `sk-learn` must survive.
const TOKEN_PREFIXES: [(&str, usize); 5] = [
    ("nvapi-", 16),
    ("sk-ant-", 16),
    ("sk-", 20),
    ("AIza", 30),
    ("Bearer ", 8),
];

/// Replaces credentials in free text with `<redacted>`.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    /// Build a redactor for the current process environment.
    pub fn from_env() -> Self {
        let mut redactor = Self::default();
        for name in [
            "NVIDIA_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "GEMINI_API_KEY",
            "OPENROUTER_API_KEY",
        ] {
            if let Ok(value) = std::env::var(name) {
                redactor.add_secret(value);
            }
        }
        redactor
    }

    /// Register one exact secret value.
    pub fn add_secret(&mut self, secret: impl Into<String>) {
        let secret = secret.into();
        if secret.len() >= 8 {
            self.secrets.push(secret);
        }
    }

    /// Redact exact secrets first, then provider-shaped tokens.
    pub fn redact(&self, input: &str) -> String {
        let mut output = input.to_string();
        for secret in &self.secrets {
            output = output.replace(secret, "<redacted>");
        }
        scrub_prefixed_tokens(&output)
    }
}

fn scrub_prefixed_tokens(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    'outer: while !rest.is_empty() {
        for (prefix, minimum) in TOKEN_PREFIXES {
            if let Some(after) = rest.strip_prefix(prefix) {
                let end = after
                    .char_indices()
                    .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')))
                    .map(|(index, _)| index)
                    .unwrap_or(after.len());
                if end >= minimum {
                    output.push_str("<redacted>");
                    rest = &after[end..];
                    continue 'outer;
                }
            }
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            output.push(ch);
            rest = chars.as_str();
        }
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_secret_is_removed() {
        let mut redactor = Redactor::default();
        redactor.add_secret("nvapi-abcdefghijklmnop");
        let text = redactor.redact("auth=nvapi-abcdefghijklmnop done");
        assert_eq!(text, "auth=<redacted> done");
    }

    #[test]
    fn provider_shaped_token_is_removed() {
        let redactor = Redactor::default();
        let text = redactor.redact("key sk-ant-api03-abcdef123456 and Bearer abcdef1234567890");
        assert_eq!(text, "key <redacted> and <redacted>");
    }

    #[test]
    fn ordinary_text_survives() {
        let redactor = Redactor::default();
        let text = redactor.redact("task: create hello.txt with sk-learn notes");
        assert_eq!(text, "task: create hello.txt with sk-learn notes");
    }

    #[test]
    fn short_values_are_not_registered() {
        let mut redactor = Redactor::default();
        redactor.add_secret("abc");
        assert_eq!(redactor.redact("abc"), "abc");
    }
}
