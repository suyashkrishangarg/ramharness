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

/// Decides whether a call the policy marked "ask" may run.
pub trait Approver: Send + Sync {
    /// `summary` describes the call; `reason` is why the policy asks.
    fn ask(&self, tool: &str, summary: &str, reason: &str) -> ApprovalFuture;
}

/// Asks on the terminal: the question on stderr, the answer from stdin.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerminalApprover;

/// One question at a time, even when a batch asks for several calls.
static TERMINAL: Mutex<()> = Mutex::new(());

impl Approver for TerminalApprover {
    fn ask(&self, tool: &str, summary: &str, reason: &str) -> ApprovalFuture {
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
}

/// Answers every question the same way; for tests and scripted runs.
#[derive(Debug, Clone, Copy)]
pub struct FixedApprover(pub bool);

impl Approver for FixedApprover {
    fn ask(&self, _tool: &str, _summary: &str, _reason: &str) -> ApprovalFuture {
        let answer = self.0;
        Box::pin(async move { answer })
    }
}
