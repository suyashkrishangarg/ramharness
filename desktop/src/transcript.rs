//! Pure event reducer turning `ramharness` JSON-RPC events into desktop UI items.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Done,
    Failed,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Add,
    Remove,
    Meta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    User {
        text: String,
    },
    Assistant {
        id: String,
        text: String,
    },
    Tool {
        call_id: String,
        tool: String,
        summary: String,
        status: ToolStatus,
        output: String,
        diff: Vec<DiffLine>,
    },
    Note {
        source: String,
        text: String,
    },
    Status {
        text: String,
        error: bool,
    },
}

#[derive(Debug, Default)]
pub struct Transcript {
    pub items: Vec<Item>,
    pub last_seq: u64,
    pub context_tokens: u64,
    pub total_tokens: u64,
    pub active_model: Option<String>,
}

const OUTPUT_LIMIT: usize = 6000;
const DIFF_LINE_LIMIT: usize = 40;
const STEER_PREFIX: &str = "[the user, while you worked] ";

impl Transcript {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn push_pending_steer(&mut self, text: &str) {
        self.items.push(Item::Note {
            source: "steer".to_string(),
            text: format!("{text} (sent)"),
        });
    }

    pub fn apply(&mut self, event: &Value) -> bool {
        let seq = event["seq"].as_u64().unwrap_or(0);
        if seq > 0 && seq <= self.last_seq {
            return false;
        }
        if seq > 0 {
            self.last_seq = seq;
        }
        let kind = event["kind"].as_str().unwrap_or_default();
        let p = &event["payload"];
        match kind {
            "turn.started" => {
                self.items.push(Item::User {
                    text: as_text(&p["prompt"]),
                });
                true
            }
            "item.started" => {
                let item_type = p["item_type"].as_str();
                if item_type.is_none() || matches!(item_type, Some("message" | "agent_message")) {
                    let _ = self.assistant_mut(&as_text(&p["item_id"]));
                }
                true
            }
            "item.delta" => {
                let id = as_text(&p["item_id"]);
                self.assistant_mut(&id).push_str(&as_text(&p["delta"]));
                true
            }
            "item.completed" => {
                let id = as_text(&p["item_id"]);
                if let Some(text) = p["text"].as_str()
                    && !text.is_empty()
                {
                    let slot = self.assistant_mut(&id);
                    slot.clear();
                    slot.push_str(text);
                }
                true
            }
            "tool.started" => {
                let tool = as_text(&p["tool"]);
                let summary = summarize(&tool, &p["arguments"]);
                let diff = extract_diff(&tool, &p["arguments"]);
                self.items.push(Item::Tool {
                    call_id: as_text(&p["call_id"]),
                    tool,
                    summary,
                    status: ToolStatus::Running,
                    output: String::new(),
                    diff,
                });
                true
            }
            "tool.completed" | "tool.failed" | "tool.denied" | "tool.interrupted" => {
                let call_id = as_text(&p["call_id"]);
                let tool_name = as_text(&p["tool"]);
                let status = match kind {
                    "tool.completed" => ToolStatus::Done,
                    "tool.denied" => ToolStatus::Denied,
                    _ => ToolStatus::Failed,
                };
                let mut output = as_text(&p["output"]);
                if output.len() > OUTPUT_LIMIT {
                    let mut end = OUTPUT_LIMIT;
                    while end > 0 && !output.is_char_boundary(end) {
                        end -= 1;
                    }
                    output.truncate(end);
                    output.push_str("\n…");
                }
                if let Some(Item::Tool {
                    status: slot_status,
                    output: slot_output,
                    ..
                }) = self
                    .items
                    .iter_mut()
                    .find(|item| matches!(item, Item::Tool { call_id: id, .. } if id == &call_id))
                {
                    *slot_status = status;
                    *slot_output = output;
                } else {
                    self.items.push(Item::Tool {
                        call_id,
                        tool: tool_name.clone(),
                        summary: tool_name,
                        status,
                        output,
                        diff: Vec::new(),
                    });
                }
                true
            }
            "model.call" => {
                if let Some(model) = p["model"].as_str() {
                    self.active_model = Some(model.to_string());
                }
                let usage = &p["usage"];
                if let Some(input) = usage["input_tokens"].as_u64() {
                    self.context_tokens = input;
                }
                if let Some(total) = usage["total_tokens"].as_u64() {
                    self.total_tokens = self.total_tokens.saturating_add(total);
                }
                true
            }
            "context.note" => {
                let source = as_text(&p["source"]);
                let message = as_text(&p["message"]);
                let text = message
                    .strip_prefix(STEER_PREFIX)
                    .unwrap_or(&message)
                    .to_string();
                self.items.push(Item::Note { source, text });
                true
            }
            "turn.completed" => {
                let message = as_text(&p["message"]);
                if !message.is_empty() {
                    let already = self.items.iter().any(|item| {
                        matches!(item, Item::Assistant { text, .. } if text.trim() == message.trim())
                    });
                    if !already {
                        self.items.push(Item::Assistant {
                            id: format!("final-{seq}"),
                            text: message,
                        });
                    }
                }
                true
            }
            "turn.failed" => {
                let err = p["error"]
                    .as_str()
                    .or_else(|| p["reason"].as_str())
                    .unwrap_or("unknown error");
                self.items.push(Item::Status {
                    text: format!("Turn failed: {err}"),
                    error: true,
                });
                true
            }
            "turn.cancelled" | "turn.interrupted" => {
                self.items.push(Item::Status {
                    text: "Interrupted.".to_string(),
                    error: false,
                });
                true
            }
            _ => false,
        }
    }

