//! The tool loop, as a [`TurnProvider`].

use std::sync::Arc;
use std::time::Instant;

use ram_core::ContextChange;
use ram_core::CoreError;
use ram_core::DurableAck;
use ram_core::ProviderFuture;
use ram_core::TokenUsage;
use ram_core::ToolStatus;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnMessage;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use ram_core::TurnRole;
use ram_core::TurnToolCall;
use ram_core::cleared_stub;
use ram_sandbox::CancelToken;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::ToolResult;
use ram_tools::scheduler;
use ram_tools::scheduler::ScheduleOptions;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::guard::RepeatGuard;
use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ModelClient;
use crate::model::ModelRequest;
use crate::model::ModelToolCall;
use crate::model::StreamTarget;
use crate::profile::Profile;

/// A model client, a profile and a dispatcher, run as one turn provider.
#[derive(Clone)]
pub struct AgentLoop {
    client: Arc<dyn ModelClient>,
    dispatcher: Arc<ToolDispatcher>,
    profile: Profile,
    schedule: ScheduleOptions,
}

impl std::fmt::Debug for AgentLoop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentLoop")
            .field("client", &self.client.name())
            .field("model", &self.client.model())
            .field("profile", &self.profile.kind)
            .finish_non_exhaustive()
    }
}

impl AgentLoop {
    pub fn new(
        client: Arc<dyn ModelClient>,
        dispatcher: Arc<ToolDispatcher>,
        profile: Profile,
    ) -> Self {
        Self {
            client,
            dispatcher,
            profile,
            schedule: ScheduleOptions::default(),
        }
    }

