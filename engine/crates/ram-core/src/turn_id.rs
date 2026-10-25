//! Turn ids.
//!
//! Production sessions use UUIDv7 ids. Golden sessions use a sequential source
//! so the transcript is byte-for-byte reproducible.

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use uuid::Uuid;

/// Source of turn identifiers for a session.
pub trait TurnIdSource: Send + Sync + std::fmt::Debug {
    /// Returns the next turn id.
    fn next_turn_id(&self) -> String;

    /// Stable name recorded in `session.started` for replay provenance.
    fn name(&self) -> &'static str;
}

/// UUIDv7 turn ids, the production default.
#[derive(Debug, Default, Clone, Copy)]
pub struct UuidTurnIds;

impl TurnIdSource for UuidTurnIds {
    fn next_turn_id(&self) -> String {
        Uuid::now_v7().to_string()
    }

    fn name(&self) -> &'static str {
        "uuid"
    }
}

/// Monotonic `turn-0001` style ids, for golden sessions and tests.
#[derive(Debug)]
pub struct SequentialTurnIds {
    next: AtomicU64,
}

impl SequentialTurnIds {
    /// Starts at `turn-0001`.
    pub fn new() -> Self {
        Self::starting_at(1)
    }

    /// Starts at the given number, so a resumed session can continue a range.
    pub fn starting_at(first: u64) -> Self {
        Self {
            next: AtomicU64::new(first.max(1)),
        }
    }
}

impl Default for SequentialTurnIds {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnIdSource for SequentialTurnIds {
    fn next_turn_id(&self) -> String {
        let number = self.next.fetch_add(1, Ordering::SeqCst);
        format!("turn-{number:04}")
    }

    fn name(&self) -> &'static str {
        "sequential"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn sequential_ids_are_padded_and_monotonic() {
        let ids = SequentialTurnIds::new();
        assert_eq!(ids.next_turn_id(), "turn-0001");
        assert_eq!(ids.next_turn_id(), "turn-0002");
        assert_eq!(ids.name(), "sequential");
    }

    #[test]
    fn uuid_ids_are_unique_and_parseable() {
        let ids = UuidTurnIds;
        let first = ids.next_turn_id();
        let second = ids.next_turn_id();
        assert_ne!(first, second);
        assert!(Uuid::parse_str(&first).is_ok());
        assert_eq!(ids.name(), "uuid");
    }
}
