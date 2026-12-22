//! Tool calls a model wrote into its reply instead of making them.
//!
//! Open models are trained on a markup for calls, which the server is meant
//! to turn into real ones. Where it does not (a local server without the
//! parser, or a step whose request had no tools), the markup arrives as text
//! and nothing runs. Two forms are read here:
//!
//! ```text
//! <tool_call>{"name": "read", "arguments": {"path": "a.py"}}</tool_call>
//! <function=read><parameter=path>a.py</parameter></function>
//! ```
//!
//! Only calls that end the reply count, outside a code fence and to a tool
//! the model has, so that a reply about the markup stays a reply.

use serde_json::Map;
use serde_json::Value;

use crate::model::ModelReply;
use crate::model::ModelToolCall;
use crate::model::ToolSchema;

/// Moves the calls written at the end of `reply`'s text into its tool calls.
pub fn take_calls(reply: &mut ModelReply, tools: &[ToolSchema], step: u32) {
    if !reply.tool_calls.is_empty() {
        return;
    }
    let Some(start) = ["<tool_call>", "<function="]
        .iter()
        .filter_map(|mark| reply.text.find(mark))
        .min()
    else {
        return;
    };
    let (before, written) = reply.text.split_at(start);
    if before.matches("```").count() % 2 == 1 {
        return;
    }
    let Some(calls) = parse(written, tools) else {
        return;
    };
    reply.tool_calls = calls
        .into_iter()
        .enumerate()
        .map(|(n, (name, arguments))| ModelToolCall {
            id: format!("written-{step}-{n}"),
            name,
            arguments: Value::Object(arguments).to_string(),
            extra: None,
        })
        .collect();
    reply.text = before.trim_end().to_string();
}

/// Every call in `text`; `None` when anything else is in it.
fn parse(text: &str, tools: &[ToolSchema]) -> Option<Vec<(String, Map<String, Value>)>> {
    let mut calls = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        if let Some(after) = rest
            .strip_prefix("<tool_call>")
            .or_else(|| rest.strip_prefix("</tool_call>"))
        {
            rest = after.trim_start();
        } else if let Some(after) = rest.strip_prefix("<function=") {
            let (name, body) = after.split_once('>')?;
            let tool = tools.iter().find(|tool| tool.name == name.trim())?;
            let (body, after) = body.split_once("</function>")?;
            calls.push((tool.name.clone(), parameters(body, tool)?));
            rest = after.trim_start();
        } else {
            let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
            let call = values.next()?.ok()?;
            let name = call.get("name")?.as_str()?;
            let tool = tools.iter().find(|tool| tool.name == name)?;
            let arguments = call.get("arguments").or_else(|| call.get("parameters"))?;
            calls.push((tool.name.clone(), arguments.as_object()?.clone()));
            rest = rest[values.byte_offset()..].trim_start();
        }
    }
    (!calls.is_empty()).then_some(calls)
}

/// The `<parameter=name>value</parameter>` parts of a call.
fn parameters(mut body: &str, tool: &ToolSchema) -> Option<Map<String, Value>> {
    let mut found = Map::new();
    loop {
        body = body.trim_start();
        if body.is_empty() {
            return Some(found);
        }
        let (name, after) = body.strip_prefix("<parameter=")?.split_once('>')?;
        let (value, after) = after.split_once("</parameter>")?;
        // The markup puts the value on lines of its own.
        let value = value
            .strip_prefix("\r\n")
            .or_else(|| value.strip_prefix('\n'))
            .unwrap_or(value);
        let value = value.strip_suffix('\n').unwrap_or(value);
        let name = name.trim();
        // Only what the schema does not call text is read as JSON.
        let text = tool.parameters["properties"][name]["type"] == "string";
        let value = match serde_json::from_str::<Value>(value.trim()) {
            Ok(parsed) if !text => parsed,
            _ => Value::String(value.to_string()),
        };
        found.insert(name.to_string(), value);
        body = after;
    }
}

