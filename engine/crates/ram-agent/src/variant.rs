//! Harness variants: profile changes as data, so the Harness Lab can
//! measure them and the evolve loop can propose them (ADR 0024).
//!
//! A variant changes what the self-improvement literature found matters
//! most, tools, middleware and memory, plus the prompt's working rules:
//!
//! ```json
//! {"schema": "ramharness.variant.v1", "name": "rules-for-small-models",
//!  "rules": ["Create a file with edit: empty old_string, the whole content as new_string."],
//!  "lessons": ["Verification compares bytes: write exactly the requested text, no trailing notes."],
//!  "tool_descriptions": {"apply_patch": "..."},
//!  "disabled_tools": ["apply_patch"],
//!  "max_steps": 30, "meter": false,
//!  "clear_tool_outputs_at": 0.5, "compact_at": 0.8, "keep_recent_steps": 3,
//!  "max_output_share": 0.25}
//! ```
//!
//! Every field is optional; unknown fields are refused so a typo cannot
//! silently change nothing.

use std::path::Path;

use serde::Deserialize;
use serde::Serialize;

use crate::profile::Profile;

pub const SCHEMA: &str = "ramharness.variant.v1";

/// Limits that keep a proposed variant inside sane bounds.
const MAX_RULES: usize = 20;
const MAX_TEXT: usize = 600;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Why this variant exists (written by the evolve loop's proposer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// Working rules appended to the system prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// Long-term memory: lessons from earlier runs, appended under their
    /// own heading.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lessons: Vec<String>,
    /// Replacement descriptions, by tool name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tool_descriptions: std::collections::BTreeMap<String, String>,
    /// Tools removed from the profile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meter: Option<bool>,
    /// Share of the window at which older tool outputs are cleared; 0 turns
    /// clearing off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_tool_outputs_at: Option<f64>,
    /// Share of the window at which the context is summarized; 0 turns
    /// threshold summaries off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_recent_steps: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_share: Option<f64>,
    /// How many steps in a row may go without a long thought
    /// ([`Profile::quick_steps`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_steps: Option<u32>,
}

