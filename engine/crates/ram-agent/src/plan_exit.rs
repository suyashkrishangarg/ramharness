//! `exit_plan_mode`: Claude Code's ExitPlanMode. In plan mode the model
//! hands its finished plan to the user; when the user approves, plan mode
//! ends and the same turn carries the plan out.
//!
//! The tool is offered only while the session is in plan mode and someone
//! can approve (a terminal or a `serve` client). Approval switches the
//! session's [`ModeSwitch`]; the loop sees the change before its next model
//! call, gives the editing tools back and logs the mode note, so a replay
//! reads what the model read.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use crate::approval::Approver;
use crate::external::ExternalCallFuture;
use crate::external::ExternalSchemasFuture;
use crate::external::ExternalTools;
use crate::mode::ModeSwitch;
use crate::model::ToolSchema;

/// The tool name.
pub const EXIT_PLAN_TOOL: &str = "exit_plan_mode";

/// How long the user has to decide.
pub const DECISION_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The longest plan shown in the approval prompt.
const MAX_SHOWN: usize = 4000;

/// Asks the user to approve a plan, and ends plan mode when they do.
pub struct ExitPlan {
    switch: Arc<ModeSwitch>,
    approver: Arc<dyn Approver>,
}

impl ExitPlan {
    pub fn new(switch: Arc<ModeSwitch>, approver: Arc<dyn Approver>) -> Self {
        Self { switch, approver }
    }
}

/// The schema, after Claude Code's ExitPlanMode.
pub fn schema() -> ToolSchema {
    ToolSchema {
        name: EXIT_PLAN_TOOL.to_string(),
        description: "Call this when your plan is finished and you are ready to carry it out. \
                      The user reads the plan and approves or rejects it. On approval plan mode \
                      ends and you carry the plan out at once; on rejection you stay in plan \
                      mode. Use it only for plans of work that changes things, not for research."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "plan": {
                    "type": "string",
                    "description": "The whole plan, in Markdown: goal, files and changes, order, how to check."
                }
            },
            "required": ["plan"],
            "additionalProperties": false
        }),
    }
}

/// What the approval prompt shows: the plan, cut at a character boundary.
fn shown(plan: &str) -> String {
    match plan.char_indices().nth(MAX_SHOWN) {
        Some((at, _)) => format!("{}\n[… plan cut for the prompt]", &plan[..at]),
        None => plan.to_string(),
    }
}

impl ExternalTools for ExitPlan {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        let offered = self.switch.mode().plan;
        Box::pin(async move { if offered { vec![schema()] } else { Vec::new() } })
    }

    fn handles(&self, name: &str) -> bool {
        name == EXIT_PLAN_TOOL
    }

    fn timeout(&self, _name: &str) -> Duration {
        DECISION_TIMEOUT + Duration::from_secs(5)
    }

    /// The approval is the check; the tool changes no file.
    fn policy_class(&self, _name: &str) -> Option<ram_tools::ToolClass> {
        None
    }

    fn call(&self, _name: &str, arguments: Value) -> ExternalCallFuture {
        let plan = arguments
            .get("plan")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if plan.is_empty() {
            return Box::pin(async {
                Err("invalid_arguments: `plan` is empty.\nRemedy: pass the whole plan.".to_string())
            });
        }
        let mode = self.switch.mode();
        if !mode.plan {
            return Box::pin(async {
                Ok("Plan mode is already off; carry the work out.".to_string())
            });
        }
        let decision = self.approver.ask(
            EXIT_PLAN_TOOL,
            &shown(&plan),
            "the agent finished planning and asks to carry out this plan",
            &Value::Null,
        );
        let switch = self.switch.clone();
        Box::pin(async move {
            if !decision.await {
                return Ok(
                    "The user did not approve the plan. Stay in plan mode: change \
                           nothing, and ask what to change or refine the plan."
                        .to_string(),
                );
            }
            let mut next = mode;
            next.plan = false;
            switch.set(next)?;
            Ok(
                "The user approved the plan. Plan mode is off: carry the plan out now, step \
                by step; edits and commands are allowed, subject to the permissions."
                    .to_string(),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_plan_is_cut_for_the_prompt_on_a_char_boundary() {
        let plan = "é".repeat(MAX_SHOWN + 10);
        let text = shown(&plan);
        assert!(text.ends_with("[… plan cut for the prompt]"));
        assert_eq!(text.chars().filter(|c| *c == 'é').count(), MAX_SHOWN);
        assert_eq!(shown("short"), "short");
    }
}
