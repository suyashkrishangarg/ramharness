//! `ask_user`: Claude Code's AskUserQuestion. The model asks the user one to
//! four multiple-choice questions and gets the answers as the tool result.
//!
//! It is offered only when someone can answer: a `run` on a terminal, or a
//! `serve` session whose clients answer approvals ([`Approver::question`]).
//! Subagents never get it. The user may always pick an option or type their
//! own answer; nobody answering ends the call with a note telling the model
//! to go on with its best judgement.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use crate::approval::Approver;
use crate::external::ExternalCallFuture;
use crate::external::ExternalSchemasFuture;
use crate::external::ExternalTools;
use crate::model::ToolSchema;

/// The tool name.
pub const ASK_TOOL: &str = "ask_user";

/// How long the user has to answer.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Asks through the session's approver.
pub struct AskUser {
    approver: Arc<dyn Approver>,
}

impl AskUser {
    pub fn new(approver: Arc<dyn Approver>) -> Self {
        Self { approver }
    }
}

/// The schema, after Claude Code's AskUserQuestion.
pub fn schema() -> ToolSchema {
    ToolSchema {
        name: ASK_TOOL.to_string(),
        description: "Ask the user one to four multiple-choice questions when a decision is \
                      genuinely theirs and cannot be settled from the request, the code or a \
                      sensible default. The user can also type their own answer. Do not ask \
                      for permission to proceed; ask only what changes what you do next."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": {"type": "string", "description": "The complete question, ending with a question mark."},
                            "header": {"type": "string", "description": "A short label, at most 12 characters."},
                            "options": {
                                "type": "array",
                                "minItems": 2,
                                "maxItems": 4,
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": {"type": "string", "description": "One to five words."},
                                        "description": {"type": "string", "description": "What choosing it means."}
                                    },
                                    "required": ["label", "description"]
                                }
                            },
                            "multiSelect": {"type": "boolean", "description": "Allow several options."}
                        },
                        "required": ["question", "header", "options", "multiSelect"]
                    }
                }
            },
            "required": ["questions"],
            "additionalProperties": false
        }),
    }
}

/// Checks the questions; the message explains the first problem.
pub fn validate(arguments: &Value) -> Result<&Vec<Value>, String> {
    let questions = arguments
        .get("questions")
        .and_then(Value::as_array)
        .filter(|list| (1..=4).contains(&list.len()))
        .ok_or("`questions` must list one to four questions")?;
    for question in questions {
        let text = question
            .get("question")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .ok_or("each question needs its `question` text")?;
        let options = question
            .get("options")
            .and_then(Value::as_array)
            .filter(|list| (2..=4).contains(&list.len()))
            .ok_or_else(|| format!("{text:?} needs two to four `options`"))?;
        if options.iter().any(|option| {
            option
                .get("label")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        }) {
            return Err(format!("every option of {text:?} needs a `label`"));
        }
    }
    Ok(questions)
}

/// The tool result the model reads.
pub fn render(questions: &[Value], answers: &Value) -> String {
    let mut text = String::from("The user answered:\n");
    for question in questions {
        let asked = question
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let answer = match answers.get(asked) {
            Some(Value::String(one)) => one.clone(),
            Some(Value::Array(many)) => many
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            _ => "(no answer)".to_string(),
        };
        text.push_str(&format!("- {asked} -> {answer}\n"));
    }
    text
}

impl ExternalTools for AskUser {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async { vec![schema()] })
    }

    fn handles(&self, name: &str) -> bool {
        name == ASK_TOOL
    }

    fn timeout(&self, _name: &str) -> Duration {
        ANSWER_TIMEOUT + Duration::from_secs(5)
    }

    /// Asking changes nothing; the user sees the question itself.
    fn policy_class(&self, _name: &str) -> Option<ram_tools::ToolClass> {
        None
    }

    fn call(&self, _name: &str, arguments: Value) -> ExternalCallFuture {
        let questions = match validate(&arguments) {
            Ok(questions) => questions.clone(),
            Err(problem) => {
                return Box::pin(async move {
                    Err(format!(
                        "invalid_arguments: {problem}.\nRemedy: fix the questions and ask again."
                    ))
                });
            }
        };
        let answer = self.approver.question(&Value::Array(questions.clone()));
        Box::pin(async move {
            match answer.await {
                Some(answers) => Ok(render(&questions, &answers)),
                None => Ok(
                    "The user did not answer. Go on with your best judgement and say \
                            which choice you made and why."
                        .to_string(),
                ),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted(Value);

    impl Approver for Scripted {
        fn ask(&self, _: &str, _: &str, _: &str, _: &Value) -> crate::approval::ApprovalFuture {
            Box::pin(async { false })
        }
        fn can_answer_questions(&self) -> bool {
            true
        }
        fn question(&self, _questions: &Value) -> crate::approval::AnswerFuture {
            let answers = self.0.clone();
            Box::pin(async move { (!answers.is_null()).then_some(answers) })
        }
    }

    fn arguments() -> Value {
        json!({"questions": [
            {"question": "Which database?", "header": "DB", "multiSelect": false,
             "options": [{"label": "SQLite", "description": "file"}, {"label": "Postgres", "description": "server"}]},
            {"question": "Which targets?", "header": "Targets", "multiSelect": true,
             "options": [{"label": "Linux", "description": ""}, {"label": "Windows", "description": ""}]}
        ]})
    }

    #[tokio::test]
    async fn answers_come_back_as_text_for_the_model() {
        let tool = AskUser::new(Arc::new(Scripted(json!({
            "Which database?": "Postgres",
            "Which targets?": ["Linux", "Windows"]
        }))));
        let text = tool.call(ASK_TOOL, arguments()).await;
        assert_eq!(
            text,
            Ok("The user answered:\n- Which database? -> Postgres\n- Which targets? -> Linux, Windows\n".to_string())
        );
        let silent = AskUser::new(Arc::new(Scripted(Value::Null)));
        let text = silent.call(ASK_TOOL, arguments()).await.unwrap_or_default();
        assert!(text.starts_with("The user did not answer."), "{text}");
    }

    #[tokio::test]
    async fn malformed_questions_are_refused_before_asking() {
        let tool = AskUser::new(Arc::new(Scripted(json!({}))));
        for bad in [
            json!({}),
            json!({"questions": []}),
            json!({"questions": [{"question": "Q?", "options": [{"label": "only one"}]}]}),
            json!({"questions": [{"question": "Q?", "options": [{"label": "a"}, {"label": ""}]}]}),
        ] {
            let result = tool.call(ASK_TOOL, bad.clone()).await;
            assert!(
                result
                    .as_ref()
                    .is_err_and(|e| e.starts_with("invalid_arguments")),
                "{bad} -> {result:?}"
            );
        }
    }

    #[test]
    fn typed_answers_map_numbers_to_labels() {
        use crate::approval::pick;
        let labels = ["SQLite", "Postgres", "MySQL"];
        assert_eq!(pick("2", &labels, false), json!("Postgres"));
        assert_eq!(pick("1, 3", &labels, true), json!(["SQLite", "MySQL"]));
        assert_eq!(pick("1,3", &labels, false), json!("1,3"));
        assert_eq!(
            pick("DuckDB please", &labels, false),
            json!("DuckDB please")
        );
        assert_eq!(pick("9", &labels, false), json!("9"));
    }
}
