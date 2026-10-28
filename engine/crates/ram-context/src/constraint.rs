//! The Prioritized Constraint Ledger.
//!
//! Raw conversation text is allowed to be evicted. A user constraint is not.
//! The ledger indexes every constraint by normalized text, keeps the earliest
//! wording, upgrades a duplicate to the highest priority seen, and orders the
//! retained set by priority. [`ConstraintLedger::prune`] may drop low-priority
//! non-user constraints when the ledger alone would exceed the usable context;
//! it never drops a user constraint or a critical one, even then.
//!
//! The raw verbatim buffer is a separate, smaller thing: it is capped at 15% of
//! the usable context by [`ConstraintLedger::retention`]. Constraints live in
//! the ledger, so evicting a raw copy does not evict the constraint.

use std::collections::BTreeMap;
use std::fmt;

use crate::segment::HistoryItem;
use crate::segment::Role;
use crate::token::VERBATIM_PERCENT;
use crate::token::estimate_tokens;

/// A stable constraint identity within one ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConstraintId(u64);

impl ConstraintId {
    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ConstraintId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// How hard the ledger tries to keep a constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConstraintPriority {
    Low,
    Normal,
    High,
    Critical,
}

impl ConstraintPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    /// Ranks higher priority first for rendering.
    pub fn rank(self) -> u8 {
        match self {
            Self::Critical => 0,
            Self::High => 1,
            Self::Normal => 2,
            Self::Low => 3,
        }
    }
}

/// Where a constraint came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConstraintSource {
    Tool,
    Memory,
    System,
    User,
}

impl ConstraintSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Memory => "memory",
            Self::System => "system",
            Self::User => "user",
        }
    }
}

/// One indexed constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    pub id: ConstraintId,
    pub source: ConstraintSource,
    pub priority: ConstraintPriority,
    pub turn: u64,
    pub text: String,
}

impl Constraint {
    /// User constraints and critical constraints are never dropped.
    pub fn is_protected(&self) -> bool {
        self.source == ConstraintSource::User || self.priority == ConstraintPriority::Critical
    }

    pub fn tokens(&self) -> u64 {
        estimate_tokens(&self.text)
    }
}

/// One raw history item considered for the verbatim buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawItem {
    pub turn: u64,
    pub role: Role,
    pub text: String,
}

/// A raw item that did not fit the verbatim budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDrop {
    pub turn: u64,
    pub role: Role,
    pub tokens: u64,
}

/// What the verbatim buffer keeps and what it drops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retention {
    /// 15% of the usable context, at least one token when usable is non-zero.
    pub budget: u64,
    /// The tokens the kept raw items occupy. Never greater than `budget`.
    pub raw_tokens: u64,
    /// Indices into the ledger's raw list, oldest first.
    pub kept: Vec<usize>,
    /// Newest first among the dropped items.
    pub dropped: Vec<RawDrop>,
}

impl Retention {
    pub fn within_budget(&self) -> bool {
        self.raw_tokens <= self.budget
    }
}

/// The per-session constraint index and raw verbatim buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintLedger {
    usable: u64,
    next_id: u64,
    constraints: Vec<Constraint>,
    index: BTreeMap<String, usize>,
    raw: Vec<RawItem>,
}

impl ConstraintLedger {
    pub fn new(usable: u64) -> Self {
        Self {
            usable,
            next_id: 1,
            constraints: Vec::new(),
            index: BTreeMap::new(),
            raw: Vec::new(),
        }
    }

    pub fn usable(&self) -> u64 {
        self.usable
    }

    pub fn set_usable(&mut self, usable: u64) {
        self.usable = usable;
    }

