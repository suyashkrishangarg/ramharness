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
    /// Policy denials this turn. Successes do not reset them: a 2B model
    /// alternated a successful read with a denied edit (2026-12-16).
    denials: u32,
    last_denied: Option<String>,
}

impl RepeatGuard {
    /// Failures of one call before its result carries a note.
    pub const WARN_AT: u32 = 3;
    /// Failures of one call that end the turn.
    pub const STOP_AT: u32 = 5;

    /// Tools whose success is bookkeeping, not progress: a 2B model
    /// alternated a failing `edit` with a no-op `forget` 18 times, and each
    /// "success" cleared the counts (Harness Lab evolve run, 2026-12-16).
    pub const NOT_PROGRESS: &[&str] = &["forget", "job_output", "todo_write"];

    /// Records one call's outcome and returns a note to append to its result,
    /// if any. A success clears every count, unless the tool is bookkeeping.
    pub fn observe(&mut self, tool: &str, arguments: &str, failed: bool) -> Option<String> {
        if !failed && Self::NOT_PROGRESS.contains(&tool) {
            return None;
        }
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
                "\n[ramharness] This `{tool}` call has now failed {count} times. Do not send it again: read the error above and change the command or the approach."
            )
        })
    }

    /// Records a call the permission policy refused and returns a note for
    /// its result once refusals pile up.
    pub fn observe_denial(&mut self, tool: &str) -> Option<String> {
        self.denials += 1;
        self.last_denied = Some(tool.to_string());
        (self.denials >= Self::WARN_AT).then(|| {
            format!(
                "\n[ramharness] {} calls were refused by the permission policy in this turn. Stop trying to change things the policy blocks: finish with what is allowed, or reply to the user and say what you need.",
                self.denials
            )
        })
    }

    /// Why the turn should end, once it should.
    pub fn stopped(&self) -> Option<String> {
        if let Some((tool, count)) = self
            .worst
            .as_ref()
            .filter(|(_, count)| *count >= Self::STOP_AT)
        {
            return Some(format!(
                "Stopped: the model sent the same failing `{tool}` call {count} times without any call succeeding. The last error is in the tool output above; rephrase the task or try a stronger model."
            ));
        }
        (self.denials >= Self::STOP_AT).then(|| {
            format!(
                "Stopped: the permission policy refused {} calls in this turn (last: `{}`). Rerun with a broader --permission-mode, or approve the calls when asked.",
                self.denials,
                self.last_denied.as_deref().unwrap_or("?")
            )
        })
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
        assert!(
            guard
                .stopped()
                .is_some_and(|why| why.contains("`pwsh` call 5 times"))
        );
    }

    #[test]
    fn denials_add_up_even_between_successes() {
        let mut guard = RepeatGuard::default();
        for _ in 0..4 {
            guard.observe_denial("edit");
            guard.observe("read", "{}", false);
        }
        assert!(guard.stopped().is_none());
        assert!(
            guard
                .observe_denial("pwsh")
                .unwrap()
                .contains("5 calls were refused")
        );
        assert!(
            guard
                .stopped()
                .is_some_and(|why| why.contains("refused 5 calls"))
        );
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
        assert!(guard.stopped().is_some());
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

    #[test]
    fn bookkeeping_successes_do_not_hide_a_loop() {
        let mut guard = RepeatGuard::default();
        let edit = "{\"path\":\"hello.txt\",\"old_string\":\"\"}";
        for _ in 0..4 {
            guard.observe("edit", edit, true);
            guard.observe("forget", "{\"keep_last\":1}", false);
        }
        assert!(guard.stopped().is_none());
        guard.observe("edit", edit, true);
        assert!(guard.stopped().is_some());
    }
}