    fn assistant_mut(&mut self, id: &str) -> &mut String {
        let pos = self
            .items
            .iter()
            .position(|item| matches!(item, Item::Assistant { id: existing, .. } if existing == id))
            .unwrap_or_else(|| {
                self.items.push(Item::Assistant {
                    id: id.to_string(),
                    text: String::new(),
                });
                self.items.len() - 1
            });
        match &mut self.items[pos] {
            Item::Assistant { text, .. } => text,
            _ => unreachable!("pos points to Item::Assistant"),
        }
    }
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn parse_args(args: &Value) -> Option<Value> {
    match args {
        Value::Object(_) => Some(args.clone()),
        Value::String(s) => serde_json::from_str(s).ok(),
        _ => None,
    }
}

pub fn summarize(tool: &str, args: &Value) -> String {
    let Some(obj) = parse_args(args) else {
        return tool.to_string();
    };
    for key in [
        "command",
        "path",
        "file_path",
        "pattern",
        "query",
        "url",
        "description",
    ] {
        if let Some(text) = obj[key].as_str()
            && !text.is_empty()
        {
            let first = text.lines().next().unwrap_or(text);
            return if first.len() > 96 {
                format!("{}…", &first[..93])
            } else {
                first.to_string()
            };
        }
    }
    tool.to_string()
}

pub fn extract_diff(tool: &str, args: &Value) -> Vec<DiffLine> {
    let Some(obj) = parse_args(args) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    match tool {
        "edit" => {
            if let Some(old) = obj["old_string"].as_str() {
                for l in old.lines() {
                    if lines.len() >= DIFF_LINE_LIMIT {
                        break;
                    }
                    lines.push(DiffLine {
                        kind: DiffKind::Remove,
                        text: l.to_string(),
                    });
                }
            }
            if let Some(new) = obj["new_string"].as_str() {
                for l in new.lines() {
                    if lines.len() >= DIFF_LINE_LIMIT {
                        break;
                    }
                    lines.push(DiffLine {
                        kind: DiffKind::Add,
                        text: l.to_string(),
                    });
                }
            }
        }
        "apply_patch" => {
            if let Some(patch) = obj["patch"].as_str() {
                for l in patch.lines() {
                    if lines.len() >= DIFF_LINE_LIMIT {
                        break;
                    }
                    if let Some(rest) = l.strip_prefix('+') {
                        lines.push(DiffLine {
                            kind: DiffKind::Add,
                            text: rest.to_string(),
                        });
                    } else if let Some(rest) = l.strip_prefix('-') {
                        lines.push(DiffLine {
                            kind: DiffKind::Remove,
                            text: rest.to_string(),
                        });
                    } else if l.starts_with("@@")
                        || l.starts_with("*** Update File:")
                        || l.starts_with("*** Add File:")
                    {
                        lines.push(DiffLine {
                            kind: DiffKind::Meta,
                            text: l.to_string(),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reduces_prompt_tools_diffs_and_usage() {
        let mut t = Transcript::default();
        t.apply(&json!({"seq": 1, "kind": "turn.started", "payload": {"prompt": "fix bug"}}));
        t.apply(&json!({
            "seq": 2,
            "kind": "tool.started",
            "payload": {
                "call_id": "c1",
                "tool": "edit",
                "arguments": {"path": "src/main.rs", "old_string": "old()", "new_string": "new()"}
            }
        }));
        t.apply(&json!({
            "seq": 3,
            "kind": "tool.completed",
            "payload": {"call_id": "c1", "tool": "edit", "output": "edited src/main.rs"}
        }));
        t.apply(&json!({
            "seq": 4,
            "kind": "model.call",
            "payload": {"model": "gemini-3.5-flash-lite", "usage": {"input_tokens": 1200, "total_tokens": 1500}}
        }));
        t.apply(&json!({"seq": 5, "kind": "turn.completed", "payload": {"message": "Done."}}));

        assert_eq!(t.items.len(), 3);
        assert_eq!(t.context_tokens, 1200);
        assert_eq!(t.total_tokens, 1500);
        assert_eq!(t.active_model.as_deref(), Some("gemini-3.5-flash-lite"));
        match &t.items[1] {
            Item::Tool { status, diff, .. } => {
                assert_eq!(*status, ToolStatus::Done);
                assert_eq!(diff.len(), 2);
                assert_eq!(diff[0].kind, DiffKind::Remove);
                assert_eq!(diff[1].kind, DiffKind::Add);
            }
            other => panic!("expected tool item, got {other:?}"),
        }
    }
}