    pub fn with_schedule(mut self, schedule: ScheduleOptions) -> Self {
        self.schedule = schedule;
        self
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The messages a turn starts from: the profile prompt, the history and
    /// the new prompt. Later system notices become user-visible notes,
    /// because many local chat templates accept one system message only.
    pub fn initial_messages(&self, history: &[TurnMessage], prompt: &str) -> Vec<ChatMessage> {
        let mut messages = Vec::with_capacity(history.len() + 2);
        messages.push(ChatMessage::system(self.profile.system_prompt.clone()));
        for message in history {
            messages.push(match message.role {
                TurnRole::User => ChatMessage::user(message.text.clone()),
                TurnRole::Assistant => ChatMessage::assistant(
                    message.text.clone(),
                    message
                        .tool_calls
                        .iter()
                        .map(|call| ModelToolCall {
                            id: call.id.clone(),
                            name: call.name.clone(),
                            arguments: call.arguments.clone(),
                        })
                        .collect(),
                ),
                TurnRole::Tool => ChatMessage::tool(
                    message.tool_call_id.clone().unwrap_or_default(),
                    message.text.clone(),
                ),
                TurnRole::System => {
                    ChatMessage::user(format!("[ramharness notice] {}", message.text))
                }
            });
        }
        messages.push(ChatMessage::user(prompt.to_string()));
        close_open_calls(messages)
    }

    async fn run(
        self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> Result<TurnOutcome, CoreError> {
        let started = Instant::now();
        let mut messages = self.initial_messages(&request.history, &request.prompt);
        let mut total = TokenUsage::default();
        let mut last_text = String::new();
        let mut repeats = RepeatGuard::default();

        for step in 1..=self.profile.max_steps {
            let item_id = format!("msg-{step}");
            let reply = self
                .client
                .complete(
                    ModelRequest {
                        messages: messages.clone(),
                        tools: self.profile.tools.clone(),
                    },
                    StreamTarget {
                        events: events.clone(),
                        item_id: item_id.clone(),
                    },
                    cancel.clone(),
                )
                .await?;
            total.add(reply.usage);
            emit(
                &events,
                &cancel,
                TurnEvent::ModelCall {
                    step,
                    usage: reply.usage,
                    cached_input_tokens: reply.cached_input_tokens,
                    text: reply.text.clone(),
                    tool_calls: reply
                        .tool_calls
                        .iter()
                        .map(|call| TurnToolCall {
                            id: call.id.clone(),
                            name: call.name.clone(),
                            arguments: call.arguments.clone(),
                        })
                        .collect(),
                },
            )
            .await?;
            if !reply.text.is_empty() {
                emit(
                    &events,
                    &cancel,
                    TurnEvent::ItemCompleted {
                        item_id,
                        text: reply.text.clone(),
                    },
                )
                .await?;
                last_text = reply.text.clone();
            }
            messages.push(ChatMessage::assistant(
                reply.text.clone(),
                reply.tool_calls.clone(),
            ));
            if reply.tool_calls.is_empty() {
                return Ok(TurnOutcome {
                    message: reply.text,
                    usage: total,
                });
            }

            let meter = self.profile.meter.then(|| {
                format!(
                    "\n[meter] step {step}/{} | context {} tokens ({} cached) | output so far {} tokens | {}s elapsed",
                    self.profile.max_steps,
                    reply.usage.input_tokens,
                    reply.cached_input_tokens,
                    total.output_tokens,
                    started.elapsed().as_secs()
                )
            });
            let results = self
                .run_tools(
                    &reply.tool_calls,
                    meter.as_deref(),
                    &mut repeats,
                    &events,
                    &cancel,
                )
                .await?;
            for (call_id, output) in results {
                messages.push(ChatMessage::tool(call_id, output));
            }
            if let Some((tool, count)) = repeats.stopped() {
                return Ok(TurnOutcome {
                    message: format!(
                        "Stopped: the model sent the same failing `{tool}` call {count} times without any call succeeding. The last error is in the tool output above; rephrase the task or try a stronger model."
                    ),
                    usage: total,
                });
            }
            self.maybe_clear_tool_outputs(
                &mut messages,
                reply.usage.input_tokens,
                &events,
                &cancel,
            )
            .await?;
        }

        let message = if last_text.is_empty() {
            format!(
                "Stopped after {} model calls without a final answer (profile step budget).",
                self.profile.max_steps
            )
        } else {
            last_text
        };
        Ok(TurnOutcome {
            message,
            usage: total,
        })
    }

    /// Tool-output clearing: once a call's input passes the profile's share of
    /// the window, tool outputs older than the most recent steps become a
    /// short stub. The change is logged first, so replay sees the same thing.
    async fn maybe_clear_tool_outputs(
        &self,
        messages: &mut [ChatMessage],
        input_tokens: u64,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<(), CoreError> {
        let Some(share) = self.profile.clear_tool_outputs_at else {
            return Ok(());
        };
        // The new tool results are not in `input_tokens` yet; estimate them.
        let pending: u64 = messages
            .iter()
            .rev()
            .take_while(|message| message.role == ChatRole::Tool)
            .map(|message| message.content.len() as u64 / 4)
            .sum();
        let threshold = (self.profile.context_window as f64 * share) as u64;
        if input_tokens + pending <= threshold {
            return Ok(());
        }
        let ids = clearable_tool_outputs(messages, self.profile.keep_recent_steps);
        if ids.is_empty() {
            return Ok(());
        }
        emit(
            events,
            cancel,
            TurnEvent::ContextReduced(ContextChange::ToolOutputsCleared {
                call_ids: ids.clone(),
                input_tokens: input_tokens + pending,
                window_tokens: self.profile.context_window,
            }),
        )
        .await?;
        for message in messages.iter_mut() {
            if message.role == ChatRole::Tool
                && message
                    .tool_call_id
                    .as_ref()
                    .is_some_and(|id| ids.contains(id))
            {
                message.content = cleared_stub(message.content.len());
            }
        }
        Ok(())
    }

    /// Prepares every call, records the runnable ones durably, runs them with
    /// the conflict-aware scheduler and returns `(call_id, model text)` in
    /// call order.
    async fn run_tools(
        &self,
        calls: &[ModelToolCall],
        meter: Option<&str>,
        repeats: &mut RepeatGuard,
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Vec<(String, String)>, CoreError> {
        let mut outputs: Vec<Option<(ToolStatus, String)>> = vec![None; calls.len()];
        let mut plans = Vec::new();
        let mut plan_slots = Vec::new();

        for (index, call) in calls.iter().enumerate() {
            let arguments: Value = match serde_json::from_str(&call.arguments) {
                Ok(value) => value,
                Err(err) => {
                    let text = format!(
                        "invalid_arguments: the arguments are not valid JSON ({err}).\nRemedy: send one JSON object that matches the tool's schema."
                    );
                    outputs[index] = Some((ToolStatus::Failed, text));
                    continue;
                }
            };
            if !self.profile.allows(&call.name) {
                let known: Vec<&str> = self
                    .profile
                    .tools
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect();
                let text = format!(
                    "unknown_tool: `{}` is not available in this session.\nRemedy: use one of: {}.",
                    call.name,
                    known.join(", ")
                );
                outputs[index] = Some((ToolStatus::Failed, text));
                continue;
            }
            match self.dispatcher.prepare(&ToolCall::new(
                call.id.clone(),
                call.name.clone(),
                arguments.clone(),
            )) {
                Ok(plan) => {
                    let (durable, written) = DurableAck::new();
                    emit(
                        events,
                        cancel,
                        TurnEvent::ToolStarted {
                            call_id: call.id.clone(),
                            tool: call.name.clone(),
                            arguments,
                            durable,
                        },
                    )
                    .await?;
                    // The pre-spawn barrier: nothing runs until the actor has
                    // synced `tool.started`.
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        acked = written => acked.map_err(|_| {
                            CoreError::Provider("the session stopped before the tool call was logged".to_string())
                        })?,
                    }
                    plans.push(plan);
                    plan_slots.push(index);
                }
                Err(failure) => {
                    let status = if failure.code == ToolErrorCode::Denied {
                        ToolStatus::Denied
                    } else {
                        ToolStatus::Failed
                    };
                    outputs[index] = Some((status, failure.render()));
                }
            }
        }

        if !plans.is_empty() {
            let sandbox_cancel = CancelToken::new();
            let watcher = {
                let token = sandbox_cancel.clone();
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    cancel.cancelled().await;
                    token.cancel();
                })
            };
            let dispatcher = self.dispatcher.clone();
            let options = self.schedule;
            let outcome = tokio::task::spawn_blocking(move || {
                scheduler::run(dispatcher.as_ref(), plans, options, &sandbox_cancel)
            })
            .await
            .map_err(|err| CoreError::Provider(format!("tool batch panicked: {err}")))?;
            watcher.abort();

            for (slot, result) in plan_slots.into_iter().zip(outcome.results) {
                outputs[slot] = Some((status_of(&result), result.output));
            }
        }

        // Results are logged in call order, after the batch, with the meter
        // on the last one: the log then holds exactly what the model reads.
        let count = calls.len();
        let mut results = Vec::with_capacity(count);
        for (index, (call, output)) in calls.iter().zip(outputs).enumerate() {
            let (status, mut text) = output.unwrap_or((ToolStatus::Failed, String::new()));
            if let Some(note) =
                repeats.observe(&call.name, &call.arguments, status != ToolStatus::Completed)
            {
                text.push_str(&note);
            }
            if index + 1 == count
                && let Some(meter) = meter
            {
                text.push_str(meter);
            }
            finish(events, cancel, call, status, &text).await?;
            results.push((call.id.clone(), text));
        }
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        Ok(results)
    }
}

impl TurnProvider for AgentLoop {
    fn name(&self) -> &str {
        self.client.name()
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let this = self.clone();
        Box::pin(async move { this.run(request, events, cancel).await })
    }
}

/// Every assistant tool call must be answered before the next user or
/// assistant message, or providers reject the request. A call whose result
/// never reached the log (a crash, a cancel) gets a placeholder result.
pub fn close_open_calls(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    let mut open: Vec<String> = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::Tool => {
                let id = message.tool_call_id.clone().unwrap_or_default();
                if let Some(position) = open.iter().position(|call| *call == id) {
                    open.remove(position);
                    out.push(message);
                }
                // A result with no matching call is dropped.
            }
            _ => {
                for id in open.drain(..) {
                    out.push(ChatMessage::tool(
                        id,
                        "[no result: the turn ended before this call finished]",
                    ));
                }
                if message.role == ChatRole::Assistant {
                    open.extend(message.tool_calls.iter().map(|call| call.id.clone()));
                }
                out.push(message);
            }
        }
    }
    for id in open {
        out.push(ChatMessage::tool(
            id,
            "[no result: the turn ended before this call finished]",
        ));
    }
    out
}