    pub fn verbatim_budget(&self) -> u64 {
        if self.usable == 0 {
            return 0;
        }
        self.usable
            .saturating_mul(VERBATIM_PERCENT)
            .saturating_div(100)
            .max(1)
    }

    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }

    pub fn get(&self, id: ConstraintId) -> Option<&Constraint> {
        self.constraints.iter().find(|item| item.id == id)
    }

    /// Adds a constraint, or upgrades an existing one with the same normalized
    /// text. The first wording wins; the highest priority and the user source
    /// are sticky.
    pub fn add(
        &mut self,
        source: ConstraintSource,
        priority: ConstraintPriority,
        turn: u64,
        text: impl Into<String>,
    ) -> ConstraintId {
        let text = text.into();
        let key = normalize(&text);
        if let Some(index) = self.index.get(&key).copied()
            && let Some(existing) = self.constraints.get_mut(index)
        {
            existing.priority = existing.priority.max(priority);
            // A user constraint stays a user constraint even when the same
            // text is later seen in a memory file or a tool result.
            if source == ConstraintSource::User {
                existing.source = ConstraintSource::User;
            }
            existing.turn = existing.turn.min(turn);
            return existing.id;
        }

        let id = ConstraintId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.index.insert(key, self.constraints.len());
        self.constraints.push(Constraint {
            id,
            source,
            priority,
            turn,
            text,
        });
        id
    }

    /// Adds a user message as a protected constraint.
    pub fn add_user_message(&mut self, turn: u64, text: impl Into<String>) -> ConstraintId {
        self.add(
            ConstraintSource::User,
            ConstraintPriority::Critical,
            turn,
            text,
        )
    }

    /// Adds one raw history item to the verbatim buffer.
    pub fn push_raw(&mut self, turn: u64, role: Role, text: impl Into<String>) {
        self.raw.push(RawItem {
            turn,
            role,
            text: text.into(),
        });
    }

    /// Clears the raw buffer without touching the constraint index.
    pub fn reset_raw(&mut self) {
        self.raw.clear();
    }

    /// Adds every user message as a constraint and every item as raw text.
    /// Calling it twice is harmless: constraints deduplicate by text.
    pub fn observe_history(&mut self, history: &[HistoryItem]) {
        for item in history {
            if item.thinking {
                continue;
            }
            if item.role == Role::User {
                self.add_user_message(item.turn, &item.text);
            }
            self.push_raw(item.turn, item.role, &item.text);
        }
    }

    pub fn raw(&self) -> &[RawItem] {
        &self.raw
    }

    /// Selects raw items newest-first, skipping any that would overflow, until
    /// no more fit the 15% budget.
    pub fn retention(&self) -> Retention {
        let budget = self.verbatim_budget();
        let mut kept = Vec::new();
        let mut dropped = Vec::new();
        let mut raw_tokens = 0u64;

        for (index, item) in self.raw.iter().enumerate().rev() {
            let cost = estimate_tokens(&item.text);
            if raw_tokens.saturating_add(cost) <= budget {
                raw_tokens = raw_tokens.saturating_add(cost);
                kept.push(index);
            } else {
                dropped.push(RawDrop {
                    turn: item.turn,
                    role: item.role,
                    tokens: cost,
                });
            }
        }

        kept.reverse();
        dropped.reverse();
        Retention {
            budget,
            raw_tokens,
            kept,
            dropped,
        }
    }

    /// The retained constraints, highest priority first, then oldest first.
    pub fn retained(&self) -> Vec<&Constraint> {
        let mut retained: Vec<&Constraint> = self.constraints.iter().collect();
        retained.sort_by_key(|item| (item.priority.rank(), item.id));
        retained
    }

    /// Drops low-priority, non-user constraints while the ledger alone would
    /// exceed the usable context. Returns the dropped constraints.
    pub fn prune(&mut self) -> Vec<Constraint> {
        let mut total: u64 = self.constraints.iter().map(Constraint::tokens).sum();
        if total <= self.usable {
            return Vec::new();
        }

        let mut order: Vec<usize> = (0..self.constraints.len()).collect();
        order.sort_by_key(|index| {
            let item = &self.constraints[*index];
            (item.priority.rank(), item.id)
        });
        // Highest rank number first: Low, then Normal, then High.
        order.reverse();

        let mut dropped = Vec::new();
        for index in order {
            if total <= self.usable {
                break;
            }
            let item = &self.constraints[index];
            if item.is_protected() {
                continue;
            }
            total = total.saturating_sub(item.tokens());
            dropped.push(index);
        }

        dropped.sort_unstable();
        let mut removed = Vec::with_capacity(dropped.len());
        for index in dropped.into_iter().rev() {
            removed.push(self.constraints.remove(index));
        }
        removed.reverse();
        self.reindex();
        removed
    }

    /// The constraints rendered for a hand-off block.
    pub fn render(&self) -> String {
        let mut lines = Vec::new();
        for item in self.retained() {
            lines.push(format!(
                "- [{}] {}",
                item.priority.as_str(),
                item.text.trim()
            ));
        }
        lines.join("\n")
    }

    /// The retained constraint texts, highest priority first.
    pub fn retained_text(&self) -> Vec<String> {
        self.retained()
            .into_iter()
            .map(|item| item.text.clone())
            .collect()
    }

    fn reindex(&mut self) {
        self.index.clear();
        for (index, item) in self.constraints.iter().enumerate() {
            self.index.insert(normalize(&item.text), index);
        }
    }
}