impl Variant {
    /// Reads and checks a variant file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read variant {}: {err}", path.display()))?;
        Self::parse(&text).map_err(|err| format!("variant {}: {err}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let variant: Self = serde_json::from_str(text).map_err(|err| err.to_string())?;
        variant.check()?;
        Ok(variant)
    }

    /// Refuses values outside their ranges.
    pub fn check(&self) -> Result<(), String> {
        if let Some(schema) = &self.schema
            && schema != SCHEMA
        {
            return Err(format!("schema must be {SCHEMA:?}, got {schema:?}"));
        }
        if self.rules.len() + self.lessons.len() > MAX_RULES {
            return Err(format!("at most {MAX_RULES} rules and lessons together"));
        }
        let texts = self
            .rules
            .iter()
            .chain(&self.lessons)
            .chain(self.tool_descriptions.values());
        if let Some(long) = texts.into_iter().find(|text| text.len() > MAX_TEXT) {
            return Err(format!(
                "a rule, lesson or description is longer than {MAX_TEXT} bytes: {:?}…",
                long.chars().take(40).collect::<String>()
            ));
        }
        if let Some(steps) = self.max_steps
            && !(4..=200).contains(&steps)
        {
            return Err(format!("max_steps must be 4..=200, got {steps}"));
        }
        for (name, share) in [
            ("clear_tool_outputs_at", self.clear_tool_outputs_at),
            ("compact_at", self.compact_at),
        ] {
            if let Some(share) = share
                && !(0.0..=0.95).contains(&share)
            {
                return Err(format!("{name} must be 0..=0.95, got {share}"));
            }
        }
        if let Some(share) = self.max_output_share
            && !(0.02..=0.5).contains(&share)
        {
            return Err(format!("max_output_share must be 0.02..=0.5, got {share}"));
        }
        if let Some(keep) = self.keep_recent_steps
            && keep > 20
        {
            return Err(format!("keep_recent_steps must be 0..=20, got {keep}"));
        }
        Ok(())
    }

    /// Applies the variant to this host's standard profile, so tool names
    /// are checked as well as the fields.
    pub fn check_against_host(&self) -> Result<(), String> {
        let profile = Profile::build(
            crate::profile::ProfileKind::Standard,
            Path::new("."),
            &ram_tools::shell::ShellInventory::discover(),
        );
        self.apply(profile).map(|_| ())
    }

    /// Applies the variant to a built profile. Names of tools the profile
    /// does not have are refused, so a variant cannot quietly miss.
    pub fn apply(&self, mut profile: Profile) -> Result<Profile, String> {
        let known = |name: &str| profile.tools.iter().any(|tool| tool.name == name);
        if let Some(unknown) = self
            .disabled_tools
            .iter()
            .chain(self.tool_descriptions.keys())
            .find(|name| !known(name))
        {
            return Err(format!(
                "the variant names tool {unknown:?}, which this profile does not have"
            ));
        }
        for tool in &self.disabled_tools {
            if profile.tools.len() <= 1 {
                return Err("a variant cannot disable every tool".to_string());
            }
            profile = profile.without_tool(tool);
        }
        for tool in &mut profile.tools {
            if let Some(description) = self.tool_descriptions.get(&tool.name) {
                tool.description = description.clone();
            }
        }
        if !self.rules.is_empty() {
            profile.system_prompt.push_str("\n\nMore working rules:");
            for rule in &self.rules {
                profile.system_prompt.push_str("\n- ");
                profile.system_prompt.push_str(rule.trim());
            }
        }
        if !self.lessons.is_empty() {
            profile
                .system_prompt
                .push_str("\n\nLessons from earlier runs of this harness:");
            for lesson in &self.lessons {
                profile.system_prompt.push_str("\n- ");
                profile.system_prompt.push_str(lesson.trim());
            }
        }
        if let Some(steps) = self.max_steps {
            profile.max_steps = steps;
        }
        if let Some(meter) = self.meter {
            profile.meter = meter;
        }
        if let Some(share) = self.clear_tool_outputs_at {
            profile.clear_tool_outputs_at = (share > 0.0).then_some(share);
            if share <= 0.0 {
                profile.clear_stale_tokens = None;
            }
        }
        if let Some(share) = self.compact_at {
            profile.compact_at = (share > 0.0).then_some(share);
        }
        if let Some(keep) = self.keep_recent_steps {
            profile.keep_recent_steps = keep;
        }
        if let Some(share) = self.max_output_share {
            profile.max_output_share = share;
        }
        if let Some(steps) = self.quick_steps {
            profile.quick_steps = steps;
        }
        Ok(profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ProfileKind;
    use ram_tools::shell::ShellInventory;

    fn standard() -> Profile {
        Profile::build(
            ProfileKind::Standard,
            Path::new("."),
            &ShellInventory::discover(),
        )
    }

    #[test]
    fn a_variant_changes_rules_lessons_tools_and_middleware() {
        let variant = Variant::parse(
            r#"{"schema": "ramharness.variant.v1", "name": "t",
                "rules": ["Write exactly the requested text."],
                "lessons": ["Verification compares bytes."],
                "tool_descriptions": {"grep": "Search file contents."},
                "disabled_tools": ["apply_patch"],
                "max_steps": 30, "meter": false, "clear_tool_outputs_at": 0, "compact_at": 0.7}"#,
        )
        .expect("parse");
        let profile = variant.apply(standard()).expect("apply");
        assert!(
            profile
                .system_prompt
                .contains("More working rules:\n- Write exactly")
        );
        assert!(
            profile
                .system_prompt
                .contains("earlier runs of this harness:\n- Verification")
        );
        assert!(!profile.allows("apply_patch"));
        let grep = profile
            .tools
            .iter()
            .find(|t| t.name == "grep")
            .expect("grep");
        assert_eq!(grep.description, "Search file contents.");
        assert_eq!(profile.max_steps, 30);
        assert!(!profile.meter);
        assert_eq!(profile.clear_tool_outputs_at, None);
        assert_eq!(profile.compact_at, Some(0.7));
    }

    #[test]
    fn bad_variants_are_refused() {
        for (text, needle) in [
            (r#"{"max_stepz": 3}"#, "unknown field"),
            (r#"{"max_steps": 2}"#, "max_steps"),
            (r#"{"compact_at": 1.5}"#, "compact_at"),
            (r#"{"schema": "other"}"#, "schema"),
        ] {
            let err = Variant::parse(text).expect_err(text);
            assert!(err.contains(needle), "{text}: {err}");
        }
        let unknown = Variant::parse(r#"{"disabled_tools": ["teleport"]}"#).expect("parse");
        assert!(
            unknown
                .apply(standard())
                .expect_err("unknown")
                .contains("teleport")
        );
        let long = format!(r#"{{"rules": ["{}"]}}"#, "x".repeat(700));
        assert!(
            Variant::parse(&long)
                .expect_err("long")
                .contains("longer than")
        );
    }

    #[test]
    fn an_empty_variant_changes_nothing() {
        let before = standard();
        let after = Variant::default().apply(before.clone()).expect("apply");
        assert_eq!(after.system_prompt, before.system_prompt);
        assert_eq!(after.tools.len(), before.tools.len());
    }
}
