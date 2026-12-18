//! What `FileChanged` and `ConfigChange` hooks watch (ADR 0021).
//!
//! The session notes each watched path's modification time and size when its
//! hooks load, and compares them again before every model step. Checking is
//! a few `stat` calls, so no watcher thread runs. A change seen there runs
//! the event's hooks once.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

/// A path's state: its newest modification time and its size (for a folder,
/// the newest time and the number of entries one level down).
type Stamp = (SystemTime, u64);

/// What a change is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A file a `FileChanged` matcher names.
    File,
    /// A settings file or skills folder; the text is its `source`.
    Config(&'static str),
}

/// One change seen since the last check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: Kind,
    /// The matcher's target: the file as the matcher names it, or the
    /// config source.
    pub key: String,
    pub path: PathBuf,
    /// `change`, `add` or `unlink`.
    pub event: &'static str,
}

#[derive(Debug, Default)]
pub struct Watch {
    paths: Vec<(Kind, String, PathBuf)>,
    seen: Mutex<HashMap<PathBuf, Option<Stamp>>>,
}

impl Watch {
    /// Watches `files` (relative to `workspace`, as the `FileChanged`
    /// matchers name them) and, when `config` is set, the settings files and
    /// skills folders of the workspace and `home`. Notes their state now.
    pub fn new(workspace: &Path, home: Option<&Path>, files: &[String], config: bool) -> Self {
        let mut paths: Vec<(Kind, String, PathBuf)> = files
            .iter()
            .map(|name| (Kind::File, name.clone(), workspace.join(name)))
            .collect();
        if config {
            let mut add = |source: &'static str, path: PathBuf| {
                paths.push((Kind::Config(source), source.to_string(), path));
            };
            for dir in [".ramharness", ".claude"] {
                if let Some(home) = home {
                    add("user_settings", home.join(dir).join("settings.json"));
                    add("user_settings", home.join(dir).join("settings.local.json"));
                    add("skills", home.join(dir).join("skills"));
                }
                add(
                    "project_settings",
                    workspace.join(dir).join("settings.json"),
                );
                add(
                    "local_settings",
                    workspace.join(dir).join("settings.local.json"),
                );
                add("skills", workspace.join(dir).join("skills"));
            }
        }
        let seen = paths
            .iter()
            .map(|(_, _, path)| (path.clone(), stamp(path)))
            .collect();
        Self {
            paths,
            seen: Mutex::new(seen),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The changes since the last check, in the order the paths were given.
    pub fn changes(&self) -> Vec<Change> {
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut changes = Vec::new();
        for (kind, key, path) in &self.paths {
            let now = stamp(path);
            let before = seen.insert(path.clone(), now);
            let event = match (before.flatten(), now) {
                (None, Some(_)) => "add",
                (Some(_), None) => "unlink",
                (Some(old), Some(new)) if old != new => "change",
                _ => continue,
            };
            changes.push(Change {
                kind: *kind,
                key: key.clone(),
                path: path.clone(),
                event,
            });
        }
        changes
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    if !meta.is_dir() {
        return Some((modified, meta.len()));
    }
    // A skills folder: a skill added, removed or edited one level down.
    let mut newest = modified;
    let mut count = 0;
    for entry in std::fs::read_dir(path).ok()?.flatten() {
        count += 1;
        let entry = entry.path();
        for file in [entry.clone(), entry.join("SKILL.md")] {
            if let Ok(time) = std::fs::metadata(&file).and_then(|m| m.modified()) {
                newest = newest.max(time);
            }
        }
    }
    Some((newest, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_seen_once_as_add_change_and_unlink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let watch = Watch::new(dir.path(), None, &[".env".to_string()], true);
        assert!(watch.changes().is_empty());
        let env = dir.path().join(".env");
        std::fs::write(&env, "A=1").expect("write");
        let changes = watch.changes();
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].kind, changes[0].event), (Kind::File, "add"));
        assert!(watch.changes().is_empty(), "a change is reported once");
        std::fs::write(&env, "A=22").expect("write");
        assert_eq!(watch.changes()[0].event, "change");
        std::fs::remove_file(&env).expect("remove");
        assert_eq!(watch.changes()[0].event, "unlink");

        std::fs::create_dir_all(dir.path().join(".ramharness/skills/new")).expect("mkdir");
        let changes = watch.changes();
        assert!(
            changes
                .iter()
                .any(|c| c.kind == Kind::Config("skills") && c.event == "add"),
            "{changes:?}"
        );
        std::fs::create_dir_all(dir.path().join(".claude")).expect("mkdir");
        std::fs::write(dir.path().join(".claude/settings.local.json"), "{}").expect("write");
        let changes = watch.changes();
        assert!(
            changes.iter().any(|c| c.key == "local_settings"),
            "{changes:?}"
        );
    }
}
