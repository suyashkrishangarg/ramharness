//! Summary v0: a small, validated, deterministic summary of older history.
//!
//! Compaction never asks a provider to summarize. A provider call would be
//! non-deterministic, could fail, and would itself consume the context it is
//! trying to save. Instead the summary is derived mechanically from the items
//! being evicted. If the derived summary fails validation,
//! [`SummaryV0::fallback`] produces a smaller one with the same schema, so the
//! result is always valid and always reproducible.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

use crate::error::ContextError;
use crate::segment::HistoryItem;
use crate::segment::Role;

/// The schema tag carried by every v0 summary.
pub const SUMMARY_SCHEMA: &str = "ramharness.summary.v0";

const MAX_SUMMARY_CHARS: usize = 16_384;
const MAX_SECTION_ITEMS: usize = 8;
const MAX_ITEM_CHARS: usize = 240;
const MAX_FALLBACK_ITEM_CHARS: usize = 120;

/// A summary of evicted conversation history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryV0 {
    pub schema: String,
    pub goals: Vec<String>,
    pub decisions: Vec<String>,
    pub files: Vec<String>,
    pub open: Vec<String>,
    pub constraints: Vec<String>,
    pub turns: Vec<u64>,
}

impl SummaryV0 {
    /// Derives a summary from the items being evicted.
    pub fn from_history(items: &[HistoryItem], constraints: &[String]) -> Self {
        let mut goals = Vec::new();
        let mut decisions = Vec::new();
        let mut files = Vec::new();
        let mut turns = BTreeSet::new();

        for item in items {
            turns.insert(item.turn);
            match item.role {
                Role::User => push_unique(&mut goals, clip(&item.text, MAX_ITEM_CHARS)),
                Role::Assistant if !item.thinking => {
                    push_unique(&mut decisions, clip(&item.text, MAX_ITEM_CHARS));
                    for path in extract_paths(&item.text) {
                        push_unique(&mut files, path);
                    }
                }
                _ => {}
            }
        }

        let mut summary = Self {
            schema: SUMMARY_SCHEMA.to_string(),
            goals,
            decisions,
            files,
            open: Vec::new(),
            constraints: constraints
                .iter()
                .map(|text| clip(text, MAX_ITEM_CHARS))
                .take(MAX_SECTION_ITEMS)
                .collect(),
            turns: turns.into_iter().collect(),
        };
        summary.trim_to_size();
        summary
    }

    /// A smaller summary with the same schema. Used when the derived summary
    /// is too large or otherwise invalid.
    pub fn fallback(items: &[HistoryItem], constraints: &[String]) -> Self {
        let mut goals = Vec::new();
        let mut turns = BTreeSet::new();
        for item in items {
            turns.insert(item.turn);
            if item.role == Role::User {
                push_unique(&mut goals, clip(&item.text, MAX_FALLBACK_ITEM_CHARS));
            }
        }

        Self {
            schema: SUMMARY_SCHEMA.to_string(),
            goals,
            decisions: Vec::new(),
            files: Vec::new(),
            open: vec![
                "Earlier turns were compacted; the session log holds the transcript.".to_string(),
            ],
            constraints: constraints
                .iter()
                .map(|text| clip(text, MAX_FALLBACK_ITEM_CHARS))
                .take(MAX_SECTION_ITEMS)
                .collect(),
            turns: turns.into_iter().collect(),
        }
    }

    /// Derives a summary and falls back deterministically if it is invalid.
    pub fn build(items: &[HistoryItem], constraints: &[String]) -> Self {
        let summary = Self::from_history(items, constraints);
        if summary.validate().is_ok() {
            summary
        } else {
            Self::fallback(items, constraints)
        }
    }

    /// Checks the schema, the size bound and the absence of control bytes.
    pub fn validate(&self) -> Result<(), ContextError> {
        if self.schema != SUMMARY_SCHEMA {
            return Err(ContextError::InvalidSummary(format!(
                "unknown schema `{}`",
                self.schema
            )));
        }

        let mut total = self.schema.chars().count();
        for section in [
            &self.goals,
            &self.decisions,
            &self.files,
            &self.open,
            &self.constraints,
        ] {
            for item in section {
                if item.chars().any(is_forbidden_control) {
                    return Err(ContextError::InvalidSummary(
                        "a summary item contains a control character".to_string(),
                    ));
                }
                total = total.saturating_add(item.chars().count());
            }
        }
        if total > MAX_SUMMARY_CHARS {
            return Err(ContextError::InvalidSummary(format!(
                "summary is {total} characters, over the {MAX_SUMMARY_CHARS}-character limit"
            )));
        }
        Ok(())
    }

    /// Parses and validates a summary from JSON.
    pub fn parse(text: &str) -> Result<Self, ContextError> {
        let summary: Self = serde_json::from_str(text)
            .map_err(|error| ContextError::InvalidSummary(error.to_string()))?;
        summary.validate()?;
        Ok(summary)
    }

