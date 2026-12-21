//! Model routing (H1): fallback chains and the escalation cascade.
//!
//! - [`FallbackClient`] tries its models in order. A model that fails (rate
//!   limit, server error, network) is skipped for a cool-down, so later calls
//!   go straight to the next one instead of waiting on it again.
//! - [`Escalation`] is auto-routing by cascade: a turn starts on the fast
//!   model and moves to the strong one for the rest of the turn when it shows
//!   trouble (failed tool calls, many steps). Cheap work stays cheap; hard
//!   work gets the stronger model.
//!
//! Every reply carries the `provider:model` that served it, logged in
//! `model.call`.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use ram_core::CoreError;
use tokio_util::sync::CancellationToken;

use crate::compact;
use crate::model::ModelClient;
use crate::model::ModelFuture;
use crate::model::ModelRequest;
use crate::model::StreamTarget;

/// How long a failed model is skipped before it is tried again.
pub const DEFAULT_COOLDOWN: Duration = Duration::from_secs(60);

/// `provider:model`, the label routing records for a client.
pub fn label(client: &dyn ModelClient) -> String {
    format!("{}:{}", client.name(), client.model())
}

/// Tries models in order; see the module docs.
pub struct FallbackClient {
    clients: Vec<Arc<dyn ModelClient>>,
    cooldown: Duration,
    /// When each client may be tried again after a failure.
    resting_until: Arc<Mutex<Vec<Option<Instant>>>>,
}

impl FallbackClient {
    /// `clients[0]` is the primary. Panics on an empty list.
    pub fn new(clients: Vec<Arc<dyn ModelClient>>) -> Self {
        assert!(!clients.is_empty(), "a fallback chain needs a model");
        let resting_until = Arc::new(Mutex::new(vec![None; clients.len()]));
        Self {
            clients,
            cooldown: DEFAULT_COOLDOWN,
            resting_until,
        }
    }

    pub fn with_cooldown(mut self, cooldown: Duration) -> Self {
        self.cooldown = cooldown;
        self
    }

    /// Indexes to try now: rested models in order, then resting ones, so a
    /// call is never refused only because every model failed recently.
    fn order(&self) -> Vec<usize> {
        let now = Instant::now();
        let resting = self
            .resting_until
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
        let (ready, waiting): (Vec<usize>, Vec<usize>) = (0..self.clients.len())
            .partition(|index| resting[*index].is_none_or(|until| until <= now));
        ready.into_iter().chain(waiting).collect()
    }
}

impl ModelClient for FallbackClient {
    fn name(&self) -> &str {
        self.clients[0].name()
    }

    fn model(&self) -> &str {
        self.clients[0].model()
    }

    fn complete(
        &self,
        request: ModelRequest,
        stream: StreamTarget,
        cancel: CancellationToken,
    ) -> ModelFuture {
        let order = self.order();
        let clients: Vec<(usize, Arc<dyn ModelClient>)> = order
            .into_iter()
            .map(|index| (index, self.clients[index].clone()))
            .collect();
        // The future must be 'static: it updates the shared cool-downs.
        let this = SharedMarks {
            resting_until: self.resting_until.clone(),
            cooldown: self.cooldown,
        };
        Box::pin(async move {
            let mut errors = Vec::new();
            for (attempt, (index, client)) in clients.iter().enumerate() {
                // A fresh item id per attempt, so a client never sees text
                // from a failed attempt merged into the answer.
                let target = StreamTarget {
                    events: stream.events.clone(),
                    item_id: if attempt == 0 {
                        stream.item_id.clone()
                    } else {
                        format!("{}-{}", stream.item_id, attempt)
                    },
                };
                match client
                    .complete(request.clone(), target, cancel.clone())
                    .await
                {
                    Ok(mut reply) => {
                        this.mark(*index, false);
                        reply.model = Some(label(client.as_ref()));
                        return Ok(reply);
                    }
                    Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                    // An overflow is the loop's to handle (compaction), and
                    // the next model would likely overflow too.
                    Err(CoreError::Provider(error)) if compact::is_context_overflow(&error) => {
                        return Err(CoreError::Provider(error));
                    }
                    Err(error) => {
                        this.mark(*index, true);
                        if attempt + 1 < clients.len() {
                            eprintln!(
                                "ramharness: {} failed; falling back to {}",
                                label(client.as_ref()),
                                label(clients[attempt + 1].1.as_ref())
                            );
                        }
                        errors.push(format!("{}: {error}", label(client.as_ref())));
                    }
                }
            }
            Err(CoreError::Provider(format!(
                "every model failed: {}",
                errors.join("; ")
            )))
        })
    }
}

/// The part of a [`FallbackClient`] its call futures update.
struct SharedMarks {
    resting_until: Arc<Mutex<Vec<Option<Instant>>>>,
    cooldown: Duration,
}

