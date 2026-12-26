//! Rebuilding the conversation a resumed session starts from.
//!
//! The log is the only durable record of what a session did, so a resume that
//! trusted anything else would drift from what replay shows. This module turns
//! `turn.started`/`turn.completed` pairs back into [`TurnMessage`]s, which the
//! caller seeds into [`crate::SessionConfig::with_history`].
//!
//! A turn that failed or was cancelled contributes its prompt but no reply:
//! that is what the model saw, and inventing an empty assistant message would
//! teach it the wrong shape.

use std::path::Path;

use ram_events::kinds;
use ram_events::segment::OpenTool;
use ram_events::segment::OpenTurn;
use ram_events::segment::replay_session;

use crate::error::CoreError;
use crate::provider::Thought;
use crate::provider::TurnMessage;
use crate::provider::TurnToolCall;
use serde_json::Value;

/// The notice recorded and shown when a session resumes after an unclean end.
///
/// It is deliberately concrete: the model must know that a turn did not finish
/// and that a tool's result is unknown, because re-running a side effect is
/// worse than asking the user. The same text goes to the log, the client and
/// the seeded history, so they cannot drift.
pub fn crash_notice(turns: usize, tools: usize) -> String {
    let mut notice = String::from("The previous run ended unexpectedly.");
    if turns > 0 {
        notice.push_str(" The last turn did not finish.");
    }
    if tools > 0 {
        notice.push_str(&format!(
            " {tools} tool(s) had started and their results are unknown; do not assume they completed and do not repeat their side effects."
        ));
    }
    notice.push_str(" The session resumed idle; nothing was re-run.");
    notice
}

fn history_notice(turns: &[OpenTurn], tools: &[OpenTool]) -> Option<String> {
    if turns.is_empty() && tools.is_empty() {
        return None;
    }
    Some(crash_notice(turns.len(), tools.len()))
}

/// What a previous run of a session left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionHistory {
    /// Prompts and completed replies, oldest first.
    pub messages: Vec<TurnMessage>,
    /// Number of turns the session has started.
    pub turns: u32,
    /// Sequence number of the last durable event, if the log has any.
    pub last_seq: Option<u64>,
    /// What the user typed for the last prompt, when it was a `/command`.
    pub typed: Option<String>,
}

impl SessionHistory {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.turns == 0
    }
}

/// A tool output up to this many bytes stays: its stub would be no shorter.
pub const SHORT_OUTPUT: usize = 300;

/// What a cleared tool output becomes. Shared by the loop and replay.
pub fn cleared_stub(original_bytes: usize) -> String {
    format!("{CLEARED_PREFIX} ({original_bytes} bytes); run the tool again if you need it]")
}

const CLEARED_PREFIX: &str = "[output cleared to save context";

/// A text in a call's arguments longer than this is cut when the call is
/// cleared, down to its first [`INPUT_START`] characters.
const LONG_INPUT: usize = 600;
const INPUT_START: usize = 200;
const INPUT_CUT: &str =
    "characters were left out here to save context; this is not the whole text]";

/// The arguments of an old call without their long texts (a written file, a
/// script), which every later call would send again. `None` when there is
/// nothing to cut. Shared by the loop and replay.
pub fn cut_input(arguments: &str) -> Option<String> {
    if arguments.len() <= LONG_INPUT {
        return None;
    }
    let mut value: Value = serde_json::from_str(arguments).ok()?;
    cut_texts(&mut value).then(|| value.to_string())
}

fn cut_texts(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let count = text.chars().count();
            if count <= LONG_INPUT || text.ends_with(INPUT_CUT) {
                return false;
            }
            let start: String = text.chars().take(INPUT_START).collect();
            *text = format!("{start}\n[{} {INPUT_CUT}", count - INPUT_START);
            true
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |cut, item| cut_texts(item) | cut),
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |cut, field| cut_texts(field) | cut),
        _ => false,
    }
}

/// Whether arguments hold a text [`cut_input`] shortened: a model copied it
/// from its earlier call, and running it would write the stump.
pub fn is_cut_input(arguments: &Value) -> bool {
    match arguments {
        Value::String(text) => text.trim_end().ends_with(INPUT_CUT),
        Value::Array(items) => items.iter().any(is_cut_input),
        Value::Object(fields) => fields.values().any(is_cut_input),
        _ => false,
    }
}