/// Deduplication key: case-folded, whitespace-collapsed text.
fn normalize(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            pending_space = !key.is_empty();
            continue;
        }
        if pending_space {
            key.push(' ');
            pending_space = false;
        }
        for lower in character.to_lowercase() {
            key.push(lower);
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn ledger() -> ConstraintLedger {
        ConstraintLedger::new(1000)
    }

    #[test]
    fn the_verbatim_budget_is_fifteen_percent() {
        assert_eq!(ledger().verbatim_budget(), 150);
        assert_eq!(ConstraintLedger::new(0).verbatim_budget(), 0);
        assert_eq!(ConstraintLedger::new(3).verbatim_budget(), 1);
    }

    #[test]
    fn a_duplicate_is_upgraded_not_repeated() {
        let mut ledger = ledger();
        let first = ledger.add(
            ConstraintSource::Memory,
            ConstraintPriority::Low,
            1,
            "Use tabs",
        );
        let second = ledger.add(
            ConstraintSource::User,
            ConstraintPriority::Critical,
            2,
            "use   TABS",
        );
        assert_eq!(first, second);
        assert_eq!(ledger.constraints().len(), 1);
        let item = &ledger.constraints()[0];
        assert_eq!(item.text, "Use tabs");
        assert_eq!(item.priority, ConstraintPriority::Critical);
        assert_eq!(item.source, ConstraintSource::User);
        assert_eq!(item.turn, 1);
    }

    #[test]
    fn retained_constraints_are_priority_ordered() {
        let mut ledger = ledger();
        ledger.add(ConstraintSource::Tool, ConstraintPriority::Low, 1, "low");
        ledger.add(
            ConstraintSource::User,
            ConstraintPriority::Critical,
            2,
            "critical",
        );
        ledger.add(
            ConstraintSource::System,
            ConstraintPriority::Normal,
            3,
            "normal",
        );
        let order: Vec<&str> = ledger
            .retained()
            .into_iter()
            .map(|item| item.text.as_str())
            .collect();
        assert_eq!(order, vec!["critical", "normal", "low"]);
    }

    #[test]
    fn a_user_constraint_survives_pruning() {
        let mut ledger = ConstraintLedger::new(10);
        ledger.add_user_message(1, "never delete the user's work");
        ledger.add(
            ConstraintSource::Tool,
            ConstraintPriority::Low,
            2,
            "a".repeat(400),
        );
        let dropped = ledger.prune();
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].source, ConstraintSource::Tool);
        assert_eq!(ledger.constraints().len(), 1);
        assert_eq!(ledger.constraints()[0].source, ConstraintSource::User);
    }

    #[test]
    fn a_critical_constraint_survives_pruning() {
        let mut ledger = ConstraintLedger::new(1);
        ledger.add(
            ConstraintSource::System,
            ConstraintPriority::Critical,
            1,
            "critical",
        );
        ledger.add(
            ConstraintSource::Tool,
            ConstraintPriority::Low,
            2,
            "a".repeat(400),
        );
        let dropped = ledger.prune();
        assert_eq!(dropped.len(), 1);
        assert_eq!(
            ledger.constraints()[0].priority,
            ConstraintPriority::Critical
        );
    }

    #[test]
    fn raw_retention_never_exceeds_the_budget() {
        let mut ledger = ledger();
        ledger.push_raw(1, Role::User, "a".repeat(400));
        ledger.push_raw(2, Role::Assistant, "b".repeat(400));
        let retention = ledger.retention();
        assert!(retention.within_budget());
        assert!(retention.raw_tokens <= 150);
        assert_eq!(retention.kept.len(), 1);
        assert_eq!(retention.kept[0], 1);
        assert_eq!(retention.dropped.len(), 1);
        assert_eq!(retention.dropped[0].turn, 1);
    }

    #[test]
    fn a_tiny_item_still_fits_a_tiny_budget() {
        let mut ledger = ConstraintLedger::new(3);
        ledger.push_raw(1, Role::User, "a");
        let retention = ledger.retention();
        assert_eq!(retention.budget, 1);
        assert_eq!(retention.raw_tokens, 1);
        assert_eq!(retention.kept, vec![0]);
    }

    #[test]
    fn observing_history_adds_user_constraints_once() {
        let mut ledger = ledger();
        let history = vec![
            HistoryItem::user(1, "keep it simple"),
            HistoryItem::assistant(1, "ok"),
            HistoryItem::user(2, "Keep it simple"),
        ];
        ledger.observe_history(&history);
        ledger.observe_history(&history);
        assert_eq!(ledger.constraints().len(), 1);
        assert_eq!(ledger.raw().len(), 6);
    }
}
