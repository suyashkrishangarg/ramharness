//! Scripted fake provider used by the ram-core integration tests.
//!
//! Every turn consumes the next [`TurnScript`]. Behaviors let a test hold a
//! turn open (`Block`), prove that cancellation drops child tasks
//! (`CancelChild`) or exceed a time budget (`Sleep`). The provider always
//! observes the cancellation token, as the [`TurnProvider`] contract requires.

#![allow(dead_code)]

use ram_core::CoreError;
use ram_core::ProviderFuture;
use ram_core::TokenUsage;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// How a scripted turn behaves before streaming its deltas.
#[derive(Clone)]
pub enum Behavior {
    /// Stream immediately and finish.
    Complete,
    /// Announce the item, then wait for the release signal.
    Block { release: Arc<Notify> },
    /// Spawn a child task and abort it when cancellation arrives.
    CancelChild { dropped: Arc<AtomicBool> },
    /// Sleep, observing cancellation, until the actor's time budget fires.
    Sleep(Duration),
}

/// One scripted turn.
#[derive(Clone)]
pub struct TurnScript {
    pub deltas: Vec<String>,
    pub message: String,
    pub usage: TokenUsage,
    pub behavior: Behavior,
}

impl TurnScript {
    /// A simple one-delta reply.
    pub fn reply(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            deltas: vec![message.clone()],
            message,
            usage: TokenUsage {
                input_tokens: 1,
                output_tokens: 1,
            },
            behavior: Behavior::Complete,
        }
    }

    pub fn with_usage(mut self, input_tokens: u64, output_tokens: u64) -> Self {
        self.usage = TokenUsage {
            input_tokens,
            output_tokens,
        };
        self
    }

    pub fn with_behavior(mut self, behavior: Behavior) -> Self {
        self.behavior = behavior;
        self
    }
}

/// Fake provider with a fixed script and a start signal.
pub struct FakeProvider {
    name: String,
    scripts: Mutex<VecDeque<TurnScript>>,
    started: Arc<Notify>,
    requests: Arc<Mutex<Vec<TurnRequest>>>,
}

impl FakeProvider {
    pub fn new(scripts: Vec<TurnScript>) -> Self {
        Self {
            name: "fake".to_string(),
            scripts: Mutex::new(scripts.into()),
            started: Arc::new(Notify::new()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Fires once per turn after `item.started` reaches the actor.
    pub fn started(&self) -> Arc<Notify> {
        self.started.clone()
    }

    /// Every request the actor handed to this provider, in order.
    pub fn requests(&self) -> Arc<Mutex<Vec<TurnRequest>>> {
        self.requests.clone()
    }
}

impl TurnProvider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        let script = self
            .scripts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        let started = self.started.clone();
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());

        Box::pin(async move {
            let Some(script) = script else {
                return Err(CoreError::Provider(format!(
                    "no script for turn {}",
                    request.turn_id
                )));
            };

            let item_id = format!("item-{}", request.turn_id);
            events
                .send(TurnEvent::ItemStarted {
                    item_id: item_id.clone(),
                    item_type: "message".to_string(),
                })
                .await
                .map_err(|_| CoreError::Cancelled)?;
            started.notify_one();

            match &script.behavior {
                Behavior::Complete => {}
                Behavior::Block { release } => {
                    let release = release.clone();
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        _ = release.notified() => {}
                    }
                }
                Behavior::CancelChild { dropped } => {
                    // Move the guard into the spawned future before it is
                    // polled. If the actor aborts this task before its first
                    // poll, dropping the future still drops the guard and
                    // records the cancellation the test is looking for.
                    struct DropGuard(Arc<AtomicBool>);
                    impl Drop for DropGuard {
                        fn drop(&mut self) {
                            self.0.store(true, Ordering::SeqCst);
                        }
                    }
                    let guard = DropGuard(dropped.clone());
                    let mut child = tokio::spawn(async move {
                        let _guard = guard;
                        std::future::pending::<()>().await;
                    });
                    tokio::select! {
                        _ = cancel.cancelled() => {
                            child.abort();
                            let _ = child.await;
                            return Err(CoreError::Cancelled);
                        }
                        result = &mut child => {
                            let _ = result;
                        }
                    }
                }
                Behavior::Sleep(duration) => {
                    let duration = *duration;
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        _ = tokio::time::sleep(duration) => {}
                    }
                }
            }

            for delta in &script.deltas {
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                events
                    .send(TurnEvent::ItemDelta {
                        item_id: item_id.clone(),
                        delta: delta.clone(),
                    })
                    .await
                    .map_err(|_| CoreError::Cancelled)?;
            }

            events
                .send(TurnEvent::ItemCompleted {
                    item_id,
                    text: script.message.clone(),
                })
                .await
                .map_err(|_| CoreError::Cancelled)?;

            Ok(TurnOutcome {
                message: script.message,
                usage: script.usage,
            })
        })
    }
}
