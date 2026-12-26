//! `todo_write`: the model's own task list.
//!
//! The model sends the whole list each time; the loop answers the call
//! itself (no sandbox, no policy) with a one-line count, so a call costs a
//! few tokens. The list lives in the transcript as the call's arguments, so
//! it survives `--resume` with no extra state. Compaction would drop those
//! calls, so the loop appends the current list to the summary before the
//! summary is logged, and replay rebuilds the same text.

use serde::Deserialize;

use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ToolSchema;

pub const TODO_TOOL: &str = "todo_write";

/// Items in one list; more is a plan, not a checklist.
const MAX_ITEMS: usize = 50;
/// Bytes of one item.
const MAX_ITEM_BYTES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    InProgress,
    Completed,
}

/// A model adds fields it knows from elsewhere, such as a priority.
#[derive(Debug, Deserialize)]
struct Item {
    content: String,
    status: Status,
}

#[derive(Debug, Deserialize)]
struct Arguments {
    #[serde(alias = "tasks")]
    todos: Vec<Item>,
}

pub fn schema() -> ToolSchema {
    ToolSchema {
        name: TODO_TOOL.to_string(),
        description: "Keep a task list for work with several steps. Send the whole list each \
time: one item `in_progress` while you work on it, `completed` as soon as it is done. Skip it \
for a single quick step."
            .to_string(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "todos": {
                    "type": "array",
                    "maxItems": MAX_ITEMS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "content": { "type": "string", "description": "The step, in a few words." },
                            "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] }
                        },
                        "required": ["content", "status"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["todos"],
            "additionalProperties": false
        }),
    }
}

fn parse(arguments: &str) -> Result<Vec<Item>, String> {
    let parsed: Arguments = serde_json::from_str(arguments).map_err(|err| {
        format!(
            "invalid_arguments: {err}. Send {{\"todos\": [{{\"content\": \"...\", \"status\": \"pending|in_progress|completed\"}}]}}."
        )
    })?;
    if parsed.todos.len() > MAX_ITEMS {
        return Err(format!(
            "too_many: {} items; keep at most {MAX_ITEMS}.",
            parsed.todos.len()
        ));
    }
    if let Some(item) = parsed
        .todos
        .iter()
        .find(|item| item.content.trim().is_empty() || item.content.len() > MAX_ITEM_BYTES)
    {
        return Err(format!(
            "bad_item: every item needs content of 1 to {MAX_ITEM_BYTES} bytes (got {}).",
            item.content.len()
        ));
    }
    let working = parsed
        .todos
        .iter()
        .filter(|item| item.status == Status::InProgress)
        .count();
    if working > 1 {
        return Err(format!(
            "too_many_in_progress: {working} items are in_progress; keep one and mark the others pending or completed."
        ));
    }
    Ok(parsed.todos)
}

/// The loop's answer to a `todo_write` call.
pub fn answer(arguments: &str) -> String {
    let items = match parse(arguments) {
        Ok(items) => items,
        Err(message) => return message,
    };
    if items.is_empty() {
        return "Todo list cleared.".to_string();
    }
    let done = count(&items, Status::Completed);
    let pending = count(&items, Status::Pending);
    let current = items
        .iter()
        .find(|item| item.status == Status::InProgress)
        .map(|item| format!(", in progress: {}", item.content.trim()))
        .unwrap_or_default();
    format!(
        "Todo list saved: {} items, {done} done, {pending} pending{current}.",
        items.len()
    )
}

fn count(items: &[Item], status: Status) -> usize {
    items.iter().filter(|item| item.status == status).count()
}

/// Whether `messages` hold a `todo_write` call.
pub fn called_in(messages: &[ChatMessage]) -> bool {
    messages
        .iter()
        .flat_map(|message| &message.tool_calls)
        .any(|call| call.name == TODO_TOOL)
}

/// How a refused list's result starts: a Task hook blocked it.
pub const BLOCKED_PREFIX: &str = "blocked by a Task";

/// Whether the result of call `id` says a hook refused the list.
fn refused(messages: &[ChatMessage], id: &str) -> bool {
    messages.iter().any(|message| {
        message.tool_call_id.as_deref() == Some(id) && message.content.starts_with(BLOCKED_PREFIX)
    })
}

/// The latest list that counts: valid, not refused by a hook, and not the
/// call `skip` (the one being answered).
fn latest(messages: &[ChatMessage], skip: Option<&str>) -> Option<Vec<Item>> {
    messages
        .iter()
        .rev()
        .filter(|message| message.role == ChatRole::Assistant)
        .flat_map(|message| message.tool_calls.iter().rev())
        .filter(|call| {
            call.name == TODO_TOOL && Some(call.id.as_str()) != skip && !refused(messages, &call.id)
        })
        .find_map(|call| parse(&call.arguments).ok())
}

/// One task: its number in the new list, from 1, and its text.
pub type Task = (usize, String);

/// What a `todo_write` call changes against the latest list.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub created: Vec<Task>,
    pub completed: Vec<Task>,
}

