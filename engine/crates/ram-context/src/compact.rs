//! The compaction ladder.
//!
//! Compaction is a pure function of the layout, the history and the ledger. It
//! never calls a provider. Every step that removes something records one
//! [`Reduction`], and every reduction becomes exactly one
//! [`ContextReducedEvent`], so replay can explain why the visible history is
//! shorter than the transcript.
//!
//! | Tier | Steps |
//! | --- | --- |
//! | T0 | thinking eviction, tool-output dedupe, stale tool eviction, raw trim |
//! | T1 | T0 plus a [`SummaryV0`] of older turns |
//! | T2 | T0 plus a hand-off: summary, user constraints and the ledger |
//!
//! The raw verbatim buffer is trimmed to 15% of the usable context in every
//! tier. Constraints are not part of that buffer: they live in the
//! [`ConstraintLedger`] and survive even when the buffer is empty.

use std::collections::BTreeSet;
use std::fmt;

use ram_events::EventEnvelope;
use ram_events::kinds;
use ram_events::segment::SessionLog;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::constraint::ConstraintId;
use crate::constraint::ConstraintLedger;
use crate::error::ContextError;
use crate::segment::ContextLayout;
use crate::segment::HistoryItem;
use crate::segment::Role;
use crate::summary::SummaryV0;
use crate::token::estimate_tokens;

/// The compaction tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Mechanical reductions only.
    T0,
    /// T0 plus a summary of older turns.
    T1,
    /// T0 plus a hand-off block.
    T2,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What one reduction removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReductionKind {
    ThinkingEvicted,
    ToolOutputDeduped,
    StaleToolEvicted,
    RawTrimmed,
    HistorySummarized,
    ConstraintsPruned,
    Handoff,
}

impl ReductionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThinkingEvicted => "thinking-evicted",
            Self::ToolOutputDeduped => "tool-output-deduped",
            Self::StaleToolEvicted => "stale-tool-evicted",
            Self::RawTrimmed => "raw-trimmed",
            Self::HistorySummarized => "history-summarized",
            Self::ConstraintsPruned => "constraints-pruned",
            Self::Handoff => "handoff",
        }
    }
}

impl fmt::Display for ReductionKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One compaction step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reduction {
    pub kind: ReductionKind,
    /// How many items were removed or folded.
    pub items: usize,
    /// Tokens removed, estimated.
    pub tokens: u64,
    pub detail: String,
}

impl Reduction {
    fn new(kind: ReductionKind, items: usize, tokens: u64, detail: impl Into<String>) -> Self {
        Self {
            kind,
            items,
            tokens,
            detail: detail.into(),
        }
    }
}

/// The durable event recorded for one reduction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextReducedEvent {
    pub tier: String,
    pub kind: String,
    pub items: usize,
    pub tokens: u64,
    pub tokens_before: u64,
    pub tokens_after: u64,
    pub retained_constraints: Vec<u64>,
    pub dropped_constraints: Vec<u64>,
    pub detail: String,
}

impl ContextReducedEvent {
    pub fn new(
        tier: Tier,
        reduction: &Reduction,
        tokens_before: u64,
        tokens_after: u64,
        retained: &[ConstraintId],
        dropped: &[ConstraintId],
    ) -> Self {
        Self {
            tier: tier.as_str().to_string(),
            kind: reduction.kind.as_str().to_string(),
            items: reduction.items,
            tokens: reduction.tokens,
            tokens_before,
            tokens_after,
            retained_constraints: retained.iter().map(|id| id.get()).collect(),
            dropped_constraints: dropped.iter().map(|id| id.get()).collect(),
            detail: reduction.detail.clone(),
        }
    }

    pub fn to_json(&self) -> Result<Value, ContextError> {
        serde_json::to_value(self).map_err(|error| ContextError::Event(error.to_string()))
    }

    /// Writes the event durably through the session log's write-ahead barrier.
    pub fn record(&self, log: &mut SessionLog) -> Result<EventEnvelope, ContextError> {
        let payload = self.to_json()?;
        log.append_committed(kinds::CONTEXT_REDUCED, payload)
            .map_err(|error| ContextError::Event(error.to_string()))
    }
}

