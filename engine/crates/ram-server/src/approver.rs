//! Approvals answered by connected clients: the request goes out as an
//! `approval/request` notification to the session's subscribers, and a
//! client answers with the `approval/resolve` method. Unanswered requests
//! time out after [`ram_policy::DEFAULT_APPROVAL_TIMEOUT`] and count as
//! denied.
//!
//! `ask_user` questions travel the same way: an `ask/question` notification
//! `{session_id, question_id, questions, timeout_secs}`, answered with
//! `approval/resolve` `{approval_id: question_id, decision: "approve",
//! arguments: {"answers": {"<question>": "<label>" | ["<label>", ...]}}}`.
//! A denial or the timeout means no answer.

use std::sync::Arc;
use std::time::Duration;

use ram_agent::Approver;
use ram_agent::approval::ApprovalFuture;
use ram_policy::ApprovalOutcome;
use ram_policy::ApprovalRegistry;
use ram_policy::ApprovalRequest;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use crate::hub::BroadcastHub;

/// Asks the clients attached to one session.
pub struct ClientApprover {
    pub approvals: Arc<ApprovalRegistry>,
    pub broadcaster: Arc<BroadcastHub>,
    pub session_id: String,
}

/// How long clients have to answer. `RAMHARNESS_APPROVAL_TIMEOUT_SECS` changes it for clients
/// that show a request until the user answers, such as the desktop app.
fn approval_timeout() -> Duration {
    timeout_from(
        std::env::var("RAMHARNESS_APPROVAL_TIMEOUT_SECS")
            .ok()
            .as_deref(),
    )
}

fn timeout_from(value: Option<&str>) -> Duration {
    value
        .and_then(|text| text.trim().parse().ok())
        .filter(|secs| (1..=MAX_TIMEOUT_SECS).contains(secs))
        .map_or(ram_policy::DEFAULT_APPROVAL_TIMEOUT, Duration::from_secs)
}

const MAX_TIMEOUT_SECS: u64 = 7 * 24 * 60 * 60;

/// A request clients can see. Dropping it unanswered (the turn was cancelled, or time ran out)
/// wakes the waiting thread and tells clients to take it down.
struct Pending {
    approvals: Arc<ApprovalRegistry>,
    broadcaster: Arc<BroadcastHub>,
    session_id: String,
    id: ram_policy::ApprovalId,
    answered: bool,
}

impl Pending {
    async fn outcome(mut self) -> Option<ApprovalOutcome> {
        let approvals = self.approvals.clone();
        let id = self.id;
        let outcome = tokio::task::spawn_blocking(move || approvals.wait(id))
            .await
            .ok()?
            .ok()?;
        self.answered = outcome.client().is_some();
        Some(outcome)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if self.answered {
            return;
        }
        let _ = self.approvals.cancel(self.id);
        self.broadcaster.broadcast(
            &self.session_id,
            "approval/resolved",
            json!({ "session_id": self.session_id, "approval_id": self.id.get(), "approved": false }),
        );
    }
}

impl ClientApprover {
    /// Registers `request` and tells the session's clients about it.
    fn show(&self, method: &str, request: ApprovalRequest, mut params: Value) -> Option<Pending> {
        let id = request.id;
        params["session_id"] = json!(self.session_id);
        params["timeout_secs"] = json!(request.timeout.as_secs());
        self.approvals.register(request).ok()?;
        self.broadcaster.broadcast(&self.session_id, method, params);
        Some(Pending {
            approvals: self.approvals.clone(),
            broadcaster: self.broadcaster.clone(),
            session_id: self.session_id.clone(),
            id,
            answered: false,
        })
    }
}

impl Approver for ClientApprover {
    fn ask(&self, tool: &str, summary: &str, reason: &str, arguments: &Value) -> ApprovalFuture {
        let request = ApprovalRequest::new(
            Uuid::new_v4().to_string(),
            tool,
            format!("{summary} ({reason})"),
            arguments.clone(),
            approval_timeout(),
        );
        let params = json!({
            "approval_id": request.id.get(),
            "tool": request.tool,
            "summary": request.summary,
            "arguments": request.arguments,
        });
        let pending = self.show("approval/request", request, params);
        Box::pin(async move {
            match pending {
                Some(pending) => pending
                    .outcome()
                    .await
                    .is_some_and(|outcome| outcome.is_approved()),
                None => false,
            }
        })
    }

