//! Tool arguments that say the right thing in the wrong form.
//!
//! Models send `"20"` for 20, a list as the text of a list, `null` for what
//! they leave out, or `file_path` for `path`. What was meant is not in doubt,
//! and a refusal costs a whole step, so the call is put right against the
//! tool's schema before it is logged and run: the conversation then shows the
//! form that works. What stays unclear stays as it is, for the tool to refuse.

use serde_json::Map;
use serde_json::Value;

use crate::model::ModelReply;
use crate::model::ToolSchema;

/// The shells a session may offer, and what models call them when they do not
/// look: 51 calls of `shell` in 836 recorded runs, a step lost with each.
const SHELLS: &[&str] = &["pwsh", "bash"];
const SHELL_NAMES: &[&str] = &["shell", "bash", "sh", "pwsh", "powershell", "terminal"];

/// Puts the calls of `reply` into the form their tools take: the name of the
/// shell, and the arguments.
pub fn calls(reply: &mut ModelReply, tools: &[ToolSchema]) {
    let offered = |name: &str| tools.iter().any(|tool| tool.name == name);
    let shell = SHELLS.iter().find(|shell| offered(shell));
    for call in &mut reply.tool_calls {
        if let Some(shell) = shell
            && !offered(&call.name)
            && SHELL_NAMES.contains(&call.name.to_ascii_lowercase().as_str())
        {
            call.name = (*shell).to_string();
        }
        let Some(tool) = tools.iter().find(|tool| tool.name == call.name) else {
            continue;
        };
        let parsed = serde_json::from_str::<Value>(&call.arguments);
        let broken = parsed.is_err();
        let Some(before) = parsed
            .ok()
            .or_else(|| serde_json::from_str(&escape_controls(&call.arguments)).ok())
        else {
            continue;
        };
        let after = value(before.clone(), &tool.parameters);
        if broken || after != before {
            call.arguments = after.to_string();
        }
    }
}

/// Line breaks and tabs written as they are inside a string, which JSON does
/// not allow, as escapes.
fn escape_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut inside, mut escaped) = (false, false);
    for c in text.chars() {
        match c {
            '\n' if inside => out.push_str("\\n"),
            '\r' if inside => out.push_str("\\r"),
            '\t' if inside => out.push_str("\\t"),
            _ => out.push(c),
        }
        inside ^= c == '"' && !escaped;
        escaped = inside && c == '\\' && !escaped;
    }
    out
}

