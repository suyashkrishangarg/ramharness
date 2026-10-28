//! Token accounting.
//!
//! The ledger has two independent sides:
//!
//! - an **estimate** of the assembled layout, deterministic and provider-free;
//! - the **reported** usage the provider returned for the turn.
//!
//! The reported side is authoritative for billing and for the provider test:
//! [`TokenLedger::total_input`] is exactly the sum of the provider's
//! `input_tokens`, with no rounding. The estimate is used for budgeting and is
//! compared with the last reported input in [`TokenLedger::report`]; a large
//! delta is a signal that the estimator is wrong for the current text, not a
//! correction to the provider's number.

use std::collections::BTreeMap;

use crate::segment::ContextLayout;
use crate::segment::SegmentId;

/// The fraction of the usable context reserved for raw verbatim text.
pub const VERBATIM_PERCENT: u64 = 15;

/// A provider-reported token count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl TokenUsage {
    pub fn new(input_tokens: u64, output_tokens: u64) -> Self {
        Self {
            input_tokens,
            output_tokens,
        }
    }

    pub fn total(self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub fn add(&mut self, other: Self) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
    }
}

/// A deterministic, provider-free token estimate.
///
/// Four UTF-8 bytes per token is the usual English approximation. Non-ASCII
/// text is denser in bytes per token, so the estimate counts each non-ASCII
/// character as four bytes, which errs on the safe side for a budget.
pub fn estimate_tokens(text: &str) -> u64 {
    let mut bytes = 0u64;
    for character in text.chars() {
        bytes = bytes.saturating_add(if character.is_ascii() { 1 } else { 4 });
    }
    bytes.div_ceil(4)
}

/// A report comparing the estimate with the provider's last usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerReport {
    pub estimated_prompt: u64,
    pub reported_input: u64,
    pub reported_output: u64,
    pub total_input: u64,
    pub total_output: u64,
    pub turns: u64,
    /// `reported_input - estimated_prompt` for the last turn.
    pub delta: i64,
    /// Whether the last estimate is within 20% (or 64 tokens) of the provider.
    pub within_tolerance: bool,
}

/// The per-session token ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenLedger {
    usable: u64,
    estimate: u64,
    per_segment: BTreeMap<SegmentId, u64>,
    last_input: u64,
    last_output: u64,
    total_input: u64,
    total_output: u64,
    turns: u64,
}

impl TokenLedger {
    pub fn new(usable: u64) -> Self {
        Self {
            usable,
            estimate: 0,
            per_segment: BTreeMap::new(),
            last_input: 0,
            last_output: 0,
            total_input: 0,
            total_output: 0,
            turns: 0,
        }
    }

    pub fn usable(&self) -> u64 {
        self.usable
    }

    /// The raw verbatim budget: 15% of the usable context, at least one token.
    pub fn verbatim_budget(&self) -> u64 {
        if self.usable == 0 {
            return 0;
        }
        self.usable
            .saturating_mul(VERBATIM_PERCENT)
            .saturating_div(100)
            .max(1)
    }

    /// Records the estimate for an assembled layout, per segment.
    pub fn observe_layout(&mut self, layout: &ContextLayout) {
        self.per_segment.clear();
        self.estimate = 0;
        for segment in layout.segments() {
            let tokens = estimate_tokens(&segment.content);
            self.per_segment.insert(segment.id, tokens);
            self.estimate = self.estimate.saturating_add(tokens);
        }
    }

    /// Records one provider turn.
    pub fn record_usage(&mut self, usage: TokenUsage) {
        self.last_input = usage.input_tokens;
        self.last_output = usage.output_tokens;
        self.total_input = self.total_input.saturating_add(usage.input_tokens);
        self.total_output = self.total_output.saturating_add(usage.output_tokens);
        self.turns = self.turns.saturating_add(1);
    }

    pub fn estimated_prompt(&self) -> u64 {
        self.estimate
    }

    pub fn per_segment(&self) -> &BTreeMap<SegmentId, u64> {
        &self.per_segment
    }

    pub fn last_input(&self) -> u64 {
        self.last_input
    }

    pub fn last_output(&self) -> u64 {
        self.last_output
    }

    pub fn total_input(&self) -> u64 {
        self.total_input
    }

    pub fn total_output(&self) -> u64 {
        self.total_output
    }

    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// The estimate vs the provider's last reported usage.
    pub fn report(&self) -> LedgerReport {
        let delta = self.last_input as i64 - self.estimate as i64;
        let tolerance = (self.estimate / 5).max(64);
        LedgerReport {
            estimated_prompt: self.estimate,
            reported_input: self.last_input,
            reported_output: self.last_output,
            total_input: self.total_input,
            total_output: self.total_output,
            turns: self.turns,
            delta,
            within_tolerance: delta.unsigned_abs() <= tolerance,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_empty_string_is_zero_tokens() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn ascii_is_four_bytes_per_token_rounded_up() {
        assert_eq!(estimate_tokens("a"), 1);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
    }

    #[test]
    fn non_ascii_costs_four_bytes_per_character() {
        assert_eq!(estimate_tokens("\u{6587}"), 1);
        assert_eq!(estimate_tokens("\u{1f680}\u{1f680}"), 2);
    }

    #[test]
    fn usage_sums_exactly() {
        let mut usage = TokenUsage::new(3, 2);
        usage.add(TokenUsage::new(4, 1));
        assert_eq!(usage, TokenUsage::new(7, 3));
        assert_eq!(usage.total(), 10);
    }

    #[test]
    fn the_verbatim_budget_is_fifteen_percent() {
        assert_eq!(TokenLedger::new(1000).verbatim_budget(), 150);
        assert_eq!(TokenLedger::new(0).verbatim_budget(), 0);
        assert_eq!(TokenLedger::new(3).verbatim_budget(), 1);
    }

    #[test]
    fn reported_usage_is_not_rounded() {
        let mut ledger = TokenLedger::new(1000);
        ledger.record_usage(TokenUsage::new(17, 5));
        ledger.record_usage(TokenUsage::new(23, 11));
        assert_eq!(ledger.turns(), 2);
        assert_eq!(ledger.total_input(), 40);
        assert_eq!(ledger.total_output(), 16);
        assert_eq!(ledger.last_input(), 23);
        assert_eq!(ledger.last_output(), 11);
    }

    #[test]
    fn the_report_flags_a_large_estimate_delta() {
        let mut ledger = TokenLedger::new(1000);
        ledger.estimate = 100;
        ledger.record_usage(TokenUsage::new(100, 5));
        assert!(ledger.report().within_tolerance);

        ledger.record_usage(TokenUsage::new(400, 5));
        assert!(!ledger.report().within_tolerance);
        assert_eq!(ledger.report().delta, 300);
    }
}
