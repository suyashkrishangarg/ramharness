//! Project trust.
//!
//! A project is a directory whose configuration can execute code: hooks,
//! plugins, MCP servers and shell aliases. Until the owner trusts it, the
//! engine reads the project but refuses to execute project configuration.
//! Project-sourced rules are ignored while the project is not trusted, so a
//! cloned repository cannot widen its own permissions.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::MutexGuard;

use serde::Deserialize;
use serde::Serialize;

/// Whether the owner has trusted the project's executable configuration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectTrust {
    Trusted,
    Untrusted,
    #[default]
    Unknown,
}

impl ProjectTrust {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_trusted(self) -> bool {
        self == Self::Trusted
    }

    /// Project rules only apply after an explicit trust decision.
    pub fn allows_project_rules(self) -> bool {
        self.is_trusted()
    }

    /// Executable project configuration needs an explicit trust decision.
    /// `Unknown` fails closed just like `Untrusted`.
    pub fn allows_exec(self) -> bool {
        self.is_trusted()
    }
}

/// One recorded trust decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustEntry {
    pub trust: ProjectTrust,
    pub reason: String,
}

/// In-memory trust decisions keyed by canonical project root.
///
/// The daemon owns one store; persistence is a later checkpoint. A missing
/// entry is `Unknown`, which fails closed.
#[derive(Debug, Default)]
pub struct TrustStore {
    entries: Mutex<HashMap<PathBuf, TrustEntry>>,
}

impl TrustStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, project: &Path) -> ProjectTrust {
        self.entry(project)
            .map(|entry| entry.trust)
            .unwrap_or_default()
    }

    pub fn entry(&self, project: &Path) -> Option<TrustEntry> {
        self.lock().get(project).cloned()
    }

    pub fn set(&self, project: impl Into<PathBuf>, trust: ProjectTrust, reason: impl Into<String>) {
        self.lock().insert(
            project.into(),
            TrustEntry {
                trust,
                reason: reason.into(),
            },
        );
    }

    pub fn clear(&self, project: &Path) {
        self.lock().remove(project);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, TrustEntry>> {
        match self.entries.lock() {
            Ok(guard) => guard,
            // A panic while holding the map cannot corrupt the keys or values,
            // and refusing every lookup after one would fail closed forever.
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_entry_is_unknown() {
        let store = TrustStore::new();
        assert_eq!(store.get(Path::new("/work")), ProjectTrust::Unknown);
    }

    #[test]
    fn a_recorded_decision_is_returned_with_its_reason() {
        let store = TrustStore::new();
        store.set("/work", ProjectTrust::Trusted, "owner approved");
        assert_eq!(store.get(Path::new("/work")), ProjectTrust::Trusted);
        let entry = store.entry(Path::new("/work")).expect("entry");
        assert_eq!(entry.reason, "owner approved");
    }

    #[test]
    fn clearing_returns_to_unknown() {
        let store = TrustStore::new();
        store.set("/work", ProjectTrust::Untrusted, "config changed");
        store.clear(Path::new("/work"));
        assert_eq!(store.get(Path::new("/work")), ProjectTrust::Unknown);
    }

    #[test]
    fn unknown_fails_closed_for_exec_and_project_rules() {
        assert!(!ProjectTrust::Unknown.allows_exec());
        assert!(!ProjectTrust::Unknown.allows_project_rules());
        assert!(!ProjectTrust::Untrusted.allows_exec());
        assert!(ProjectTrust::Trusted.allows_exec());
    }
}