/// Names agents give a tool that ends the task. Models trained with one call
/// it here too, where a turn ends with a plain reply.
const ENDINGS: &[&str] = &[
    "finish",
    "done",
    "submit",
    "end_turn",
    "final_answer",
    "complete_task",
    "task_complete",
    "attempt_completion",
];

/// Reads a call to an ending tool that is not offered as what it means: the
/// final reply. Its text is the call's own text, else what the model wrote
/// beside the call or, with neither, the last thing it said.
pub fn take_ending(reply: &mut ModelReply, tools: &[ToolSchema], said: &str) {
    let [call] = reply.tool_calls.as_slice() else {
        return;
    };
    if !ENDINGS.contains(&call.name.as_str()) || tools.iter().any(|tool| tool.name == call.name) {
        return;
    }
    let text = serde_json::from_str::<serde_json::Value>(&call.arguments)
        .ok()
        .and_then(|arguments| {
            let texts = arguments.as_object()?.values().filter_map(|v| v.as_str());
            texts.max_by_key(|text| text.len()).map(str::to_string)
        })
        .filter(|text| !text.trim().is_empty());
    if let Some(text) = text {
        reply.text = text;
    } else if reply.text.trim().is_empty() {
        reply.text = said.to_string();
    }
    reply.tool_calls.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn taken(text: &str) -> (String, Vec<(String, Value)>) {
        let tools = [ToolSchema {
            name: "read".to_string(),
            description: String::new(),
            parameters: json!({"properties": {
                "path": {"type": "string"}, "limit": {"type": "integer"},
            }}),
        }];
        let mut reply = ModelReply {
            text: text.to_string(),
            ..ModelReply::default()
        };
        take_calls(&mut reply, &tools, 3);
        let calls = reply
            .tool_calls
            .iter()
            .map(|call| {
                let arguments = serde_json::from_str(&call.arguments).expect("json");
                (call.id.clone(), arguments)
            })
            .collect();
        (reply.text, calls)
    }

    #[test]
    fn both_forms_become_calls() {
        assert_eq!(
            taken(
                "I will look.\n<function=read>\n<parameter=limit>\n60\n</parameter>\n<parameter=path>\n12\n</parameter>\n</function>\n</tool_call>"
            ),
            (
                "I will look.".to_string(),
                vec![(
                    "written-3-0".to_string(),
                    json!({"limit": 60, "path": "12"})
                )]
            )
        );
        let (text, calls) = taken(
            "<tool_call>\n{\"name\": \"read\", \"arguments\": {\"path\": \"a\"}}\n</tool_call>\n<tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"b\"}}</tool_call>",
        );
        assert_eq!((text.as_str(), calls.len()), ("", 2));
        assert_eq!(calls[1].1, json!({"path": "b"}));
    }

    #[test]
    fn text_about_calls_stays_text() {
        for text in [
            "Write `<function=read><parameter=path>a</parameter></function>` to read it.",
            "```\n<function=read><parameter=path>a</parameter></function>\n```",
            "<function=shell><parameter=cmd>ls</parameter></function>",
            "<function=read><parameter=path>a",
            "Done.",
        ] {
            assert_eq!(taken(text), (text.to_string(), vec![]), "{text}");
        }
    }

    #[test]
    fn a_call_to_end_is_the_reply() {
        let ending = |name: &str, arguments: &str, text: &str| {
            let mut reply = ModelReply {
                text: text.to_string(),
                tool_calls: vec![ModelToolCall {
                    id: "1".to_string(),
                    name: name.to_string(),
                    arguments: arguments.to_string(),
                    extra: None,
                }],
                ..Default::default()
            };
            take_ending(&mut reply, &[], "Fixed it.");
            (reply.text, reply.tool_calls.len())
        };
        let plain = |text: &str| (text.to_string(), 0);
        assert_eq!(
            ending("finish", r#"{"message":"All done."}"#, ""),
            plain("All done.")
        );
        assert_eq!(ending("finish", "{}", "Written."), plain("Written."));
        assert_eq!(ending("submit", "{}", ""), plain("Fixed it."));
        assert_eq!(ending("read", "{}", "x"), ("x".to_string(), 1));
    }
}
