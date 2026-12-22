//! A user-requested change of a session's model (`session/model`), with
//! `PreModelSwitch` hooks that can refuse it (ADR 0021).
//!
//! The switch is shared by the session's loop and its controller. A change
//! applies from the next turn; `PostModelSwitch` then fires when the new
//! model first answers, as it does for any change of answering model.

use std::sync::Arc;
use std::sync::Mutex;

use serde_json::json;

use crate::hooks::HookEvent;
use crate::hooks::HookPermission;
use crate::hooks::Hooks;
use crate::model::ModelClient;

#[derive(Default)]
struct State {
    /// The client a switch chose; `None` keeps the session's own.
    client: Option<Arc<dyn ModelClient>>,
    /// The model answering now, as `provider:model`.
    current: String,
    /// Whether the chosen model takes images, when its provider says.
    vision: Option<bool>,
    /// The chosen model's context window, when its provider says.
    window: Option<u64>,
    hooks: Option<Arc<Hooks>>,
}

/// One session's model switch.
#[derive(Default)]
pub struct ModelSwitch {
    state: Mutex<State>,
}

impl std::fmt::Debug for ModelSwitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelSwitch")
            .field("current", &self.lock().current)
            .finish_non_exhaustive()
    }
}

impl ModelSwitch {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Called once the loop is built: its starting model and its hooks.
    pub fn attach(&self, current: String, hooks: Option<Arc<Hooks>>) {
        let mut state = self.lock();
        if state.client.is_none() {
            state.current = current;
        }
        state.hooks = hooks;
    }

    /// The client a switch chose, for the next turn.
    pub fn client(&self) -> Option<Arc<dyn ModelClient>> {
        self.lock().client.clone()
    }

    /// Whether the chosen model takes images; `None` when nobody said.
    pub fn vision(&self) -> Option<bool> {
        self.lock().vision
    }

    /// The chosen model's context window; `None` when nobody said.
    pub fn window(&self) -> Option<u64> {
        self.lock().window
    }

    /// What the client knows about the chosen model.
    pub fn describe(&self, vision: Option<bool>, window: Option<u64>) {
        let mut state = self.lock();
        state.vision = vision;
        state.window = window;
    }

    /// The session's model, as `provider:model`.
    pub fn current(&self) -> String {
        self.lock().current.clone()
    }

    /// Asks `PreModelSwitch` hooks, then switches to `client`. `requested`
    /// is what the user asked for; `confirmed` answers a hook's `ask`.
    /// Returns the new model, or why the switch was refused.
    pub async fn switch(
        &self,
        client: Arc<dyn ModelClient>,
        requested: &str,
        confirmed: bool,
    ) -> Result<String, String> {
        let to = crate::route::label(client.as_ref());
        let (from, hooks) = {
            let state = self.lock();
            (state.current.clone(), state.hooks.clone())
        };
        if let Some(hooks) = hooks.filter(|hooks| hooks.has(HookEvent::PreModelSwitch, Some(&to))) {
            let outcome = hooks
                .run(
                    HookEvent::PreModelSwitch,
                    Some(&to),
                    json!({
                        "from_model": from,
                        "to_model": to,
                        "requested_model": requested,
                        "source": "sdk",
                    }),
                )
                .await;
            if let Some(reason) = outcome.blocked {
                return Err(format!(
                    "a PreModelSwitch hook refused the switch: {reason}"
                ));
            }
            if outcome.decision == Some(HookPermission::Ask) && !confirmed {
                return Err(
                    "a PreModelSwitch hook asks for confirmation: repeat the request with \
                     `confirm: true`"
                        .to_string(),
                );
            }
        }
        let mut state = self.lock();
        state.client = Some(client);
        state.current = to.clone();
        Ok(to)
    }
}
