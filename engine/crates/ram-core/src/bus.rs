//! Event fan-out with log-backed resync.
//!
//! The actor publishes every event to a Tokio broadcast channel and to a
//! bounded in-memory history. Subscribers read through [`EventStream`], which
//! tracks the next expected sequence number. When the broadcast reports a lag,
//! the stream replays the missing range from the history instead of dropping
//! events; if the range has aged out of the ring, it fails loudly with
//! [`CoreError::HistoryUnavailable`] rather than pretending the transcript is
//! complete. Durable replay is always available from the session log.

use crate::error::CoreError;
use ram_events::EventEnvelope;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::broadcast;

/// Broadcast capacity used when a caller does not choose one.
pub const DEFAULT_BROADCAST_CAPACITY: usize = 256;

/// History capacity used when a caller does not choose one.
pub const DEFAULT_HISTORY_CAPACITY: usize = 4096;

/// Fan-out point for one session.
#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<Arc<EventEnvelope>>,
    history: Arc<Mutex<History>>,
}

struct History {
    capacity: usize,
    events: VecDeque<Arc<EventEnvelope>>,
}

impl EventBus {
    /// Creates a bus with explicit broadcast and history capacities.
    pub fn new(broadcast_capacity: usize, history_capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(broadcast_capacity.max(1));
        Self {
            sender,
            history: Arc::new(Mutex::new(History {
                capacity: history_capacity.max(1),
                events: VecDeque::new(),
            })),
        }
    }

    /// Publishes one committed event. History is updated before the broadcast,
    /// so a subscriber that observes a lag can always resync from it.
    pub fn publish(&self, event: Arc<EventEnvelope>) {
        {
            let mut history = self
                .history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            history.events.push_back(event.clone());
            while history.events.len() > history.capacity {
                history.events.pop_front();
            }
        }
        let _ = self.sender.send(event);
    }

    /// Subscribes from the beginning of the retained history.
    pub fn subscribe(&self) -> EventStream {
        self.subscribe_from(0)
    }

    /// Subscribes starting at `seq`; earlier events are not delivered.
    pub fn subscribe_from(&self, seq: u64) -> EventStream {
        EventStream::new(self.clone(), self.sender.subscribe(), seq)
    }

    /// Sequence number the next published event will carry.
    pub fn next_seq(&self) -> u64 {
        let history = self
            .history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        history
            .events
            .back()
            .map(|event| event.seq.saturating_add(1))
            .unwrap_or(0)
    }

    /// Events with `seq >= seq`, oldest first.
    pub fn events_since(&self, seq: u64) -> Result<Vec<Arc<EventEnvelope>>, CoreError> {
        let history = self
            .history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(oldest) = history.events.front()
            && oldest.seq > seq
        {
            return Err(CoreError::HistoryUnavailable(seq));
        }
        Ok(history
            .events
            .iter()
            .filter(|event| event.seq >= seq)
            .cloned()
            .collect())
    }
}

/// Ordered event stream that never silently skips a sequence number.
pub struct EventStream {
    bus: EventBus,
    receiver: broadcast::Receiver<Arc<EventEnvelope>>,
    next_seq: u64,
    pending: VecDeque<Arc<EventEnvelope>>,
}

impl EventStream {
    fn new(
        bus: EventBus,
        receiver: broadcast::Receiver<Arc<EventEnvelope>>,
        next_seq: u64,
    ) -> Self {
        Self {
            bus,
            receiver,
            next_seq,
            pending: VecDeque::new(),
        }
    }

    /// Next event in sequence order, resyncing from history after a lag.
    pub async fn next(&mut self) -> Result<Arc<EventEnvelope>, CoreError> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                if event.seq < self.next_seq {
                    continue;
                }
                self.next_seq = event.seq.saturating_add(1);
                return Ok(event);
            }

            match self.receiver.recv().await {
                Ok(event) => {
                    if event.seq < self.next_seq {
                        continue;
                    }
                    if event.seq > self.next_seq {
                        // A subscriber that started after the first events, or
                        // a broadcast gap: fill from history before yielding.
                        self.fill_gap()?;
                        continue;
                    }
                    self.next_seq = event.seq.saturating_add(1);
                    return Ok(event);
                }
                Err(broadcast::error::RecvError::Lagged(_)) => self.fill_gap()?,
                Err(broadcast::error::RecvError::Closed) => {
                    return Err(CoreError::SessionClosed("event stream closed".to_string()));
                }
            }
        }
    }

    fn fill_gap(&mut self) -> Result<(), CoreError> {
        let events = self.bus.events_since(self.next_seq)?;
        self.pending.extend(events);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ram_events::EventEnvelope;
    use serde_json::json;

    fn event(seq: u64) -> Arc<EventEnvelope> {
        Arc::new(EventEnvelope::new(seq, "test.event", json!({ "seq": seq })))
    }

    #[test]
    fn history_is_bounded_and_reports_evicted_ranges() {
        let bus = EventBus::new(4, 2);
        bus.publish(event(0));
        bus.publish(event(1));
        bus.publish(event(2));

        assert!(matches!(
            bus.events_since(0),
            Err(CoreError::HistoryUnavailable(0))
        ));
        let tail = bus.events_since(1).expect("retained range");
        assert_eq!(
            tail.iter().map(|event| event.seq).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[tokio::test]
    async fn a_lagged_stream_resyncs_without_losing_events() {
        let bus = EventBus::new(2, 64);
        let mut stream = bus.subscribe();
        for seq in 0..10 {
            bus.publish(event(seq));
        }

        let mut seen = Vec::new();
        while seen.len() < 10 {
            let event = stream.next().await.expect("stream event");
            seen.push(event.seq);
        }
        assert_eq!(seen, (0..10).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_stream_started_late_fills_the_leading_gap() {
        let bus = EventBus::new(8, 64);
        bus.publish(event(0));
        bus.publish(event(1));
        let mut stream = bus.subscribe();
        bus.publish(event(2));

        let first = stream.next().await.expect("first");
        let second = stream.next().await.expect("second");
        let third = stream.next().await.expect("third");
        assert_eq!(vec![first.seq, second.seq, third.seq], vec![0, 1, 2]);
    }
}
