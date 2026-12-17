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

use ram_agent::Approver;
use ram_agent::approval::ApprovalFuture;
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

impl Approver for ClientApprover {
    fn ask(&self, tool: &str, summary: &str, reason: &str) -> ApprovalFuture {
        let request = ApprovalRequest::with_default_timeout(
            Uuid::new_v4().to_string(),
            tool,
            format!("{summary} ({reason})"),
            Value::Null,
        );
        let id = request.id;
        let registered = self.approvals.register(request.clone()).is_ok();
        if registered {
            self.broadcaster.broadcast(
                &self.session_id,
                "approval/request",
                json!({
                    "session_id": self.session_id,
                    "approval_id": id.get(),
                    "tool": request.tool,
                    "summary": request.summary,
                    "arguments": request.arguments,
                    "timeout_secs": request.timeout.as_secs(),
                }),
            );
        }
        let approvals = self.approvals.clone();
        Box::pin(async move {
            if !registered {
                return false;
            }
            tokio::task::spawn_blocking(move || approvals.wait(id))
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|outcome| outcome.is_approved())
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
        let id = request.id;
        let registered = self.approvals.register(request.clone()).is_ok();
        if registered {
            self.broadcaster.broadcast(
                &self.session_id,
                "ask/question",
                json!({
                    "session_id": self.session_id,
                    "question_id": id.get(),
                    "questions": questions,
                    "timeout_secs": request.timeout.as_secs(),
                }),
            );
        }
        let approvals = self.approvals.clone();
        Box::pin(async move {
            if !registered {
                return None;
            }
            match tokio::task::spawn_blocking(move || approvals.wait(id))
                .await
                .ok()?
                .ok()?
            {
                ram_policy::ApprovalOutcome::Approved {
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
                .ask("pwsh", "run tests", "commands need approval")
                .await
        );

        let approver = approver_with_denial();
        assert!(!approver.ask("pwsh", "rm", "commands need approval").await);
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
}
