//! Approvals: when the permission policy answers "ask", the loop asks an
//! [`Approver`]. Without one, the call is denied with a remedy the model can
//! act on, so a non-interactive run never hangs.

use std::future::Future;
use std::io::BufRead;
use std::io::Write;
use std::pin::Pin;
use std::sync::Mutex;

/// The approver's answer, later.
pub type ApprovalFuture = Pin<Box<dyn Future<Output = bool> + Send>>;

/// The user's answers to `ask_user` questions, later: an object from each
/// question's text to the chosen label (or labels, or free text); `None`
/// when nobody answered.
pub type AnswerFuture = Pin<Box<dyn Future<Output = Option<serde_json::Value>> + Send>>;

/// Decides whether a call the policy marked "ask" may run.
pub trait Approver: Send + Sync {
    /// `summary` describes the call; `reason` is why the policy asks;
    /// `arguments` are the call's own, null when no tool call is behind it.
    fn ask(
        &self,
        tool: &str,
        summary: &str,
        reason: &str,
        arguments: &serde_json::Value,
    ) -> ApprovalFuture;

    /// Whether someone can answer [`Approver::question`]; the `ask_user`
    /// tool is offered only then.
    fn can_answer_questions(&self) -> bool {
        false
    }

    /// Puts the model's questions (the `ask_user` arguments' `questions`)
    /// to the user.
    fn question(&self, _questions: &serde_json::Value) -> AnswerFuture {
        Box::pin(async { None })
    }
}

/// Asks on the terminal: the question on stderr, the answer from stdin.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerminalApprover;

/// One question at a time, even when a batch asks for several calls.
static TERMINAL: Mutex<()> = Mutex::new(());

impl Approver for TerminalApprover {
    fn ask(
        &self,
        tool: &str,
        summary: &str,
        reason: &str,
        _arguments: &serde_json::Value,
    ) -> ApprovalFuture {
        let question = format!("\nramharness: allow `{tool}`? {summary}\n  ({reason}) [y/N] ");
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let _turn = TERMINAL
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut stderr = std::io::stderr();
                let _ = stderr.write_all(question.as_bytes());
                let _ = stderr.flush();
                let mut answer = String::new();
                if std::io::stdin().lock().read_line(&mut answer).is_err() {
                    return false;
                }
                matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
            })
            .await
            .unwrap_or(false)
        })
    }

    fn can_answer_questions(&self) -> bool {
        true
    }

    fn question(&self, questions: &serde_json::Value) -> AnswerFuture {
        let questions = questions.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let _turn = TERMINAL
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut answers = serde_json::Map::new();
                for question in questions.as_array().into_iter().flatten() {
                    let text = question
                        .get("question")
                        .and_then(serde_json::Value::as_str)?;
                    let multi = question
                        .get("multiSelect")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let labels: Vec<&str> = question
                        .get("options")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|option| option.get("label")?.as_str())
                        .collect();
                    let mut prompt = format!("\nramharness asks: {text}\n");
                    for (index, label) in labels.iter().enumerate() {
                        prompt.push_str(&format!("  {}. {label}\n", index + 1));
                    }
                    prompt.push_str(if multi {
                        "Numbers separated by commas, or your own answer: "
                    } else {
                        "A number, or your own answer: "
                    });
                    let mut stderr = std::io::stderr();
                    let _ = stderr.write_all(prompt.as_bytes());
                    let _ = stderr.flush();
                    let mut line = String::new();
                    std::io::stdin().lock().read_line(&mut line).ok()?;
                    answers.insert(text.to_string(), pick(line.trim(), &labels, multi));
                }
                Some(serde_json::Value::Object(answers))
            })
            .await
            .ok()
            .flatten()
        })
    }
}

/// Reads a typed answer: option numbers become their labels; anything
/// else is the user's own answer.
pub fn pick(typed: &str, labels: &[&str], multi: bool) -> serde_json::Value {
    let chosen: Option<Vec<&str>> = typed
        .split(',')
        .map(|part| {
            let index: usize = part.trim().parse().ok()?;
            labels.get(index.checked_sub(1)?).copied()
        })
        .collect();
    match chosen {
        Some(chosen) if !chosen.is_empty() && (multi || chosen.len() == 1) => {
            if multi {
                serde_json::json!(chosen)
            } else {
                serde_json::json!(chosen[0])
            }
        }
        _ => serde_json::json!(typed),
    }
}

/// Answers every question the same way; for tests and scripted runs.
#[derive(Debug, Clone, Copy)]
pub struct FixedApprover(pub bool);

impl Approver for FixedApprover {
    fn ask(&self, _: &str, _: &str, _: &str, _: &serde_json::Value) -> ApprovalFuture {
        let answer = self.0;
        Box::pin(async move { answer })
    }
}
