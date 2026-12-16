//! The tool loop, as a [`TurnProvider`].

use std::sync::Arc;
use std::time::Instant;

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
use ram_sandbox::CancelToken;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::ToolResult;
use ram_tools::scheduler;
use ram_tools::scheduler::ScheduleOptions;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::model::ChatMessage;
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
                TurnRole::Assistant => ChatMessage::assistant(message.text.clone(), Vec::new()),
                TurnRole::System => {
                    ChatMessage::user(format!("[ramharness notice] {}", message.text))
                }
            });
        }
        messages.push(ChatMessage::user(prompt.to_string()));
        messages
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
                    tool_calls: u32::try_from(reply.tool_calls.len()).unwrap_or(u32::MAX),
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

            let results = self.run_tools(&reply.tool_calls, &events, &cancel).await?;
            let count = results.len();
            for (index, (call_id, mut output)) in results.into_iter().enumerate() {
                if self.profile.meter && index + 1 == count {
                    output.push_str(&format!(
                        "\n[meter] step {step}/{} | context {} tokens ({} cached) | output so far {} tokens | {}s elapsed",
                        self.profile.max_steps,
                        reply.usage.input_tokens,
                        reply.cached_input_tokens,
                        total.output_tokens,
                        started.elapsed().as_secs()
                    ));
                }
                messages.push(ChatMessage::tool(call_id, output));
            }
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

    /// Prepares every call, records the runnable ones durably, runs them with
    /// the conflict-aware scheduler and returns `(call_id, model text)` in
    /// call order.
    async fn run_tools(
        &self,
        calls: &[ModelToolCall],
        events: &TurnEventSender,
        cancel: &CancellationToken,
    ) -> Result<Vec<(String, String)>, CoreError> {
        let mut outputs: Vec<Option<String>> = vec![None; calls.len()];
        let mut plans = Vec::new();
        let mut plan_slots = Vec::new();

        for (index, call) in calls.iter().enumerate() {
            let arguments: Value = match serde_json::from_str(&call.arguments) {
                Ok(value) => value,
                Err(err) => {
                    let text = format!(
                        "invalid_arguments: the arguments are not valid JSON ({err}).\nRemedy: send one JSON object that matches the tool's schema."
                    );
                    finish(events, cancel, call, ToolStatus::Failed, &text).await?;
                    outputs[index] = Some(text);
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
                finish(events, cancel, call, ToolStatus::Failed, &text).await?;
                outputs[index] = Some(text);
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
                    let text = failure.render();
                    finish(events, cancel, call, status, &text).await?;
                    outputs[index] = Some(text);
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
                let status = status_of(&result);
                finish(events, cancel, &calls[slot], status, &result.output).await?;
                outputs[slot] = Some(result.output);
            }
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
        }

        Ok(calls
            .iter()
            .zip(outputs)
            .map(|(call, output)| (call.id.clone(), output.unwrap_or_default()))
            .collect())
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
