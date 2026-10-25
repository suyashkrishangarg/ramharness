//! Live sessions owned by one server process.
//!
//! The registry is the only place a [`ram_core::SessionHandle`] is stored. A
//! handle is shared behind an `Arc` because shutdown takes `&self`; removing an
//! entry and shutting it down is how `session/end` and server shutdown close
//! sessions in a defined order.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use ram_core::SessionHandle;

/// Session id to running handle.
#[derive(Default)]
pub struct Registry {
    sessions: Mutex<BTreeMap<String, Arc<SessionHandle>>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a handle, returning any previous one for the same id.
    pub fn insert(&self, handle: Arc<SessionHandle>) -> Option<Arc<SessionHandle>> {
        let session_id = handle.session_id().to_string();
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, handle)
    }

    pub fn get(&self, session_id: &str) -> Option<Arc<SessionHandle>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session_id)
            .cloned()
    }

    pub fn remove(&self, session_id: &str) -> Option<Arc<SessionHandle>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(session_id)
    }

    pub fn contains(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(session_id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_registry_has_no_sessions() {
        let registry = Registry::new();
        assert!(registry.is_empty());
        assert!(registry.ids().is_empty());
        assert!(registry.get("absent").is_none());
        assert!(registry.remove("absent").is_none());
    }
}