/// The input to one compaction pass.
#[derive(Debug, Clone, Copy)]
pub struct CompactionRequest<'a> {
    pub layout: &'a ContextLayout,
    pub history: &'a [HistoryItem],
    /// Constraints already indexed. User history is observed again, so passing
    /// a ledger that already contains it is harmless.
    pub constraints: &'a ConstraintLedger,
    pub tier: Tier,
    pub usable_tokens: u64,
}

/// The result of one compaction pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionOutcome {
    pub layout: ContextLayout,
    pub history: Vec<HistoryItem>,
    pub constraints: ConstraintLedger,
    pub reductions: Vec<Reduction>,
    pub events: Vec<ContextReducedEvent>,
    pub tokens_before: u64,
    pub tokens_after: u64,
    /// Tokens in the retained raw verbatim buffer.
    pub raw_tokens: u64,
    /// 15% of the usable context.
    pub raw_budget: u64,
}

impl CompactionOutcome {
    /// Whether every reduction has exactly one event and vice versa.
    pub fn events_match_reductions(&self) -> bool {
        self.events.len() == self.reductions.len()
            && self
                .reductions
                .iter()
                .zip(self.events.iter())
                .all(|(reduction, event)| {
                    reduction.kind.as_str() == event.kind
                        && reduction.items == event.items
                        && reduction.tokens == event.tokens
                })
    }

    /// Records every event durably, in reduction order.
    pub fn record_all(&self, log: &mut SessionLog) -> Result<Vec<EventEnvelope>, ContextError> {
        self.events.iter().map(|event| event.record(log)).collect()
    }
}

