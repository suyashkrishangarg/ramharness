//! Summary compaction: when clearing tool outputs is not enough, or the
//! provider rejects a call because the conversation no longer fits, the
//! loop asks the model for a summary of the older context and continues
//! from `[system, summary, current prompt, recent steps]`.
//!
//! The change is logged as `context.reduced` (reduction `summary`) and
//! [`ram_core::apply_summary`] rebuilds the same list on replay, so the
//! model-visible-iff-logged invariant holds.

use ram_core::summary_notice;

use crate::model::ChatMessage;
use crate::model::ChatRole;

/// Instructions for the summarizing call.
pub const SUMMARY_PROMPT: &str = "You compact the conversation of a coding agent so it can keep \
working with less context. Write a summary of at most about 400 words under these headings: \
Goal; Done so far (files read and changed, commands run and their results); Facts to keep \
(exact paths, names, values, error messages); Open problems; Next steps. If the conversation \
starts with an earlier summary, carry all of its facts and progress forward and add what \
happened after it; never report less progress than it does. Use only what the conversation \
shows and say so when something is uncertain. Output only the summary.";

/// Longest tool output, in bytes, passed to the summarizer per call.
const TOOL_OUTPUT_BYTES: usize = 1500;
/// Longest assistant text or user message, in bytes, passed per message.
const MESSAGE_BYTES: usize = 3000;

/// True when a provider error says the conversation does not fit the
/// model's context window. Covers raminfer, OpenAI-compatible servers and
/// Anthropic-style wording.
pub fn is_context_overflow(error: &str) -> bool {
    let text = error.to_ascii_lowercase();
    let mentions_context = text.contains("context")
        && [
            "window",
            "length",
            "too long",
            "exceed",
            "maximum",
            "does not fit",
        ]
        .iter()
        .any(|word| text.contains(word));
    mentions_context || text.contains("prompt is too long") || text.contains("too many tokens")
}

/// The window a context-overflow error names, such as "maximum context length
/// is 32768 tokens, but you asked for 40210": the smallest number that can be
/// one.
pub fn window_in(error: &str) -> Option<u64> {
    error
        .replace(',', "")
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|digits| digits.parse::<u64>().ok())
        .filter(|number| (1_024..=10_000_000).contains(number))
        .min()
}

/// What a compaction keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Index of the current prompt (the last user message).
    pub prompt_at: usize,
    /// Index of the first kept step; `messages.len()` keeps none.
    pub keep_at: usize,
    /// First tool call id of the first kept step.
    pub keep_from_call: Option<String>,
}

/// Plans a compaction keeping the last `keep` steps of the current turn, or
/// fewer when that leaves nothing to summarize, but never fewer than one:
/// the model just asked for the latest step's results, and summarizing them
/// away made a 2B model read the same file again in a loop (2026-12-16).
/// `None` when there is nothing older that can go.
pub fn plan(messages: &[ChatMessage], keep: usize) -> Option<Plan> {
    // The prompt is the last user message that is not a harness note, as
    // in `ram_core::apply_summary`.
    let is_user = |message: &ChatMessage| message.role == ChatRole::User;
    let prompt_at = messages
        .iter()
        .rposition(|message| is_user(message) && !message.note)
        .or_else(|| messages.iter().rposition(is_user))?;
    let steps: Vec<usize> = (prompt_at + 1..messages.len())
        .filter(|&index| {
            messages[index].role == ChatRole::Assistant && !messages[index].tool_calls.is_empty()
        })
        .collect();
    let least = usize::from(!steps.is_empty());
    for keep in (least..=keep.max(least).min(steps.len())).rev() {
        let keep_at = if keep == 0 {
            messages.len()
        } else {
            steps[steps.len() - keep]
        };
        // Index 0 is the system prompt; anything between it and the prompt,
        // or between the prompt and the first kept step, can be summarized.
        if prompt_at > 1 || keep_at > prompt_at + 1 {
            let keep_from_call = messages
                .get(keep_at)
                .and_then(|message| message.tool_calls.first())
                .map(|call| call.id.clone());
            return Some(Plan {
                prompt_at,
                keep_at,
                keep_from_call,
            });
        }
    }
    None
}