/// The text a summary becomes in the conversation.
pub fn summary_notice(summary: &str) -> String {
    format!(
        "Earlier messages were compacted to save context. Summary of the conversation so far:\n\n{summary}"
    )
}

/// Replaces everything before the current prompt (the last user message),
/// and the steps after it up to the one holding `keep_from_call`, with one
/// summary message. The agent loop does the same to its live messages.
pub fn apply_summary(out: &mut Vec<TurnMessage>, summary: &str, keep_from_call: Option<&str>) {
    // The prompt is the last user message the harness did not add; notes
    // (hook text, mentioned files, pictures) come after it.
    let is_user = |message: &TurnMessage| message.role == crate::provider::TurnRole::User;
    let Some(prompt_at) = out
        .iter()
        .rposition(|message| is_user(message) && !message.note)
        .or_else(|| out.iter().rposition(is_user))
    else {
        return;
    };
    let keep_at = keep_from_call
        .and_then(|id| {
            out.iter()
                .skip(prompt_at + 1)
                .position(|message| message.tool_calls.iter().any(|call| call.id == id))
        })
        .map_or(out.len(), |offset| prompt_at + 1 + offset);
    let tail = out.split_off(keep_at);
    let prompt = out.swap_remove(prompt_at);
    out.clear();
    out.push(TurnMessage::system(summary_notice(summary)));
    out.push(prompt);
    out.extend(tail);
}

/// Turns logged events into conversation messages.
///
/// The same builder rebuilds a session from its log on resume and extends the
/// live actor's history as events are recorded, so a resumed session and a
/// running one see the same conversation:
///
/// - `turn.started` adds the prompt;
/// - `model.call` adds an assistant step with its text and tool calls;
/// - `tool.completed` / `tool.failed` / `tool.denied` add the tool result;
/// - `turn.completed` adds the final reply only for a turn that logged no
///   `model.call` (text-only providers);
/// - `context.note` adds a user message;
/// - `system.notice` adds a system message.
#[derive(Debug, Default, Clone)]
pub struct TranscriptBuilder {
    turn_has_steps: bool,
    /// The thinking streamed since the last `model.call`.
    thinking: String,
}

/// How `model.call` names its thinking. The text itself is in the log already,
/// as the last `bytes` of the `reasoning.delta` events before it.
pub(crate) fn thinking_json(thought: &Thought) -> Value {
    serde_json::json!({
        "field": thought.field, "bytes": thought.text.len(), "model": thought.model
    })
}

impl TranscriptBuilder {
    /// Whether the current turn logged a `model.call`.
    pub fn has_steps(&self) -> bool {
        self.turn_has_steps
    }

    /// [`Self::apply`] for a live turn event, as the actor logs it: model
    /// calls, tool results and notes. Other events add nothing.
    pub fn apply_event(&mut self, event: &crate::provider::TurnEvent, out: &mut Vec<TurnMessage>) {
        use crate::provider::ToolStatus;
        use crate::provider::TurnEvent;
        match event {
            TurnEvent::ReasoningDelta { delta, .. } => self.thinking.push_str(delta),
            TurnEvent::ModelCall {
                text,
                tool_calls,
                thought,
                ..
            } => {
                let calls: Vec<Value> = tool_calls
                    .iter()
                    .map(|call| {
                        let mut logged = serde_json::json!({
                            "id": call.id, "name": call.name, "arguments": call.arguments
                        });
                        if let Some(extra) = &call.extra {
                            logged["extra_content"] = extra.clone();
                        }
                        logged
                    })
                    .collect();
                let mut payload = serde_json::json!({ "text": text, "tool_calls": calls });
                if let Some(thought) = thought {
                    payload["thinking"] = thinking_json(thought);
                }
                self.apply(kinds::MODEL_CALL, &payload, out);
            }
            TurnEvent::ToolFinished {
                call_id,
                status,
                output,
                ..
            } => {
                let kind = match status {
                    ToolStatus::Completed => kinds::TOOL_COMPLETED,
                    ToolStatus::Failed => kinds::TOOL_FAILED,
                    ToolStatus::Denied => kinds::TOOL_DENIED,
                };
                let payload = serde_json::json!({ "call_id": call_id, "output": output });
                self.apply(kind, &payload, out);
            }
            TurnEvent::Note {
                source,
                message,
                images,
            } => {
                let mut payload = serde_json::json!({ "source": source, "message": message });
                if !images.is_empty() {
                    payload["images"] = serde_json::json!(images);
                }
                self.apply(kinds::CONTEXT_NOTE, &payload, out);
            }
            _ => {}
        }
    }