/// Runs one compaction pass.
pub fn compact(request: CompactionRequest<'_>) -> Result<CompactionOutcome, ContextError> {
    let usable = request.usable_tokens;
    let mut ledger = request.constraints.clone();
    ledger.set_usable(usable);
    ledger.reset_raw();
    for item in request.history {
        if item.thinking {
            continue;
        }
        if item.role == Role::User {
            ledger.add_user_message(item.turn, &item.text);
        }
        ledger.push_raw(item.turn, item.role, &item.text);
    }

    let mut history = request.history.to_vec();
    let tokens_before = request.layout.estimated_tokens();
    let mut reductions = Vec::new();

    if let Some(reduction) = evict_thinking(&mut history) {
        reductions.push(reduction);
    }
    if let Some(reduction) = dedupe_tool_outputs(&mut history) {
        reductions.push(reduction);
    }
    if let Some(reduction) = evict_stale_tools(&mut history) {
        reductions.push(reduction);
    }

    match request.tier {
        Tier::T0 => {}
        Tier::T1 => {
            if let Some(reduction) = summarize_older(&mut history, &ledger) {
                reductions.push(reduction);
            }
        }
        Tier::T2 => {
            if let Some(reduction) = hand_off(&mut history, &ledger) {
                reductions.push(reduction);
            }
        }
    }

    let budget = ledger.verbatim_budget();
    if let Some(reduction) = trim_raw(&mut history, budget) {
        reductions.push(reduction);
    }

    let dropped = ledger.prune();
    if !dropped.is_empty() {
        let tokens: u64 = dropped
            .iter()
            .map(crate::constraint::Constraint::tokens)
            .sum();
        let ids = dropped
            .iter()
            .map(|item| item.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        reductions.push(Reduction::new(
            ReductionKind::ConstraintsPruned,
            dropped.len(),
            tokens,
            format!("dropped low-priority constraints {ids}"),
        ));
    }

    let layout = request.layout.with_history(&history);
    let tokens_after = layout.estimated_tokens();
    let raw_tokens = history
        .iter()
        .filter(|item| !item.is_summary())
        .fold(0u64, |total, item| {
            total.saturating_add(estimate_tokens(&item.text))
        });

    let retained: Vec<ConstraintId> = ledger.constraints().iter().map(|item| item.id).collect();
    let dropped_ids: Vec<ConstraintId> = dropped.iter().map(|item| item.id).collect();
    let events = reductions
        .iter()
        .map(|reduction| {
            ContextReducedEvent::new(
                request.tier,
                reduction,
                tokens_before,
                tokens_after,
                &retained,
                &dropped_ids,
            )
        })
        .collect();

    Ok(CompactionOutcome {
        layout,
        history,
        constraints: ledger,
        reductions,
        events,
        tokens_before,
        tokens_after,
        raw_tokens,
        raw_budget: budget,
    })
}

fn evict_thinking(history: &mut Vec<HistoryItem>) -> Option<Reduction> {
    let removed: Vec<HistoryItem> = history
        .iter()
        .filter(|item| item.thinking)
        .cloned()
        .collect();
    if removed.is_empty() {
        return None;
    }
    let tokens = removed.iter().map(HistoryItem::tokens).sum();
    history.retain(|item| !item.thinking);
    Some(Reduction::new(
        ReductionKind::ThinkingEvicted,
        removed.len(),
        tokens,
        "evicted model reasoning from the raw buffer",
    ))
}

fn dedupe_tool_outputs(history: &mut Vec<HistoryItem>) -> Option<Reduction> {
    let mut seen = BTreeSet::new();
    let mut keep = vec![true; history.len()];
    for (index, item) in history.iter().enumerate().rev() {
        if item.role == Role::Tool
            && let Some(hash) = &item.output_hash
            && !seen.insert(hash.clone())
        {
            keep[index] = false;
        }
    }

    let removed: Vec<HistoryItem> = history
        .iter()
        .zip(keep.iter())
        .filter(|(_, keep)| !**keep)
        .map(|(item, _)| item.clone())
        .collect();
    if removed.is_empty() {
        return None;
    }
    let tokens = removed.iter().map(HistoryItem::tokens).sum();
    let mut index = 0;
    history.retain(|_| {
        let retain = keep.get(index).copied().unwrap_or(true);
        index = index.saturating_add(1);
        retain
    });
    Some(Reduction::new(
        ReductionKind::ToolOutputDeduped,
        removed.len(),
        tokens,
        "kept the newest copy of each repeated tool output",
    ))
}

fn evict_stale_tools(history: &mut Vec<HistoryItem>) -> Option<Reduction> {
    let newest = history.iter().map(|item| item.turn).max()?;
    let cutoff = newest.saturating_sub(2);
    let removed: Vec<HistoryItem> = history
        .iter()
        .filter(|item| item.role == Role::Tool && item.turn < cutoff)
        .cloned()
        .collect();
    if removed.is_empty() {
        return None;
    }
    let tokens = removed.iter().map(HistoryItem::tokens).sum();
    history.retain(|item| !(item.role == Role::Tool && item.turn < cutoff));
    Some(Reduction::new(
        ReductionKind::StaleToolEvicted,
        removed.len(),
        tokens,
        format!("evicted tool output older than turn {cutoff}"),
    ))
}

fn summarize_older(history: &mut Vec<HistoryItem>, ledger: &ConstraintLedger) -> Option<Reduction> {
    let newest = history.iter().map(|item| item.turn).max()?;
    let keep_from = newest.saturating_sub(1);
    let split = history
        .iter()
        .position(|item| item.turn >= keep_from)
        .unwrap_or(history.len());
    if split == 0 {
        return None;
    }

    let older: Vec<HistoryItem> = history.drain(..split).collect();
    let older_tokens: u64 = older.iter().map(HistoryItem::tokens).sum();
    let summary = SummaryV0::build(&older, &ledger.retained_text());
    let text = summary.render();
    let summary_tokens = estimate_tokens(&text);
    let items = older.len();
    history.insert(0, HistoryItem::system(0, text));

    Some(Reduction::new(
        ReductionKind::HistorySummarized,
        items,
        older_tokens.saturating_sub(summary_tokens),
        format!("summarized {items} older items with {SUMMARY_SCHEMA_TAG}"),
    ))
}

const SUMMARY_SCHEMA_TAG: &str = crate::summary::SUMMARY_SCHEMA;

fn hand_off(history: &mut Vec<HistoryItem>, ledger: &ConstraintLedger) -> Option<Reduction> {
    if history.is_empty() && ledger.constraints().is_empty() {
        return None;
    }
    let before: u64 = history.iter().map(HistoryItem::tokens).sum();
    let summary = SummaryV0::build(history, &ledger.retained_text());
    let mut text = summary.render();
    let constraints = ledger.render();
    if !constraints.is_empty() {
        text.push_str("\n\n## Constraints\n");
        text.push_str(&constraints);
    }
    let after = estimate_tokens(&text);
    let items = history.len();
    history.clear();
    history.push(HistoryItem::system(0, text));

    Some(Reduction::new(
        ReductionKind::Handoff,
        items,
        before.saturating_sub(after),
        "replaced history with a hand-off block",
    ))
}

fn trim_raw(history: &mut Vec<HistoryItem>, budget: u64) -> Option<Reduction> {
    let mut total = history
        .iter()
        .filter(|item| !item.is_summary())
        .fold(0u64, |total, item| total.saturating_add(item.tokens()));
    if total <= budget {
        return None;
    }

    let mut removed = 0usize;
    let mut removed_tokens = 0u64;
    history.retain(|item| {
        if item.is_summary() || total <= budget {
            return true;
        }
        let tokens = item.tokens();
        total = total.saturating_sub(tokens);
        removed = removed.saturating_add(1);
        removed_tokens = removed_tokens.saturating_add(tokens);
        false
    });

    if removed == 0 {
        return None;
    }
    Some(Reduction::new(
        ReductionKind::RawTrimmed,
        removed,
        removed_tokens,
        format!("trimmed the raw buffer to the {budget}-token verbatim budget"),
    ))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::constraint::ConstraintPriority;
    use crate::constraint::ConstraintSource;
    use crate::segment::Segment;
    use crate::segment::SegmentId;

    fn layout() -> ContextLayout {
        ContextLayout::new(vec![
            Segment::new(SegmentId::SystemPrompt, "base"),
            Segment::new(SegmentId::ToolSpecs, "- read"),
            Segment::new(SegmentId::Memory, ""),
            Segment::new(SegmentId::SkillsIndex, ""),
            Segment::new(SegmentId::DeferredTools, ""),
            Segment::new(SegmentId::History, "history"),
            Segment::new(SegmentId::Volatile, "today"),
        ])
        .expect("layout")
    }

    fn request<'a>(
        layout: &'a ContextLayout,
        history: &'a [HistoryItem],
        constraints: &'a ConstraintLedger,
        tier: Tier,
        usable: u64,
    ) -> CompactionRequest<'a> {
        CompactionRequest {
            layout,
            history,
            constraints,
            tier,
            usable_tokens: usable,
        }
    }

    #[test]
    fn thinking_is_evicted_at_t0() {
        let layout = layout();
        let history = vec![
            HistoryItem::user(1, "hello"),
            HistoryItem::thinking(1, "private reasoning"),
        ];
        let ledger = ConstraintLedger::new(1000);
        let outcome =
            compact(request(&layout, &history, &ledger, Tier::T0, 1000)).expect("compact");
        assert_eq!(outcome.history.len(), 1);
        assert!(outcome.history.iter().all(|item| !item.thinking));
        assert_eq!(outcome.reductions[0].kind, ReductionKind::ThinkingEvicted);
        assert!(outcome.events_match_reductions());
    }

    #[test]
    fn a_repeated_tool_output_keeps_the_newest_copy() {
        let layout = layout();
        let history = vec![
            HistoryItem::tool(1, "read", "same", "hash"),
            HistoryItem::tool(2, "read", "same", "hash"),
        ];
        let ledger = ConstraintLedger::new(1000);
        let outcome =
            compact(request(&layout, &history, &ledger, Tier::T0, 1000)).expect("compact");
        assert_eq!(outcome.history.len(), 1);
        assert_eq!(outcome.history[0].turn, 2);
        assert_eq!(outcome.reductions[0].kind, ReductionKind::ToolOutputDeduped);
    }

    #[test]
    fn the_raw_buffer_never_exceeds_fifteen_percent() {
        let layout = layout();
        let history: Vec<HistoryItem> = (1..=10)
            .map(|turn| HistoryItem::user(turn, format!("turn {turn} {}", "x".repeat(400))))
            .collect();
        let ledger = ConstraintLedger::new(1000);
        let outcome =
            compact(request(&layout, &history, &ledger, Tier::T0, 1000)).expect("compact");
        assert_eq!(outcome.raw_budget, 150);
        assert!(outcome.raw_tokens <= outcome.raw_budget);
        assert!(outcome.history.iter().any(|item| item.role == Role::User));
        assert_eq!(outcome.constraints.constraints().len(), 10);
    }

    #[test]
    fn a_user_constraint_survives_every_tier() {
        let layout = layout();
        let history: Vec<HistoryItem> = (1..=6)
            .map(|turn| HistoryItem::user(turn, format!("constraint {turn} {}", "x".repeat(300))))
            .collect();
        let mut ledger = ConstraintLedger::new(1000);
        ledger.add_user_message(1, "never delete the user's work");

        for tier in [Tier::T0, Tier::T1, Tier::T2] {
            let outcome =
                compact(request(&layout, &history, &ledger, tier, 1000)).expect("compact");
            assert!(
                outcome
                    .constraints
                    .constraints()
                    .iter()
                    .any(|item| item.text == "never delete the user's work"),
                "{tier} dropped a user constraint"
            );
            assert!(outcome.events_match_reductions());
        }
    }

    #[test]
    fn a_low_priority_constraint_can_be_pruned() {
        let layout = layout();
        let mut ledger = ConstraintLedger::new(1);
        ledger.add(
            ConstraintSource::Tool,
            ConstraintPriority::Low,
            1,
            "a".repeat(400),
        );
        ledger.add_user_message(2, "keep me");
        let outcome = compact(request(&layout, &[], &ledger, Tier::T0, 1)).expect("compact");
        assert_eq!(outcome.constraints.constraints().len(), 1);
        assert_eq!(
            outcome.constraints.constraints()[0].source,
            ConstraintSource::User
        );
        assert!(
            outcome
                .reductions
                .iter()
                .any(|reduction| reduction.kind == ReductionKind::ConstraintsPruned)
        );
    }

    #[test]
    fn t1_summarizes_older_turns_and_t2_hands_off() {
        let layout = layout();
        let history = vec![
            HistoryItem::user(1, "old goal"),
            HistoryItem::assistant(1, "old answer"),
            HistoryItem::user(2, "middle goal"),
            HistoryItem::assistant(2, "middle answer"),
            HistoryItem::user(3, "recent goal"),
            HistoryItem::assistant(3, "recent answer"),
        ];
        let mut ledger = ConstraintLedger::new(10_000);
        ledger.add_user_message(1, "old goal");

        let t1 = compact(request(&layout, &history, &ledger, Tier::T1, 10_000)).expect("t1");
        assert!(
            t1.reductions
                .iter()
                .any(|reduction| reduction.kind == ReductionKind::HistorySummarized)
        );
        assert!(t1.history.iter().any(HistoryItem::is_summary));

        let t2 = compact(request(&layout, &history, &ledger, Tier::T2, 10_000)).expect("t2");
        assert_eq!(t2.history.len(), 1);
        assert!(t2.history[0].is_summary());
        assert!(t2.history[0].text.contains("## Constraints"));
        assert!(t2.history[0].text.contains("old goal"));
        assert_eq!(t2.raw_tokens, 0);
    }

    #[test]
    fn the_tiers_are_ordered() {
        assert!(Tier::T0 < Tier::T1);
        assert!(Tier::T1 < Tier::T2);
        assert_eq!(Tier::T2.to_string(), "T2");
    }
}