    fn can_answer_questions(&self) -> bool {
        true
    }

    fn question(&self, questions: &Value) -> ram_agent::approval::AnswerFuture {
        let summary = questions
            .get(0)
            .and_then(|first| first.get("question"))
            .and_then(Value::as_str)
            .unwrap_or("a question")
            .to_string();
        let request = ApprovalRequest::new(
            Uuid::new_v4().to_string(),
            ram_agent::ask::ASK_TOOL,
            summary,
            json!({ "questions": questions }),
            ram_agent::ask::ANSWER_TIMEOUT,
        );
        let params = json!({ "question_id": request.id.get(), "questions": questions });
        let pending = self.show("ask/question", request, params);
        Box::pin(async move {
            match pending?.outcome().await? {
                ApprovalOutcome::Approved {
                    arguments,
                    edited: true,
                    ..
                } => Some(arguments.get("answers").cloned().unwrap_or(arguments)),
                _ => None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ram_policy::ApprovalDecision;
    use ram_policy::ApprovalId;

    fn approver() -> ClientApprover {
        ClientApprover {
            approvals: Arc::new(ApprovalRegistry::new()),
            broadcaster: Arc::new(BroadcastHub::new()),
            session_id: "s1".to_string(),
        }
    }

    /// Answers the first pending request once it appears.
    fn answer(approvals: Arc<ApprovalRegistry>, decision: ApprovalDecision) {
        std::thread::spawn(move || {
            for _ in 0..200 {
                if let Ok(pending) = approvals.pending()
                    && let Some(request) = pending.first()
                {
                    let id: ApprovalId = request.id;
                    let _ = approvals.resolve(id, "test", decision);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_answer_decides_the_call() {
        let approver = approver();
        answer(approver.approvals.clone(), ApprovalDecision::approve());
        assert!(
            approver
                .ask("pwsh", "run tests", "commands need approval", &Value::Null)
                .await
        );

        let approver = approver_with_denial();
        assert!(
            !approver
                .ask("pwsh", "rm", "commands need approval", &Value::Null)
                .await
        );
    }

    fn approver_with_denial() -> ClientApprover {
        let approver = approver();
        answer(approver.approvals.clone(), ApprovalDecision::deny("no"));
        approver
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_answers_a_question_through_approval_resolve() {
        let approver = approver();
        let questions = json!([{"question": "Which DB?", "header": "DB", "multiSelect": false,
            "options": [{"label": "SQLite", "description": ""}, {"label": "Postgres", "description": ""}]}]);
        answer(
            approver.approvals.clone(),
            ApprovalDecision::Approve {
                arguments: Some(json!({"answers": {"Which DB?": "Postgres"}})),
            },
        );
        assert_eq!(
            approver.question(&questions).await,
            Some(json!({"Which DB?": "Postgres"}))
        );
        // A denial is no answer.
        answer(
            approver.approvals.clone(),
            ApprovalDecision::Deny { reason: None },
        );
        assert_eq!(approver.question(&questions).await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancelled_turn_takes_its_request_down() {
        let approver = approver();
        let asked = approver.ask(
            "pwsh",
            "run tests",
            "commands need approval",
            &json!({ "command": "run tests" }),
        );
        assert_eq!(approver.approvals.pending().unwrap().len(), 1);
        drop(asked);
        assert_eq!(approver.approvals.pending().unwrap().len(), 0);
    }

    #[test]
    fn the_time_to_answer_comes_from_the_client_and_stays_bounded() {
        let default = ram_policy::DEFAULT_APPROVAL_TIMEOUT;
        assert_eq!(timeout_from(None), default);
        assert_eq!(timeout_from(Some("86400")), Duration::from_secs(86_400));
        for bad in ["0", "-1", "soon", "99999999999"] {
            assert_eq!(timeout_from(Some(bad)), default);
        }
    }
}