    /// The deterministic text form placed in history.
    pub fn render(&self) -> String {
        let mut lines = vec![format!("[summary {}]", self.schema)];
        if !self.turns.is_empty() {
            let turns = self
                .turns
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("turns: {turns}"));
        }
        render_section(&mut lines, "goals", &self.goals);
        render_section(&mut lines, "decisions", &self.decisions);
        render_section(&mut lines, "files", &self.files);
        render_section(&mut lines, "open", &self.open);
        render_section(&mut lines, "constraints", &self.constraints);
        lines.join("\n")
    }

    fn trim_to_size(&mut self) {
        while self.total_chars() > MAX_SUMMARY_CHARS {
            let Some((section, item)) = self.longest_item() else {
                break;
            };
            match section {
                0 => truncate_at(&mut self.goals, item),
                1 => truncate_at(&mut self.decisions, item),
                2 => truncate_at(&mut self.files, item),
                3 => truncate_at(&mut self.open, item),
                4 => truncate_at(&mut self.constraints, item),
                _ => break,
            }
        }
    }

    fn total_chars(&self) -> usize {
        let mut total = self.schema.chars().count();
        for section in [
            &self.goals,
            &self.decisions,
            &self.files,
            &self.open,
            &self.constraints,
        ] {
            for item in section {
                total = total.saturating_add(item.chars().count());
            }
        }
        total
    }

    fn longest_item(&self) -> Option<(usize, usize)> {
        let sections = [
            &self.goals,
            &self.decisions,
            &self.files,
            &self.open,
            &self.constraints,
        ];
        let mut best: Option<(usize, usize, usize)> = None;
        for (section, items) in sections.iter().enumerate() {
            for (item, text) in items.iter().enumerate() {
                let length = text.chars().count();
                if best.is_none_or(|(_, _, longest)| length > longest) {
                    best = Some((section, item, length));
                }
            }
        }
        best.map(|(section, item, _)| (section, item))
    }
}

fn render_section(lines: &mut Vec<String>, title: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("{title}:"));
    for item in items {
        lines.push(format!("- {item}"));
    }
}

fn truncate_at(section: &mut Vec<String>, index: usize) {
    if index >= section.len() {
        return;
    }
    let length = section[index].chars().count();
    if length <= 1 {
        // A one-character item cannot shrink; remove it so the trim loop
        // always makes progress.
        section.remove(index);
        return;
    }
    section[index] = clip(&section[index], length / 2);
}

fn is_forbidden_control(character: char) -> bool {
    character == '\0'
        || (character.is_control() && character != '\n' && character != '\t' && character != '\r')
}

fn clip(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        return trimmed.to_string();
    }
    let mut clipped: String = trimmed.chars().take(limit.saturating_sub(3)).collect();
    clipped.push_str("...");
    clipped
}

fn push_unique(section: &mut Vec<String>, item: String) {
    if item.is_empty() || section.len() >= MAX_SECTION_ITEMS {
        return;
    }
    if !section.contains(&item) {
        section.push(item);
    }
}

/// Extracts backtick-quoted paths from assistant text.
fn extract_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        let candidate = after[..end].trim();
        if !candidate.is_empty()
            && candidate.chars().count() <= 120
            && (candidate.contains('/') || candidate.contains('\\') || candidate.contains('.'))
            && !candidate.chars().any(char::is_whitespace)
        {
            paths.push(candidate.to_string());
        }
        rest = &after[end + 1..];
    }
    paths
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn history() -> Vec<HistoryItem> {
        vec![
            HistoryItem::user(1, "Fix the parser"),
            HistoryItem::assistant(1, "I will edit `src/parser.rs`."),
            HistoryItem::user(2, "Keep the public API stable"),
            HistoryItem::assistant(2, "Done."),
        ]
    }

    #[test]
    fn a_summary_derives_goals_decisions_and_files() {
        let summary =
            SummaryV0::from_history(&history(), &["Keep the public API stable".to_string()]);
        assert_eq!(summary.schema, SUMMARY_SCHEMA);
        assert_eq!(
            summary.goals,
            vec!["Fix the parser", "Keep the public API stable"]
        );
        assert_eq!(
            summary.decisions,
            vec!["I will edit `src/parser.rs`.", "Done."]
        );
        assert_eq!(summary.files, vec!["src/parser.rs"]);
        assert_eq!(summary.constraints, vec!["Keep the public API stable"]);
        assert_eq!(summary.turns, vec![1, 2]);
        summary.validate().expect("valid");
    }

    #[test]
    fn rendering_is_deterministic() {
        let summary = SummaryV0::from_history(&history(), &[]);
        assert_eq!(summary.render(), summary.render());
        assert!(summary.render().contains("[summary ramharness.summary.v0]"));
        assert!(summary.render().contains("turns: 1, 2"));
    }

    #[test]
    fn the_fallback_is_deterministic_and_valid() {
        let first = SummaryV0::fallback(&history(), &["constraint".to_string()]);
        let second = SummaryV0::fallback(&history(), &["constraint".to_string()]);
        assert_eq!(first, second);
        first.validate().expect("valid fallback");
        assert_eq!(first.schema, SUMMARY_SCHEMA);
        assert!(first.render().contains("Earlier turns were compacted"));
    }

    #[test]
    fn an_unknown_schema_is_rejected() {
        let mut summary = SummaryV0::fallback(&history(), &[]);
        summary.schema = "ramharness.summary.v9".to_string();
        assert!(matches!(
            summary.validate(),
            Err(ContextError::InvalidSummary(_))
        ));
    }

    #[test]
    fn a_control_character_is_rejected() {
        let mut summary = SummaryV0::fallback(&history(), &[]);
        summary.goals.push("bad\0goal".to_string());
        assert!(matches!(
            summary.validate(),
            Err(ContextError::InvalidSummary(_))
        ));
    }

    #[test]
    fn json_round_trips() {
        let summary = SummaryV0::from_history(&history(), &[]);
        let text = serde_json::to_string(&summary).expect("json");
        assert_eq!(SummaryV0::parse(&text).expect("parse"), summary);
    }

    #[test]
    fn an_oversized_summary_falls_back() {
        let huge: Vec<HistoryItem> = (0..64)
            .map(|turn| HistoryItem::user(turn, "x".repeat(1000)))
            .collect();
        let summary = SummaryV0::build(&huge, &[]);
        summary.validate().expect("valid");
        assert!(summary.goals.len() <= MAX_SECTION_ITEMS);
    }
}
