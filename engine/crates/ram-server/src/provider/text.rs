//! A model without tools, behind the [`TurnProvider`] seam: the `chat`
//! profile, and tests.

use std::sync::Arc;

use ram_agent::ChatMessage;
use ram_agent::ModelClient;
use ram_agent::ModelRequest;
use ram_agent::model::StreamTarget;
use ram_agent::model_switch::ModelSwitch;
use ram_agent::sampling::SharedSampling;
use ram_core::CoreError;
use ram_core::ProviderFuture;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnMessage;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use ram_core::TurnRole;
use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;

/// Answers each prompt with one model call.
pub struct TextProvider {
    client: Arc<dyn ModelClient>,
    sampling: Arc<SharedSampling>,
    switch: Option<Arc<ModelSwitch>>,
}

impl TextProvider {
    pub fn new(client: Arc<dyn ModelClient>) -> Self {
        Self {
            client,
            sampling: Arc::default(),
            switch: None,
        }
    }

    /// With the settings and the model a client may change between turns.
    pub fn with_controls(
        mut self,
        sampling: Arc<SharedSampling>,
        switch: Option<Arc<ModelSwitch>>,
    ) -> Self {
        self.sampling = sampling;
        self.switch = switch;
        self
    }
}

impl TurnProvider for TextProvider {
    fn name(&self) -> &str {
        self.client.name()
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let client = self
            .switch
            .as_ref()
            .and_then(|switch| switch.client())
            .unwrap_or_else(|| self.client.clone());
        let mut messages: Vec<ChatMessage> = request.history.iter().filter_map(said).collect();
        let mut prompt = ChatMessage::user(request.prompt);
        prompt.images = request.images;
        messages.push(prompt);
        let request = ModelRequest {
            messages,
            tools: Vec::new(),
            sampling: self.sampling.get(),
        };
        Box::pin(async move {
            let item_id = "msg-1".to_string();
            let target = StreamTarget {
                events: events.clone(),
                item_id: item_id.clone(),
            };
            let reply = client.complete(request, target, cancel).await?;
            if reply.text.is_empty() {
                let empty = ProviderError::Empty {
                    provider: client.name().to_string(),
                };
                return Err(CoreError::Provider(empty.to_string()));
            }
            let done = TurnEvent::ItemCompleted {
                item_id,
                text: reply.text.clone(),
            };
            events
                .send(done)
                .await
                .map_err(|_| CoreError::Provider("turn event channel closed".to_string()))?;
            Ok(TurnOutcome {
                message: reply.text,
                usage: reply.usage,
            })
        })
    }
}

/// What was said, without the tool work of a session that had tools.
fn said(message: &TurnMessage) -> Option<ChatMessage> {
    match message.role {
        TurnRole::System => Some(ChatMessage::system(&message.text)),
        TurnRole::User => {
            let mut user = ChatMessage::user(&message.text);
            user.images = message.images.clone();
            Some(user)
        }
        TurnRole::Assistant if !message.text.is_empty() => {
            Some(ChatMessage::assistant(&message.text, Vec::new()))
        }
        TurnRole::Assistant | TurnRole::Tool => None,
    }
}
