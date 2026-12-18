//! Runs a session's scheduled prompts (`cron_create`, ADR 0040).
//!
//! Each session in `serve` has a timer that asks its [`Schedules`] once a
//! second for due jobs and submits each as a turn. The turn's events go to
//! the session's attached clients, as `session/prompt` events do. The timer
//! ends with the session: it holds the handle weakly.

use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;

use ram_agent::schedule::Schedules;
use ram_core::SessionHandle;
use ram_events::kinds;
use serde_json::Value;
use serde_json::json;

use crate::hub::BroadcastHub;

/// How often the timer looks for due jobs.
pub const TICK: Duration = Duration::from_secs(1);

/// Starts the timer of one session.
pub fn start(
    session_id: String,
    handle: Weak<SessionHandle>,
    schedules: Arc<Schedules>,
    hub: Arc<BroadcastHub>,
) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let Some(handle) = handle.upgrade() else {
                return;
            };
            for prompt in schedules.take_due_now() {
                let mut stream = handle.subscribe_from_current();
                let Ok(turn_id) = handle.submit(prompt).await else {
                    return;
                };
                let (hub, session_id) = (hub.clone(), session_id.clone());
                tokio::spawn(async move {
                    while let Ok(event) = stream.next().await {
                        if event.payload.get("turn_id").and_then(Value::as_str)
                            != Some(turn_id.as_str())
                        {
                            continue;
                        }
                        hub.broadcast(
                            &session_id,
                            "event",
                            json!({
                                "session_id": session_id,
                                "event": crate::server::event_json(&event),
                            }),
                        );
                        if matches!(
                            event.kind.as_str(),
                            kinds::TURN_COMPLETED
                                | kinds::TURN_FAILED
                                | kinds::TURN_CANCELLED
                                | kinds::TURN_INTERRUPTED
                        ) {
                            break;
                        }
                    }
                });
            }
        }
    });
}
