//! The provider-neutral base prompt and the provider profile overlay.
//!
//! The base prompt is the part every provider sees. It must not name a vendor
//! or a model: provider-specific wording belongs in an overlay, and only the
//! `nim` profile has one today. The separation is a hard boundary, not a style
//! preference — a leaked vendor token in the base layer changes the prompt hash
//! for every provider and couples the engine to one endpoint.

/// The provider-neutral system prompt.
pub const BASE_SYSTEM_PROMPT: &str = "\
You are ramharness, a coding agent working directly in a user's repository.

Operating rules:
- Read the relevant code before you change it. Prefer the smallest correct change.
- Every claim about the workspace must come from a tool result in this session. Do not invent file contents, command output or test results.
- Use the provided tools for file access and commands. Do not assume network access.
- Keep changes consistent with the surrounding code: naming, structure, error handling and tests.
- Run the narrowest check that proves a change, then the broader check before you call the work done.
- A failed tool call is data. Read the error, correct the call and continue.
- Never expose secrets. Do not print environment variables, keys or tokens.
- Preserve user work. Investigate unfamiliar files before deleting or overwriting them.
- When a task is ambiguous, state the assumption you are making and proceed unless the assumption could destroy work.
- Report what changed, what you verified and what remains. Short, concrete, no filler.

Context rules:
- The conversation history is authoritative. A constraint from the user remains in force until the user withdraws it.
- Volatile facts such as the date, working directory and git state appear only in the volatile section.
- If the context was compacted, the summary describes earlier turns. Treat it as a pointer, not as a replacement for a constraint.";

/// The `nim` provider profile overlay.
///
/// This is the only place where endpoint and model wording is allowed. It is
/// appended after the base prompt for the `nim` profile and never appears in
/// [`BASE_SYSTEM_PROMPT`].
pub const NIM_OVERLAY: &str = "\
## Provider profile: nim

You are served through an OpenAI-compatible Chat Completions endpoint backed by
NVIDIA Nemotron.

- Emit tool calls as structured JSON. Do not wrap them in prose.
- Keep reasoning brief and in the reasoning channel when the endpoint supports it.
- If a response is truncated, continue from the last complete sentence.
- The endpoint may rate-limit. A retryable 429 is not a task failure.";

/// Returns the `nim` provider profile overlay.
pub fn nim_overlay() -> &'static str {
    NIM_OVERLAY
}

/// A rendered prompt plus the profile that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposedPrompt {
    pub provider: String,
    pub text: String,
    pub overlay_applied: bool,
}

/// Chooses the base prompt and the provider profile overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptComposer {
    provider: String,
}

impl PromptComposer {
    /// Builds a composer for a provider id. Matching is ASCII case-insensitive.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into().to_ascii_lowercase(),
        }
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// Whether this provider has a profile overlay.
    pub fn has_overlay(&self) -> bool {
        self.provider == "nim"
    }

    /// Composes the system prompt. The base is byte-identical for every
    /// provider; only the overlay differs.
    pub fn compose(&self) -> ComposedPrompt {
        if self.has_overlay() {
            ComposedPrompt {
                provider: self.provider.clone(),
                text: format!("{BASE_SYSTEM_PROMPT}\n\n{}", nim_overlay()),
                overlay_applied: true,
            }
        } else {
            ComposedPrompt {
                provider: self.provider.clone(),
                text: BASE_SYSTEM_PROMPT.to_string(),
                overlay_applied: false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const VENDOR_TOKENS: [&str; 5] = ["nim", "nemotron", "nvidia", "openai", "chat completions"];

    #[test]
    fn the_base_prompt_is_provider_neutral() {
        let lower = BASE_SYSTEM_PROMPT.to_ascii_lowercase();
        for token in VENDOR_TOKENS {
            assert!(
                !lower.contains(token),
                "base prompt leaks provider token `{token}`"
            );
        }
    }

    #[test]
    fn the_nim_overlay_carries_the_provider_wording() {
        let lower = nim_overlay().to_ascii_lowercase();
        assert!(lower.contains("nemotron"));
        assert!(lower.contains("nvidia"));
        assert!(lower.contains("openai-compatible"));
    }

    #[test]
    fn a_nim_composition_applies_the_overlay() {
        let prompt = PromptComposer::new("NIM").compose();
        assert!(prompt.overlay_applied);
        assert_eq!(prompt.provider, "nim");
        assert!(prompt.text.starts_with(BASE_SYSTEM_PROMPT));
        assert!(prompt.text.ends_with(nim_overlay()));
    }

    #[test]
    fn another_provider_gets_only_the_base() {
        let prompt = PromptComposer::new("echo").compose();
        assert!(!prompt.overlay_applied);
        assert_eq!(prompt.text, BASE_SYSTEM_PROMPT);
    }

    #[test]
    fn every_provider_shares_the_same_base_prefix() {
        let echo = PromptComposer::new("echo").compose();
        let nim = PromptComposer::new("nim").compose();
        assert!(nim.text.starts_with(&echo.text));
        assert_ne!(echo.text, nim.text);
    }
}