fn value(given: Value, schema: &Value) -> Value {
    // A schema with several forms (`anyOf`, a list of types) takes it as it is.
    let Some(kind) = schema["type"].as_str() else {
        return given;
    };
    match (kind, given) {
        ("object", Value::Object(map)) => Value::Object(object(map, schema)),
        ("array", Value::Array(items)) => Value::Array(
            items
                .into_iter()
                .map(|item| value(item, &schema["items"]))
                .collect(),
        ),
        ("object" | "array", Value::String(text)) => {
            match serde_json::from_str::<Value>(text.trim()) {
                Ok(inner) if inner.is_object() && kind == "object" => value(inner, schema),
                Ok(inner) if inner.is_array() && kind == "array" => value(inner, schema),
                _ if kind == "array" && schema["items"]["type"] == "string" => {
                    Value::Array(vec![Value::String(text)])
                }
                _ => Value::String(text),
            }
        }
        ("integer", Value::Number(number)) => match number.as_f64() {
            Some(float) if !number.is_i64() && !number.is_u64() && whole(float) => {
                Value::from(float as i64)
            }
            _ => Value::Number(number),
        },
        ("integer", Value::String(text)) => match text.trim().parse::<f64>() {
            Ok(float) if whole(float) => Value::from(float as i64),
            _ => Value::String(text),
        },
        ("number", Value::String(text)) => match text.trim().parse::<f64>() {
            Ok(float) if float.is_finite() => Value::from(float),
            _ => Value::String(text),
        },
        ("boolean", Value::String(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(text),
        },
        ("string", Value::Number(number)) => Value::String(number.to_string()),
        ("string", Value::Bool(on)) => Value::String(on.to_string()),
        (_, given) => given,
    }
}

/// Whether a float is a whole number an `i64` holds exactly.
fn whole(float: f64) -> bool {
    float.fract() == 0.0 && float.abs() < 9e15
}

fn object(mut map: Map<String, Value>, schema: &Value) -> Map<String, Value> {
    let Some(properties) = schema["properties"].as_object() else {
        return map;
    };
    let required: Vec<&str> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    // `file_path` for `path`, `old_str` for `old_string`: a missing argument
    // under a longer or shorter name that is no argument of the tool.
    for name in required
        .iter()
        .filter(|name| properties.contains_key(**name))
    {
        if map.get(*name).is_some_and(|value| !value.is_null()) {
            continue;
        }
        let alike: Vec<String> = map
            .keys()
            .filter(|key| !properties.contains_key(*key))
            .filter(|key| key.len() > 2 && (key.contains(name) || name.contains(key.as_str())))
            .cloned()
            .collect();
        if let [key] = alike.as_slice()
            && let Some(given) = map.remove(key)
        {
            map.insert((*name).to_string(), given);
        }
    }
    // One text is missing and one is left over: `path` for `url`, from a model
    // that calls a tool it has not loaded. Words about the call are no such text.
    let missing: Vec<&&str> = required
        .iter()
        .filter(|name| map.get(**name).is_none_or(Value::is_null))
        .collect();
    let over: Vec<String> = map
        .iter()
        .filter(|(key, given)| {
            given.is_string()
                && !properties.contains_key(*key)
                && !["description", "reason", "explanation", "title"].contains(&key.as_str())
        })
        .map(|(key, _)| key.clone())
        .collect();
    if let ([name], [key]) = (missing.as_slice(), over.as_slice())
        && properties
            .get(**name)
            .is_some_and(|property| property["type"] == "string" && property["enum"].is_null())
        && let Some(given) = map.remove(key)
    {
        map.insert((**name).to_string(), given);
    }
    map.into_iter()
        .filter(|(key, given)| !given.is_null() || required.contains(&key.as_str()))
        .map(|(key, given)| {
            let given = match properties.get(&key) {
                Some(schema) => value(given, schema),
                None => given,
            };
            (key, given)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelToolCall;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn repaired(arguments: &str) -> String {
        let tool = ToolSchema {
            name: "t".to_string(),
            description: String::new(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "limit": { "type": "integer" },
                    "all": { "type": "boolean" },
                    "names": { "type": "array", "items": { "type": "string" } },
                    "steps": { "type": "array", "items": { "type": "object", "properties": {
                        "n": { "type": "integer" } } } },
                    "any": { "anyOf": [{ "type": "string" }, { "type": "integer" }] }
                },
                "required": ["path"]
            }),
        };
        let mut reply = ModelReply {
            tool_calls: vec![ModelToolCall {
                id: "c".to_string(),
                name: "t".to_string(),
                arguments: arguments.to_string(),
                extra: None,
            }],
            ..ModelReply::default()
        };
        calls(&mut reply, &[tool]);
        reply.tool_calls.remove(0).arguments
    }

    #[test]
    fn a_shell_by_another_name_is_the_shell_there_is() {
        let named = |name: &str, offered: &[&str]| {
            let tools: Vec<ToolSchema> = (offered.iter())
                .map(|name| ToolSchema {
                    name: (*name).to_string(),
                    description: String::new(),
                    parameters: json!({ "type": "object" }),
                })
                .collect();
            let mut reply = ModelReply {
                tool_calls: vec![ModelToolCall {
                    id: "c".to_string(),
                    name: name.to_string(),
                    arguments: "{}".to_string(),
                    extra: None,
                }],
                ..ModelReply::default()
            };
            calls(&mut reply, &tools);
            reply.tool_calls.remove(0).name
        };
        assert_eq!(named("shell", &["read", "pwsh"]), "pwsh");
        assert_eq!(named("bash", &["pwsh"]), "pwsh");
        assert_eq!(named("bash", &["pwsh", "bash"]), "bash");
        // Without a shell on offer there is none to mean, and a tool of that name is itself.
        assert_eq!(named("shell", &["read"]), "shell");
        assert_eq!(named("shell", &["shell", "bash"]), "shell");
        assert_eq!(named("reed", &["pwsh"]), "reed");
    }

    #[test]
    fn arguments_take_the_form_the_tool_wants() {
        for (given, wanted) in [
            (
                json!({"path": "a", "limit": "20", "all": "True"}),
                json!({"path": "a", "limit": 20, "all": true}),
            ),
            (
                json!({"path": "a", "limit": 20.0, "all": null}),
                json!({"path": "a", "limit": 20}),
            ),
            (json!({"file_path": "a"}), json!({"path": "a"})),
            (
                json!({"url": "a", "description": "why"}),
                json!({"path": "a", "description": "why"}),
            ),
            (
                json!({"path": "a", "names": "[\"x\", \"y\"]"}),
                json!({"path": "a", "names": ["x", "y"]}),
            ),
            (
                json!({"path": "a", "names": "x"}),
                json!({"path": "a", "names": ["x"]}),
            ),
            (
                json!({"path": "a", "steps": "[{\"n\": \"1\"}]"}),
                json!({"path": "a", "steps": [{"n": 1}]}),
            ),
        ] {
            let got: Value = serde_json::from_str(&repaired(&given.to_string())).expect("json");
            assert_eq!(got, wanted);
        }
        let got: Value =
            serde_json::from_str(&repaired("{\"path\": \"a\n\tb \\\"c\\\"\n\"}")).expect("json");
        assert_eq!(got, json!({"path": "a\n\tb \"c\"\n"}));
    }

    #[test]
    fn what_is_right_or_unclear_stays_as_it_was() {
        for same in [
            "{ \"path\": \"a\",  \"limit\": 3 }",
            "{\"path\":\"20\",\"any\":\"5\"}",
            "{\"path\":\"a\",\"limit\":\"many\"}",
            "{\"path\":\"a\",\"file_path\":\"b\"}",
            "{\"src_path\":\"a\",\"dst_path\":\"b\"}",
            "{\"path\": \"cut of",
        ] {
            assert_eq!(repaired(same), same);
        }
    }
}