impl SharedMarks {
    fn mark(&self, index: usize, failed: bool) {
        let mut resting = self
            .resting_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        resting[index] = failed.then(|| Instant::now() + self.cooldown);
    }
}

/// When a turn moves to the stronger model.
#[derive(Clone)]
pub struct Escalation {
    pub client: Arc<dyn ModelClient>,
    /// Failed tool calls in the turn (errors, denials, malformed calls).
    pub after_failures: u32,
    /// Steps in the turn.
    pub after_steps: u32,
}

impl Escalation {
    /// Escalates after 3 failed calls or 12 steps.
    pub fn new(client: Arc<dyn ModelClient>) -> Self {
        Self {
            client,
            after_failures: 3,
            after_steps: 12,
        }
    }

    /// Why the turn should escalate now, if it should.
    pub fn reason(&self, failures: u32, step: u32) -> Option<String> {
        if failures >= self.after_failures {
            Some(format!("{failures} failed tool calls"))
        } else if step > self.after_steps {
            Some(format!("more than {} steps", self.after_steps))
        } else {
            None
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::model::ModelReply;
    use std::sync::atomic::AtomicU32;
    use std::sync::atomic::Ordering;

    /// Fails with `error` until `fail_first` calls have been made.
    struct Fake {
        name: &'static str,
        fail_first: u32,
        error: &'static str,
        calls: AtomicU32,
    }

    impl Fake {
        fn new(name: &'static str, fail_first: u32, error: &'static str) -> Arc<Self> {
            Arc::new(Self {
                name,
                fail_first,
                error,
                calls: AtomicU32::new(0),
            })
        }
    }

    impl ModelClient for Fake {
        fn name(&self) -> &str {
            self.name
        }
        fn model(&self) -> &str {
            "m"
        }
        fn complete(
            &self,
            _request: ModelRequest,
            _stream: StreamTarget,
            _cancel: CancellationToken,
        ) -> ModelFuture {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let result = if call < self.fail_first {
                Err(CoreError::Provider(self.error.to_string()))
            } else {
                Ok(ModelReply {
                    text: self.name.to_string(),
                    ..ModelReply::default()
                })
            };
            Box::pin(async move { result })
        }
    }

    async fn ask(client: &FallbackClient) -> Result<ModelReply, CoreError> {
        let (events, _drain) = tokio::sync::mpsc::channel(8);
        client
            .complete(
                ModelRequest {
                    messages: Vec::new(),
                    tools: Vec::new(),
                    sampling: Default::default(),
                },
                StreamTarget {
                    events,
                    item_id: "msg-1".to_string(),
                },
                CancellationToken::new(),
            )
            .await
    }

    #[tokio::test]
    async fn a_failed_primary_falls_back_and_rests() {
        let primary = Fake::new("a", 1, "HTTP 429");
        let backup = Fake::new("b", 0, "");
        let client = FallbackClient::new(vec![primary.clone(), backup.clone()]);
        let reply = ask(&client).await.expect("fallback answers");
        assert_eq!(reply.text, "b");
        assert_eq!(reply.model.as_deref(), Some("b:m"));
        // The primary rests: the next call goes straight to the backup.
        let reply = ask(&client).await.expect("backup answers");
        assert_eq!(reply.text, "b");
        assert_eq!(primary.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_rested_primary_is_tried_again() {
        let primary = Fake::new("a", 1, "HTTP 503");
        let backup = Fake::new("b", 0, "");
        let client =
            FallbackClient::new(vec![primary.clone(), backup]).with_cooldown(Duration::ZERO);
        assert_eq!(ask(&client).await.expect("first").text, "b");
        assert_eq!(ask(&client).await.expect("second").text, "a");
    }

    #[tokio::test]
    async fn overflow_is_not_a_fallback_reason() {
        let primary = Fake::new("a", 1, "maximum context length exceeded");
        let backup = Fake::new("b", 0, "");
        let client = FallbackClient::new(vec![primary, backup.clone()]);
        assert!(ask(&client).await.is_err());
        assert_eq!(backup.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn every_failure_is_reported_together() {
        let client = FallbackClient::new(vec![
            Fake::new("a", 9, "HTTP 429"),
            Fake::new("b", 9, "HTTP 502"),
        ]);
        let error = ask(&client).await.expect_err("all fail").to_string();
        assert!(
            error.contains("a:m: ") && error.contains("b:m: "),
            "{error}"
        );
    }

    #[test]
    fn escalation_waits_for_trouble() {
        let escalation = Escalation::new(Fake::new("strong", 0, ""));
        assert_eq!(escalation.reason(2, 5), None);
        assert!(escalation.reason(3, 5).is_some());
        assert!(escalation.reason(0, 13).is_some());
    }
}