    /// The thinking a `model.call` names, taken from what streamed before it.
    fn thought(&mut self, named: &Value) -> Option<Thought> {
        let streamed = std::mem::take(&mut self.thinking);
        let start = (streamed.len() as u64).checked_sub(named["bytes"].as_u64()?)?;
        Some(Thought {
            text: streamed.get(start as usize..)?.to_string(),
            field: match named["field"].as_str()? {
                "reasoning" => "reasoning",
                _ => "reasoning_content",
            },
            model: named["model"].as_str()?.to_string(),
        })
    }

    pub fn apply(&mut self, kind: &str, payload: &Value, out: &mut Vec<TurnMessage>) {
        let text = |key: &str| payload.get(key).and_then(Value::as_str);
        match kind {
            kinds::TURN_STARTED => {
                self.turn_has_steps = false;
                self.thinking.clear();
                if let Some(prompt) = text("prompt") {
                    out.push(TurnMessage::user(prompt));
                }
            }
            kinds::REASONING_DELTA => {
                self.thinking.push_str(text("delta").unwrap_or_default());
            }
            kinds::MODEL_CALL => {
                self.turn_has_steps = true;
                let thought = self.thought(&payload["thinking"]);
                let calls: Vec<TurnToolCall> = payload
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .map(|calls| {
                        calls
                            .iter()
                            .map(|call| TurnToolCall {
                                id: call
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                name: call
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                arguments: call
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .unwrap_or("{}")
                                    .to_string(),
                                extra: call.get("extra_content").cloned(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let step_text = text("text").unwrap_or_default();
                if !step_text.is_empty() || !calls.is_empty() {
                    out.push(TurnMessage {
                        thought,
                        ..TurnMessage::assistant_with_tools(step_text, calls)
                    });
                }
            }
            kinds::TOOL_COMPLETED | kinds::TOOL_FAILED | kinds::TOOL_DENIED => {
                if let Some(call_id) = text("call_id") {
                    out.push(TurnMessage::tool(
                        call_id,
                        text("output").unwrap_or_default(),
                    ));
                }
            }
            kinds::TURN_COMPLETED => {
                if !self.turn_has_steps
                    && let Some(message) = text("message")
                {
                    out.push(TurnMessage::assistant(message));
                }
            }
            kinds::CONTEXT_NOTE => {
                if let Some(message) = text("message") {
                    let mut note = TurnMessage::user(message);
                    note.note = true;
                    note.images = payload
                        .get("images")
                        .and_then(Value::as_array)
                        .map(|images| {
                            images
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(note);
                }
            }
            kinds::SYSTEM_NOTICE => {
                if let Some(message) = text("message") {
                    out.push(TurnMessage::system(message));
                }
            }
            kinds::CONTEXT_REDUCED if text("reduction") == Some("summary") => {
                apply_summary(
                    out,
                    text("summary").unwrap_or_default(),
                    text("keep_from_call"),
                );
            }
            kinds::CONTEXT_REDUCED if text("reduction") == Some("tool_outputs_cleared") => {
                let ids: Vec<&str> = payload
                    .get("cleared_call_ids")
                    .and_then(Value::as_array)
                    .map(|ids| ids.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                // The thinking about them went too.
                let cleared = |message: &TurnMessage| {
                    (message.tool_call_id.as_deref()).is_some_and(|id| ids.contains(&id))
                };
                let last = out.iter().rposition(cleared).unwrap_or(0);
                for message in out.iter_mut().take(last) {
                    message.thought = None;
                }
                // Logs from before 0.8 kept what the calls themselves held.
                let inputs = payload.get("inputs") == Some(&Value::Bool(true));
                for message in out.iter_mut() {
                    for call in message.tool_calls.iter_mut().filter(|_| inputs) {
                        if ids.contains(&call.id.as_str())
                            && let Some(short) = cut_input(&call.arguments)
                        {
                            call.arguments = short;
                        }
                    }
                    if message.role == crate::provider::TurnRole::Tool
                        && message
                            .tool_call_id
                            .as_deref()
                            .is_some_and(|id| ids.contains(&id))
                        && !message.text.starts_with(CLEARED_PREFIX)
                        && (!inputs || message.text.len() > SHORT_OUTPUT)
                    {
                        message.text = cleared_stub(message.text.len());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Reads `root/session_id` and rebuilds its conversation.
///
/// A missing session directory is not an error at this layer: it produces an
/// empty history, and the caller decides whether resuming an unknown session is
/// a failure.
pub fn history_from_log(
    root: impl AsRef<Path>,
    session_id: &str,
) -> Result<SessionHistory, CoreError> {
    ram_events::validate_session_id(session_id)?;
    let session_dir = root.as_ref().join(session_id);
    if !session_dir.is_dir() {
        return Ok(SessionHistory::default());
    }
    let replay = replay_session(&session_dir, true)?;
    let mut history = SessionHistory {
        last_seq: replay.events.last().map(|event| event.seq),
        ..SessionHistory::default()
    };
    let mut builder = TranscriptBuilder::default();
    for event in &replay.events {
        if event.kind == kinds::TURN_STARTED && event.payload.get("prompt").is_some() {
            history.turns = history.turns.saturating_add(1);
            history.typed = event.payload["typed"].as_str().map(str::to_string);
        }
        builder.apply(&event.kind, &event.payload, &mut history.messages);
    }
    if let Some(notice) = history_notice(&replay.interrupted_turns, &replay.interrupted_tools) {
        history.messages.push(TurnMessage::system(notice));
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::TurnRole;
    use pretty_assertions::assert_eq;
    use ram_events::segment::SessionLog;
    use serde_json::json;

    #[test]
    fn a_missing_session_has_no_history() {
        let temp = tempfile::tempdir().expect("tempdir");
        let history = history_from_log(temp.path(), "absent").expect("history");
        assert!(history.is_empty());
        assert_eq!(history.last_seq, None);
    }

    #[test]
    fn completed_turns_become_messages_and_failed_turns_keep_only_the_prompt() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (mut log, _) = SessionLog::open(temp.path(), "history", "agent").expect("open log");
        log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
            .expect("session started");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t1", "turn_index": 1, "prompt": "first"}),
        )
        .expect("turn 1");
        log.append(
            kinds::TURN_COMPLETED,
            json!({"turn_id": "t1", "message": "reply one", "usage": {}}),
        )
        .expect("reply 1");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t2", "turn_index": 2, "prompt": "second"}),
        )
        .expect("turn 2");
        log.append(
            kinds::TURN_FAILED,
            json!({"turn_id": "t2", "reason": "error", "error": "boom"}),
        )
        .expect("failure");
        log.sync().expect("sync");

        let history = history_from_log(temp.path(), "history").expect("history");
        assert_eq!(history.turns, 2);
        assert_eq!(
            history.messages,
            vec![
                TurnMessage::user("first"),
                TurnMessage::assistant("reply one"),
                TurnMessage::user("second"),
            ]
        );
        assert_eq!(history.last_seq, Some(4));
    }

    #[test]
    fn a_crashed_turn_keeps_the_prompt_and_adds_a_system_notice() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (mut log, _) = SessionLog::open(temp.path(), "crashed", "agent").expect("open log");
        log.append(kinds::SESSION_STARTED, json!({"agent_id": "agent"}))
            .expect("session started");
        log.append(
            kinds::TURN_STARTED,
            json!({"turn_id": "t1", "turn_index": 1, "prompt": "delete the file"}),
        )
        .expect("turn 1");
        log.append(
            kinds::TOOL_STARTED,
            json!({"call_id": "c1", "tool": "bash", "process": {"pid": 7}}),
        )
        .expect("tool");
        log.sync().expect("sync");

        let history = history_from_log(temp.path(), "crashed").expect("history");
        assert_eq!(history.turns, 1);
        assert_eq!(history.messages.len(), 2);
        assert_eq!(history.messages[0], TurnMessage::user("delete the file"));
        assert_eq!(history.messages[1].role, TurnRole::System);
        assert!(
            history.messages[1]
                .text
                .contains("The last turn did not finish")
        );
        assert!(history.messages[1].text.contains("1 tool(s)"));
        assert!(history.messages[1].text.contains("nothing was re-run"));
    }

    #[test]
    fn a_step_gets_its_own_thinking_back_until_its_output_is_cleared() {
        let thinking = json!({"field": "reasoning", "bytes": 5, "model": "p:m"});
        let call = |id: &str| json!([{"id": id, "name": "read", "arguments": "{}"}]);
        let mut builder = TranscriptBuilder::default();
        let mut out = Vec::new();
        for (kind, payload) in [
            (kinds::TURN_STARTED, json!({"prompt": "go"})),
            // A request that broke off and was sent again.
            (kinds::REASONING_DELTA, json!({"delta": "lost "})),
            (kinds::REASONING_DELTA, json!({"delta": "fi"})),
            (kinds::REASONING_DELTA, json!({"delta": "rst"})),
            (
                kinds::MODEL_CALL,
                json!({"text": "", "tool_calls": call("a"), "thinking": thinking}),
            ),
            (
                kinds::TOOL_COMPLETED,
                json!({"call_id": "a", "output": "x"}),
            ),
            // Thinking not worth keeping is not named.
            (kinds::REASONING_DELTA, json!({"delta": "round and round"})),
            (kinds::MODEL_CALL, json!({"text": "done", "tool_calls": []})),
            (kinds::TURN_STARTED, json!({"prompt": "more"})),
            (kinds::REASONING_DELTA, json!({"delta": "again"})),
            (
                kinds::MODEL_CALL,
                json!({"text": "yes", "thinking": thinking}),
            ),
        ] {
            builder.apply(kind, &payload, &mut out);
        }
        let thoughts = |out: &[TurnMessage]| -> Vec<Option<String>> {
            out.iter()
                .map(|message| message.thought.as_ref().map(|thought| thought.text.clone()))
                .collect()
        };
        let (first, again) = (Some("first".to_string()), Some("again".to_string()));
        assert_eq!(
            thoughts(&out),
            vec![None, first, None, None, None, again.clone()]
        );
        let cleared = json!({"reduction": "tool_outputs_cleared", "cleared_call_ids": ["a"]});
        builder.apply(kinds::CONTEXT_REDUCED, &cleared, &mut out);
        assert_eq!(thoughts(&out), vec![None, None, None, None, None, again]);
    }

    #[test]
    fn a_cleared_call_loses_its_long_texts_in_newer_logs_only() {
        let long = json!({"path": "vm.js", "content": "x".repeat(5_000)}).to_string();
        let step = json!({"text": "", "tool_calls":
            [{"id": "a", "name": "write", "arguments": long}]});
        let replay = |inputs: bool| {
            let (mut builder, mut out) = (TranscriptBuilder::default(), Vec::new());
            let done = json!({"call_id": "a", "output": "wrote vm.js"});
            let mut cleared =
                json!({"reduction": "tool_outputs_cleared", "cleared_call_ids": ["a"]});
            if inputs {
                cleared["inputs"] = json!(true);
            }
            builder.apply(kinds::MODEL_CALL, &step, &mut out);
            builder.apply(kinds::TOOL_COMPLETED, &done, &mut out);
            builder.apply(kinds::CONTEXT_REDUCED, &cleared, &mut out);
            out
        };
        let out = replay(true);
        let short = &out[0].tool_calls[0].arguments;
        assert!(short.len() < 400 && short.contains("vm.js") && short.contains("4800"));
        assert!(is_cut_input(
            &serde_json::from_str(short).expect("still JSON")
        ));
        assert_eq!(cut_input(short), None);
        assert_eq!(out[1].text, "wrote vm.js");
        assert_eq!(replay(false)[0].tool_calls[0].arguments, long);
    }

    #[test]
    fn a_summary_keeps_the_prompt_not_the_note_after_it() {
        let note = TurnMessage {
            note: true,
            ..TurnMessage::user("[file @a.txt]")
        };
        let mut out = vec![TurnMessage::user("old"), TurnMessage::user("fix it"), note];
        apply_summary(&mut out, "S", None);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].text, "fix it");
    }
}
