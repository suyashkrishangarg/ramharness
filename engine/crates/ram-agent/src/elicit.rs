//! MCP elicitation: a server asks the user for input in the middle of a
//! tool call (ADR 0021 addendum).
//!
//! 1. `Elicitation` hooks (matcher: the server name) may answer first. Exit 2
//!    or a block declines. `hookSpecificOutput.action` (`accept`, `decline`
//!    or `cancel`) with `content` is the answer, and the user is not asked.
//! 2. Otherwise the user answers through the session's approver: each field
//!    of a form becomes a question, and a URL request asks whether the user
//!    opened the page and finished there. Nobody to ask declines.
//! 3. `ElicitationResult` hooks see the user's answer before it is sent, and
//!    may replace it the same way; exit 2 makes it a decline.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;
use serde_json::json;

use crate::approval::Approver;
use crate::hooks::HookEvent;
use crate::hooks::Hooks;

pub type ElicitFuture = Pin<Box<dyn Future<Output = Value> + Send>>;

/// Answers a server's elicitation: `{"action": ..., "content": ...}`.
pub trait Elicitor: Send + Sync {
    /// `request` is the MCP request (`mode`, `message`, `requestedSchema`,
    /// `url`, `elicitationId`).
    fn elicit(&self, server: &str, request: Value) -> ElicitFuture;
}

/// The session's elicitor: its hooks, then its user.
pub struct SessionElicitor {
    hooks: Option<Arc<Hooks>>,
    approver: Option<Arc<dyn Approver>>,
}

impl SessionElicitor {
    pub fn new(hooks: Option<Arc<Hooks>>, approver: Option<Arc<dyn Approver>>) -> Self {
        Self { hooks, approver }
    }
}

fn answer(action: &str, content: Option<Value>) -> Value {
    match content {
        Some(content) if action == "accept" => json!({"action": action, "content": content}),
        _ => json!({"action": action}),
    }
}

impl Elicitor for SessionElicitor {
    fn elicit(&self, server: &str, request: Value) -> ElicitFuture {
        let hooks = self.hooks.clone();
        let approver = self.approver.clone();
        let server = server.to_string();
        Box::pin(async move {
            let mode = request["mode"].as_str().unwrap_or("form").to_string();
            let mut input = json!({
                "mcp_server_name": server,
                "message": request["message"],
                "mode": mode,
            });
            for (from, to) in [
                ("url", "url"),
                ("elicitationId", "elicitation_id"),
                ("requestedSchema", "requested_schema"),
            ] {
                if let Some(value) = request.get(from) {
                    input[to] = value.clone();
                }
            }
            if let Some(hooks) = hooks
                .as_ref()
                .filter(|h| h.has(HookEvent::Elicitation, Some(&server)))
            {
                let outcome = hooks
                    .run(HookEvent::Elicitation, Some(&server), input.clone())
                    .await;
                if outcome.blocked.is_some() {
                    return answer("decline", None);
                }
                if let Some(said) = outcome.elicitation {
                    return said;
                }
            }
            let mut reply = match approver.filter(|a| a.can_answer_questions() || mode == "url") {
                None => answer("decline", None),
                Some(approver) => ask_user(approver.as_ref(), &server, &mode, &request).await,
            };
            if let Some(hooks) =
                hooks.filter(|h| h.has(HookEvent::ElicitationResult, Some(&server)))
            {
                let mut result = json!({
                    "mcp_server_name": server,
                    "action": reply["action"],
                    "mode": mode,
                });
                if let Some(content) = reply.get("content") {
                    result["content"] = content.clone();
                }
                if let Some(id) = request.get("elicitationId") {
                    result["elicitation_id"] = id.clone();
                }
                let outcome = hooks
                    .run(HookEvent::ElicitationResult, Some(&server), result)
                    .await;
                if outcome.blocked.is_some() {
                    reply = answer("decline", None);
                } else if let Some(said) = outcome.elicitation {
                    reply = said;
                }
            }
            reply
        })
    }
}

/// Puts the request to the user: one question per form field, or a yes/no
/// for a page to open.
async fn ask_user(approver: &dyn Approver, server: &str, mode: &str, request: &Value) -> Value {
    let message = request["message"].as_str().unwrap_or_default();
    if mode == "url" {
        let url = request["url"].as_str().unwrap_or_default();
        let done = approver
            .ask(
                &format!("mcp__{server}"),
                &format!("open {url} and finish there"),
                &format!("the MCP server {server} asks: {message}"),
                &Value::Null,
            )
            .await;
        return answer(if done { "accept" } else { "decline" }, None);
    }
    let schema = &request["requestedSchema"];
    let properties = schema["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut questions = Vec::new();
    let mut fields = Vec::new();
    for (name, spec) in &properties {
        let title = spec["title"].as_str().unwrap_or(name);
        let detail = spec["description"].as_str().unwrap_or_default();
        let question = format!(
            "{server} asks: {message} {title}{}?",
            if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            }
        );
        let options: Vec<Value> = match (spec["type"].as_str(), spec.get("enum")) {
            (_, Some(Value::Array(choices))) => choices
                .iter()
                .filter_map(Value::as_str)
                .map(|choice| json!({"label": choice, "description": ""}))
                .collect(),
            (Some("boolean"), _) => vec![
                json!({"label": "yes", "description": ""}),
                json!({"label": "no", "description": ""}),
            ],
            _ => Vec::new(),
        };
        questions.push(json!({
            "question": question,
            "header": title.chars().take(12).collect::<String>(),
            "options": options,
            "multiSelect": false,
        }));
        fields.push((
            name.clone(),
            question,
            spec["type"].as_str().unwrap_or("string").to_string(),
        ));
    }
    let Some(answers) = approver.question(&Value::Array(questions)).await else {
        return answer("cancel", None);
    };
    let mut content = serde_json::Map::new();
    for (name, question, kind) in fields {
        let Some(text) = answers.get(&question).and_then(Value::as_str) else {
            continue;
        };
        let value = match kind.as_str() {
            "boolean" => json!(matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "yes" | "true" | "y"
            )),
            "integer" => text.trim().parse::<i64>().map_or(json!(text), |n| json!(n)),
            "number" => text.trim().parse::<f64>().map_or(json!(text), |n| json!(n)),
            _ => json!(text),
        };
        content.insert(name, value);
    }
    answer("accept", Some(Value::Object(content)))
}
