//! The last session `run` used in each workspace, for `run --continue`.
//!
//! The session index does not know workspaces, so `run` keeps a small map in
//! `<root>/recent-sessions.json`: workspace path to session id, newest last,
//! at most [`MAX_ENTRIES`]. It is a convenience: a missing or unreadable file
//! only means there is nothing to continue.

use std::path::Path;
use std::path::PathBuf;

const FILE: &str = "recent-sessions.json";
const MAX_ENTRIES: usize = 200;

/// A workspace as a stable key: canonical when it exists.
fn key(workspace: &Path) -> String {
    std::fs::canonicalize(workspace)
        .unwrap_or_else(|_| workspace.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn load(root: &Path) -> Vec<(String, String)> {
    std::fs::read(root.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The last session `run` used in `workspace`.
pub fn last(root: &Path, workspace: &Path) -> Option<String> {
    let key = key(workspace);
    load(root)
        .into_iter()
        .rev()
        .find(|(path, _)| *path == key)
        .map(|(_, session)| session)
}

/// Records `session_id` as the last session of `workspace`. Written to a
/// temporary file and renamed, so a reader never sees half a file.
pub fn record(root: &Path, workspace: &Path, session_id: &str) -> std::io::Result<()> {
    let key = key(workspace);
    let mut entries = load(root);
    entries.retain(|(path, _)| *path != key);
    entries.push((key, session_id.to_string()));
    let excess = entries.len().saturating_sub(MAX_ENTRIES);
    entries.drain(..excess);
    std::fs::create_dir_all(root)?;
    let temp: PathBuf = root.join(format!("{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&temp, serde_json::to_vec(&entries)?)?;
    std::fs::rename(&temp, root.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_session_is_kept_per_workspace() {
        let root = tempfile::tempdir().expect("root");
        let one = tempfile::tempdir().expect("one");
        let two = tempfile::tempdir().expect("two");
        assert_eq!(last(root.path(), one.path()), None);
        record(root.path(), one.path(), "a").expect("record");
        record(root.path(), two.path(), "b").expect("record");
        record(root.path(), one.path(), "c").expect("record");
        assert_eq!(last(root.path(), one.path()).as_deref(), Some("c"));
        assert_eq!(last(root.path(), two.path()).as_deref(), Some("b"));
        assert_eq!(load(root.path()).len(), 2);
    }
}
