//! Session broadcast hub for multi-client event fan-out.
//!
//! When multiple clients attach to the same session (e.g. over TCP, WebSockets,
//! or HTTP Server-Sent Events), they all register with the [`BroadcastHub`].
//! Every event and approval notification for that session is fanned out to
//! all registered client channels concurrently. Dropped client channels
//! are automatically evicted on the next broadcast.

use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;

/// Internal channel sender for one attached client.
type ClientSender = mpsc::UnboundedSender<Value>;

/// Thread-safe broadcast hub mapping session IDs to attached clients.
#[derive(Default)]
pub struct BroadcastHub {
    clients: Mutex<HashMap<String, Vec<(String, ClientSender)>>>,
}

impl BroadcastHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches a client to receive notifications for `session_id`, returning a receiver.
    pub fn attach(&self, session_id: &str, client_id: &str) -> mpsc::UnboundedReceiver<Value> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.register(session_id, client_id, tx);
        rx
    }

    /// Registers an existing unbounded sender for `client_id` on `session_id`.
    pub fn register(&self, session_id: &str, client_id: &str, sender: ClientSender) {
        let mut map = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let list = map.entry(session_id.to_string()).or_default();
        list.retain(|(id, _)| id != client_id);
        list.push((client_id.to_string(), sender));
    }

    /// Detaches a client from `session_id`.
    pub fn detach(&self, session_id: &str, client_id: &str) {
        let mut map = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(list) = map.get_mut(session_id) {
            list.retain(|(id, _)| id != client_id);
        }
    }

    /// Broadcasts a JSON-RPC notification to every client attached to `session_id`.
    /// When `session_id` is empty, broadcasts to all attached clients across all sessions.
    pub fn broadcast(&self, session_id: &str, method: &str, params: Value) {
        self.broadcast_except(session_id, method, params, None);
    }

    /// [`Self::broadcast`], skipping the client `except` (the one a
    /// response or notification already went to directly).
    pub fn broadcast_except(
        &self,
        session_id: &str,
        method: &str,
        params: Value,
        except: Option<&str>,
    ) {
        let notification = json!({
            "jsonrpc": ram_protocol::jsonrpc::JSONRPC_VERSION,
            "method": method,
            "params": params,
        });
        let mut map = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let send = |id: &String, tx: &ClientSender| {
            except == Some(id.as_str()) || tx.send(notification.clone()).is_ok()
        };
        if session_id.is_empty() {
            for list in map.values_mut() {
                list.retain(|(id, tx)| send(id, tx));
            }
        } else if let Some(list) = map.get_mut(session_id) {
            list.retain(|(id, tx)| send(id, tx));
        }
    }

    /// Returns the number of clients currently attached to `session_id`.
    pub fn attached_count(&self, session_id: &str) -> usize {
        let map = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.get(session_id).map_or(0, std::vec::Vec::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broadcast_skips_the_client_that_was_already_sent_it() {
        let hub = BroadcastHub::default();
        let (a_tx, mut a_rx) = mpsc::unbounded_channel();
        let (b_tx, mut b_rx) = mpsc::unbounded_channel();
        hub.register("s", "a", a_tx);
        hub.register("s", "b", b_tx);
        hub.broadcast_except("s", "event", json!({"n": 1}), Some("a"));
        assert!(a_rx.try_recv().is_err(), "a got it directly already");
        assert_eq!(b_rx.try_recv().expect("b")["params"]["n"], 1);
        // Skipped, not dropped: `a` still gets the next broadcast.
        hub.broadcast("s", "event", json!({"n": 2}));
        assert_eq!(a_rx.try_recv().expect("a")["params"]["n"], 2);
    }
}