/// Tool results worth clearing: older than the last `keep_recent` assistant
/// steps that made calls, longer than a stub, and not cleared already.
pub fn clearable_tool_outputs(messages: &[ChatMessage], keep_recent: usize) -> Vec<String> {
    let step_starts: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            message.role == ChatRole::Assistant && !message.tool_calls.is_empty()
        })
        .map(|(index, _)| index)
        .collect();
    if step_starts.len() <= keep_recent {
        return Vec::new();
    }
    let boundary = step_starts[step_starts.len() - keep_recent];
    let stub = cleared_stub(0);
    let prefix = &stub[..stub.find('(').unwrap_or(stub.len())];
    messages[..boundary]
        .iter()
        .filter(|message| {
            message.role == ChatRole::Tool
                && message.content.len() > 300
                && !message.content.starts_with(prefix)
        })
        .filter_map(|message| message.tool_call_id.clone())
        .collect()
}

fn status_of(result: &ToolResult) -> ToolStatus {
    if result.ok {
        return ToolStatus::Completed;
    }
    match result.failure.as_ref().map(|failure| failure.code) {
        Some(ToolErrorCode::Denied) => ToolStatus::Denied,
        _ => ToolStatus::Failed,
    }
}

async fn finish(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    call: &ModelToolCall,
    status: ToolStatus,
    output: &str,
) -> Result<(), CoreError> {
    emit(
        events,
        cancel,
        TurnEvent::ToolFinished {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            status,
            output: output.to_string(),
        },
    )
    .await
}

