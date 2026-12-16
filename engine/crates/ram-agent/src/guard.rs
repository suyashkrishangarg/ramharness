//! Loop guards: a model that repeats itself costs time and tokens and never
//! finishes. Both guards were added after a live run on a 2B local model
//! (2026-12-16): one reply streamed the same 34-byte line for minutes, and
//! one turn sent the same failing shell command 35 times.
//!
//! - [`repetition_start`] spots a reply whose tail is the same text over and
//!   over, so the client can stop the stream.
//! - [`RepeatGuard`] counts how often each failing tool call recurs while
//!   nothing succeeds: it adds a note to the result at
//!   [`RepeatGuard::WARN_AT`] and ends the turn at [`RepeatGuard::STOP_AT`].
//!   Counting per call, not only back to back, also catches a model that
//!   alternates between two failing commands (seen live the same day).

use std::collections::HashMap;

/// The shortest periodic tail treated as a loop, in bytes.
const MIN_LOOP_BYTES: usize = 2000;
/// The fewest repeats of the period treated as a loop.
const MIN_REPEATS: usize = 10;
/// The longest period looked for, in bytes.
const MAX_PERIOD: usize = 400;

/// The text appended when a reply is cut because it was repeating itself.
pub const REPETITION_MARK: &str =
    "\n[ramharness stopped this reply: it kept repeating the same text]";

/// If `text` ends in a run of one period repeated at least ten times over at
/// least 2000 bytes, the byte offset where the run starts (after its first
/// period, on a char boundary). Ordinary prose and code do not repeat
/// exactly that long; a degenerate model does.
pub fn repetition_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len < MIN_LOOP_BYTES {
        return None;
    }
    for period in 1..=MAX_PERIOD.min(len / MIN_REPEATS) {
        let need = (period * MIN_REPEATS).max(MIN_LOOP_BYTES);
        if need > len {
            continue;
        }
        let periodic = (len - need + period..len).all(|i| bytes[i] == bytes[i - period]);
        if !periodic {
            continue;
        }
        // Walk back to where the run begins, then keep one period of it.
        let mut start = len - need;
        while start > 0 && bytes[start - 1] == bytes[start - 1 + period] {
            start -= 1;
        }
        let mut cut = start + period;
        while cut < len && !text.is_char_boundary(cut) {
            cut += 1;
        }
        return Some(cut);
    }
    None
}

/// Counts each failing tool call while no call succeeds.
#[derive(Debug, Default)]
pub struct RepeatGuard {
    failures: HashMap<(String, String), u32>,
    worst: Option<(String, u32)>,
}

impl RepeatGuard {
    /// Failures of one call before its result carries a note.
    pub const WARN_AT: u32 = 3;
    /// Failures of one call that end the turn.
    pub const STOP_AT: u32 = 5;

    /// Records one call's outcome and returns a note to append to its result,
    /// if any. Any success clears every count.
    pub fn observe(&mut self, tool: &str, arguments: &str, failed: bool) -> Option<String> {
        if !failed {
            self.failures.clear();
            self.worst = None;
            return None;
        }
        let count = self
            .failures
            .entry((tool.to_string(), normalize(arguments)))
            .or_insert(0);
        *count += 1;
        let count = *count;
        if self.worst.as_ref().is_none_or(|(_, worst)| count > *worst) {
            self.worst = Some((tool.to_string(), count));
        }
        (count >= Self::WARN_AT).then(|| {
            format!(
                "\n[ramharness] This exact `{tool}` call has now failed {count} times. Do not send it again: read the error above and change the command or the approach."
            )
        })
    }

    /// The repeated tool and its failure count, once the turn should end.
    pub fn stopped(&self) -> Option<(&str, u32)> {
        self.worst
            .as_ref()
            .filter(|(_, count)| *count >= Self::STOP_AT)
            .map(|(tool, count)| (tool.as_str(), *count))
    }
}

/// Arguments compared as JSON when they parse, so key order and spacing do
/// not hide a repeat.
fn normalize(arguments: &str) -> String {
    serde_json::from_str::<serde_json::Value>(arguments)
        .map(|value| value.to_string())
        .unwrap_or_else(|_| arguments.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_exact_loop_is_found_and_cut_after_one_period() {
        let head = "Here are the files:\n";
        let line = "filler line for context pressure ";
        let text = format!("{head}{}", line.repeat(80));
        let cut = repetition_start(&text).expect("loop found");
        assert_eq!(&text[..cut], format!("{head}{line}"));
    }

    #[test]
    fn ordinary_text_and_short_repeats_are_left_alone() {
        let prose: String = (0..300)
            .map(|i| format!("line {i} of the report\n"))
            .collect();
        assert_eq!(repetition_start(&prose), None);
        // A 40-character rule repeated five times is not a loop.
        assert_eq!(repetition_start(&"-".repeat(40).repeat(5)), None);
    }

    #[test]
    fn the_cut_lands_on_a_char_boundary() {
        let text = format!("ok {}", "é—".repeat(1200));
        let cut = repetition_start(&text).expect("loop found");
        assert!(text.is_char_boundary(cut));
    }

    #[test]
    fn identical_failures_warn_at_three_and_stop_at_five() {
        let mut guard = RepeatGuard::default();
        assert!(
            guard
                .observe("pwsh", r#"{"command":"x && y"}"#, true)
                .is_none()
        );
        assert!(
            guard
                .observe("pwsh", r#"{ "command": "x && y" }"#, true)
                .is_none()
        );
        let note = guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        assert!(note.unwrap().contains("failed 3 times"));
        assert!(guard.stopped().is_none());
        guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        assert_eq!(guard.stopped(), Some(("pwsh", 5)));
    }

    #[test]
    fn alternating_failures_are_counted_per_call() {
        let mut guard = RepeatGuard::default();
        for _ in 0..4 {
            guard.observe("pwsh", "{\"command\":\"a && b\"}", true);
            guard.observe("pwsh", "{\"command\":\"a && c\"}", true);
        }
        assert!(guard.stopped().is_none());
        guard.observe("pwsh", "{\"command\":\"a && b\"}", true);
        assert_eq!(guard.stopped(), Some(("pwsh", 5)));
    }

    #[test]
    fn a_success_resets_every_count() {
        let mut guard = RepeatGuard::default();
        guard.observe("pwsh", "{\"command\":\"a\"}", true);
        guard.observe("pwsh", "{\"command\":\"a\"}", true);
        guard.observe("pwsh", "{\"command\":\"b\"}", false);
        assert!(guard.observe("pwsh", "{\"command\":\"a\"}", true).is_none());
        assert!(guard.stopped().is_none());
    }
}