/// The summarizer's input: the older messages as plain text, each capped,
/// and the whole capped at `budget` bytes keeping the start (the goal) and
/// the most recent part.
pub fn render(messages: &[ChatMessage], plan: &Plan, budget: usize) -> String {
    let mut text = String::new();
    let older = messages[1..plan.prompt_at]
        .iter()
        .chain(&messages[plan.prompt_at + 1..plan.keep_at]);
    for message in older {
        match message.role {
            ChatRole::System | ChatRole::User => {
                if let Some(earlier) = message
                    .content
                    .split_once("Summary of the conversation so far:\n\n")
                    .map(|(_, summary)| summary)
                {
                    text.push_str("## earlier summary (carry it forward)\n");
                    text.push_str(cap(earlier, MESSAGE_BYTES));
                } else {
                    text.push_str("## user\n");
                    text.push_str(cap(&message.content, MESSAGE_BYTES));
                    if !message.images.is_empty() {
                        // The summarizer gets no pictures: say they were there.
                        text.push_str(&format!(
                            "\n[{} image(s) were shown here]",
                            message.images.len()
                        ));
                    }
                }
            }
            ChatRole::Assistant => {
                text.push_str("## assistant\n");
                text.push_str(cap(&message.content, MESSAGE_BYTES));
                for call in &message.tool_calls {
                    text.push_str(&format!(
                        "\n[call {}: {}]",
                        call.name,
                        cap(&call.arguments, 400)
                    ));
                }
            }
            ChatRole::Tool => {
                // Head and tail: answers often sit at the end of an output
                // (a last line, a test summary). Keeping only the head lost
                // them and made a 2B model re-read every file (2026-12-16).
                text.push_str("## tool result\n");
                text.push_str(&head_and_tail(&message.content, TOOL_OUTPUT_BYTES));
            }
        }
        text.push_str("\n\n");
    }
    text.push_str("## current request (kept verbatim after the summary)\n");
    text.push_str(cap(&messages[plan.prompt_at].content, MESSAGE_BYTES));
    if text.len() <= budget {
        return text;
    }
    let head = cap(&text, (budget / 3).min(2000)).to_string();
    let mut start = text.len() - budget.saturating_sub(head.len() + 64);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!(
        "{head}\n\n[... older middle omitted ...]\n\n{}",
        &text[start..]
    )
}

/// Applies a summary to the live messages exactly as
/// [`ram_core::apply_summary`] applies it to the logged history.
pub fn apply(messages: &mut Vec<ChatMessage>, plan: &Plan, summary: &str) {
    let tail = messages.split_off(plan.keep_at);
    let prompt = messages[plan.prompt_at].clone();
    messages.truncate(1);
    messages.push(ChatMessage::user(format!(
        "[ramharness notice] {}",
        summary_notice(summary)
    )));
    messages.push(prompt);
    messages.extend(tail);
}

fn head_and_tail(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_string();
    }
    let head = cap(text, bytes * 3 / 5);
    let mut start = text.len() - bytes * 2 / 5;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("{head}\n[...]\n{}", &text[start..])
}