/// What `todo_write` call `id` changes against the latest earlier list in
/// `messages`: the tasks it adds and the tasks it marks completed. `None`
/// when the call is not a valid list.
pub fn changes(messages: &[ChatMessage], id: &str, arguments: &str) -> Option<Changes> {
    let items = parse(arguments).ok()?;
    let before = latest(messages, Some(id)).unwrap_or_default();
    let was = |content: &str| {
        before
            .iter()
            .find(|item| item.content.trim() == content.trim())
            .map(|item| item.status)
    };
    let mut created = Vec::new();
    let mut completed = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let entry = (index + 1, item.content.trim().to_string());
        match was(&item.content) {
            None => {
                if item.status == Status::Completed {
                    completed.push(entry.clone());
                }
                created.push(entry);
            }
            Some(status) if status != Status::Completed && item.status == Status::Completed => {
                completed.push(entry)
            }
            Some(_) => {}
        }
    }
    Some(Changes { created, completed })
}

/// The latest valid list in `messages`, as a checklist; `None` when there is
/// none, it is empty or every item is done.
pub fn current(messages: &[ChatMessage]) -> Option<String> {
    let items = latest(messages, None)?;
    if items.iter().all(|item| item.status == Status::Completed) {
        return None;
    }
    let lines: Vec<String> = items
        .iter()
        .map(|item| {
            let mark = match item.status {
                Status::Completed => "[x]",
                Status::InProgress => "[>]",
                Status::Pending => "[ ]",
            };
            format!("- {mark} {}", item.content.trim())
        })
        .collect();
    Some(format!(
        "Your todo list (latest todo_write; [>] is in progress):\n{}",
        lines.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelToolCall;
    use pretty_assertions::assert_eq;

    fn call(arguments: &str) -> ChatMessage {
        ChatMessage::assistant(
            "",
            vec![ModelToolCall {
                id: "c".to_string(),
                name: TODO_TOOL.to_string(),
                arguments: arguments.to_string(),
                extra: None,
            }],
        )
    }

    const LIST: &str = r#"{"todos":[{"content":"read the code","status":"completed"},{"content":"fix the bug","status":"in_progress"},{"content":"run tests","status":"pending"}]}"#;

    #[test]
    fn a_list_is_answered_with_a_short_count() {
        assert_eq!(
            answer(LIST),
            "Todo list saved: 3 items, 1 done, 1 pending, in progress: fix the bug."
        );
        assert_eq!(answer(r#"{"todos":[]}"#), "Todo list cleared.");
    }

    #[test]
    fn bad_lists_are_refused_with_the_fix() {
        let two = r#"{"todos":[{"content":"a","status":"in_progress"},{"content":"b","status":"in_progress"}]}"#;
        assert!(answer(two).starts_with("too_many_in_progress: 2 items"));
        assert!(
            answer(r#"{"todos":[{"content":"a","status":"doing"}]}"#)
                .starts_with("invalid_arguments:")
        );
        assert!(
            answer(r#"{"todos":[{"content":" ","status":"pending"}]}"#).starts_with("bad_item:")
        );
    }

    #[test]
    fn the_latest_valid_list_is_the_current_one() {
        let messages = vec![
            ChatMessage::user("task".to_string()),
            call(r#"{"todos":[{"content":"old","status":"pending"}]}"#),
            call(LIST),
            call(r#"{"todos":"not a list"}"#),
        ];
        assert_eq!(
            current(&messages).as_deref(),
            Some(
                "Your todo list (latest todo_write; [>] is in progress):\n- [x] read the code\n- [>] fix the bug\n- [ ] run tests"
            )
        );
        let finished = vec![call(r#"{"todos":[{"content":"a","status":"completed"}]}"#)];
        assert_eq!(current(&finished), None);
        assert_eq!(current(&[]), None);
    }

    #[test]
    fn changes_name_new_and_newly_completed_tasks_and_skip_refused_lists() {
        let mut messages = vec![call(
            r#"{"todos":[{"content":"read","status":"in_progress"},{"content":"fix","status":"pending"}]}"#,
        )];
        let next = r#"{"todos":[{"content":"read","status":"completed"},{"content":"fix","status":"in_progress"},{"content":"test","status":"pending"}]}"#;
        let found = changes(&messages, "new", next).expect("valid");
        assert_eq!(found.created, vec![(3, "test".to_string())]);
        assert_eq!(found.completed, vec![(1, "read".to_string())]);
        // A list a hook refused does not count as the latest.
        let mut refused_call = call(next);
        refused_call.tool_calls[0].id = "c2".to_string();
        messages.push(refused_call);
        messages.push(ChatMessage::tool(
            "c2",
            format!("{BLOCKED_PREFIX}Completed hook: no"),
        ));
        assert_eq!(
            changes(&messages, "new", next)
                .expect("valid")
                .created
                .len(),
            1
        );
        // The call being answered is not its own "before".
        assert_eq!(
            changes(&messages, "c", next).expect("valid").created.len(),
            3
        );
        assert!(current(&messages).expect("list").contains("[>] read"));
        assert!(changes(&messages, "new", "not json").is_none());
    }
}