async fn emit(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), CoreError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        sent = events.send(event) => sent.map_err(|_| CoreError::Provider("turn event channel closed".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn call(id: &str) -> ModelToolCall {
        ModelToolCall {
            id: id.to_string(),
            name: "read".to_string(),
            arguments: "{}".to_string(),
        }
    }

    #[test]
    fn unanswered_calls_get_a_placeholder_and_stray_results_are_dropped() {
        let messages = vec![
            ChatMessage::user("go"),
            ChatMessage::assistant("", vec![call("a"), call("b")]),
            ChatMessage::tool("a", "ok"),
            ChatMessage::tool("zzz", "stray"),
            ChatMessage::user("next"),
        ];
        let closed = close_open_calls(messages);
        let shape: Vec<(String, Option<String>)> = closed
            .iter()
            .map(|m| (m.role.as_str().to_string(), m.tool_call_id.clone()))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("user".to_string(), None),
                ("assistant".to_string(), None),
                ("tool".to_string(), Some("a".to_string())),
                ("tool".to_string(), Some("b".to_string())),
                ("user".to_string(), None),
            ]
        );
        assert!(closed[3].content.starts_with("[no result"));
    }

    #[test]
    fn only_long_outputs_older_than_the_recent_steps_are_cleared() {
        let long = "x".repeat(1000);
        let mut messages = vec![ChatMessage::user("go")];
        for step in 0..5 {
            let id = format!("c{step}");
            messages.push(ChatMessage::assistant("", vec![call(&id)]));
            messages.push(ChatMessage::tool(id, long.clone()));
        }
        messages.push(ChatMessage::tool("short", "ok"));
        let ids = clearable_tool_outputs(&messages, 3);
        assert_eq!(ids, vec!["c0".to_string(), "c1".to_string()]);

        for message in messages.iter_mut() {
            if message.tool_call_id.as_deref() == Some("c0") {
                message.content = cleared_stub(message.content.len());
            }
        }
        assert_eq!(clearable_tool_outputs(&messages, 3), vec!["c1".to_string()]);
    }
}