fn cap(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overflow_error_names_the_window() {
        for (error, window) in [
            (
                "HTTP 400: maximum context length is 32768 tokens. However, you requested 40210",
                Some(32768),
            ),
            (
                "prompt is too long: 210,000 tokens > 200,000 maximum",
                Some(200_000),
            ),
            ("the context window is full", None),
        ] {
            assert_eq!(window_in(error), window, "{error}");
        }
    }
    use crate::model::ModelToolCall;

    fn step(id: &str) -> [ChatMessage; 2] {
        [
            ChatMessage::assistant(
                "",
                vec![ModelToolCall {
                    id: id.to_string(),
                    name: "read".to_string(),
                    arguments: "{}".to_string(),
                    extra: None,
                }],
            ),
            ChatMessage::tool(id, format!("output of {id}")),
        ]
    }

    fn conversation() -> Vec<ChatMessage> {
        let mut messages = vec![
            ChatMessage::system("sys"),
            ChatMessage::user("old prompt"),
            ChatMessage::assistant("old answer", Vec::new()),
            ChatMessage::user("fix it"),
        ];
        for id in ["a", "b", "c"] {
            messages.extend(step(id));
        }
        messages
    }

    #[test]
    fn overflow_errors_from_several_providers_are_recognised() {
        assert!(is_context_overflow(
            "HTTP 400: the conversation (16437 tokens) does not fit the context window of 16384 tokens"
        ));
        assert!(is_context_overflow(
            "This model's maximum context length is 128000 tokens"
        ));
        assert!(is_context_overflow(
            "prompt is too long: 210000 tokens > 200000 maximum"
        ));
        assert!(!is_context_overflow("HTTP 401: invalid api key"));
    }

    #[test]
    fn the_plan_keeps_the_last_steps_and_the_prompt() {
        let messages = conversation();
        let plan = plan(&messages, 2).expect("plan");
        assert_eq!(plan.prompt_at, 3);
        assert_eq!(plan.keep_at, 6);
        assert_eq!(plan.keep_from_call.as_deref(), Some("b"));

        let mut live = messages;
        apply(&mut live, &plan, "S");
        let roles: Vec<ChatRole> = live.iter().map(|message| message.role).collect();
        assert_eq!(
            roles,
            vec![
                ChatRole::System,
                ChatRole::User,
                ChatRole::User,
                ChatRole::Assistant,
                ChatRole::Tool,
                ChatRole::Assistant,
                ChatRole::Tool
            ]
        );
        assert!(
            live[1]
                .content
                .contains("Summary of the conversation so far:\n\nS")
        );
        assert_eq!(live[2].content, "fix it");
    }

    #[test]
    fn nothing_to_summarize_gives_no_plan() {
        let messages = vec![ChatMessage::system("sys"), ChatMessage::user("hi")];
        assert_eq!(plan(&messages, 2), None);
        // The latest step always stays, so one step alone gives no plan.
        let mut messages = messages;
        messages.extend(step("a"));
        assert_eq!(plan(&messages, 2), None);
        // With two steps, the older one can go even when two were asked for.
        messages.extend(step("b"));
        let plan = plan(&messages, 2).expect("plan");
        assert_eq!(plan.keep_from_call.as_deref(), Some("b"));
    }

    #[test]
    fn a_long_tool_output_keeps_its_end_for_the_summarizer() {
        let mut messages = conversation();
        messages[5].content = format!("{}LAST-WORD", "filler ".repeat(2000));
        let plan = plan(&messages, 1).expect("plan");
        assert!(render(&messages, &plan, 100_000).contains("LAST-WORD"));
    }

    #[test]
    fn the_rendered_input_fits_the_budget_and_keeps_the_start() {
        let mut messages = conversation();
        messages[4 + 1].content = "x".repeat(50_000);
        let plan = plan(&messages, 1).expect("plan");
        let text = render(&messages, &plan, 1000);
        assert!(text.len() <= 1000, "{}", text.len());
        assert!(text.contains("[... older middle omitted ...]"));
        assert!(text.starts_with("## user\nold prompt"));
        assert!(text.contains("fix it"));
    }

    #[test]
    fn a_note_after_the_prompt_is_not_taken_for_the_prompt() {
        let mut messages = conversation();
        let note = ChatMessage {
            note: true,
            ..ChatMessage::user("[file @a.txt]")
        };
        messages.insert(4, note);
        let plan = plan(&messages, 1).expect("plan");
        assert_eq!(plan.prompt_at, 3);
        let mut live = messages;
        apply(&mut live, &plan, "S");
        assert_eq!(live[2].content, "fix it");
    }
}
