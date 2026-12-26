//! Whole outputs, kept on disk when only their start and end are shown.
//!
//! A command that printed too much used to be run again with a filter, which
//! for a test suite means minutes. The model reads the part it needs from the
//! file instead, with `read`, `grep` or a command. Each workspace has its own
//! folder, so a session reads no other project's outputs; sandboxed commands
//! may read it and not write it.

use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// Outputs older than this are deleted.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The most of one output that is kept: what `grep` still searches.
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// The folder one workspace's outputs are kept in.
#[derive(Debug)]
pub struct KeptOutputs {
    dir: PathBuf,
    next: AtomicU32,
}

impl KeptOutputs {
    /// Keeps outputs of `workspace` under `root`, and deletes old ones there.
    pub fn new(root: &Path, workspace: &Path) -> Self {
        delete_old(root);
        let dir = root.join(folder_of(workspace));
        Self {
            // Compared with resolved paths, so it is one itself.
            dir: crate::path::canonicalize_best_effort(&dir),
            next: AtomicU32::new(0),
        }
    }

    /// The folder, made if it is not there; `None` when it cannot be made.
    pub fn folder(&self) -> Option<&Path> {
        std::fs::create_dir_all(&self.dir).ok()?;
        Some(&self.dir)
    }

    /// Whether `path` is one of the kept outputs. One with `..` in it never
    /// is: where a part does not exist, it cannot be resolved for certain.
    pub fn holds(&self, path: &Path) -> bool {
        !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
            && crate::path::canonicalize_best_effort(path).starts_with(&self.dir)
    }

    /// Writes `text` to a new file; `None` when it cannot be written, and the
    /// output is then only cut.
    pub fn keep(&self, text: &str) -> Option<PathBuf> {
        let mut end = text.len().min(MAX_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let path = self.new_path("")?;
        std::fs::write(&path, &text[..end]).ok()?;
        Some(path)
    }

    /// A path for a new file here, which ends in `name` and `.txt`: only
    /// those are deleted when they are old.
    pub fn new_path(&self, name: &str) -> Option<PathBuf> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let dash = if name.is_empty() { "" } else { "-" };
        Some(self.dir.join(format!(
            "{:x}-{}{dash}{name}.txt",
            now.as_millis(),
            self.next.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

/// A short, stable folder name for a workspace (FNV-1a of its path).
fn folder_of(workspace: &Path) -> String {
    let hash = workspace
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// Files only: another session's sandbox may hold a folder that is empty yet,
/// and none of its commands would start without it.
fn delete_old(root: &Path) {
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    for folder in entries(root) {
        for file in entries(&folder.path()) {
            let path = file.path();
            let old = file
                .metadata()
                .and_then(|data| data.modified())
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > KEEP);
            if old && path.extension().is_some_and(|ext| ext == "txt") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn an_output_is_kept_whole_and_apart_from_other_workspaces() {
        let root = tempfile::tempdir().expect("root");
        let one = KeptOutputs::new(root.path(), Path::new("/one"));
        let two = KeptOutputs::new(root.path(), Path::new("/two"));
        let path = one.keep("all of it").expect("kept");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "all of it");
        assert!(one.holds(&path));
        assert!(!two.holds(&path));
        assert!(!one.holds(&path.join("../../../elsewhere.txt")));
        // A session that starts later leaves the folders of others alone.
        let waiting = KeptOutputs::new(root.path(), Path::new("/three"));
        let folder = waiting.folder().expect("folder").to_path_buf();
        KeptOutputs::new(root.path(), Path::new("/four"));
        assert!(folder.is_dir());
        assert!(!one.holds(&path.with_file_name("missing/../../elsewhere.txt")));
    }

    #[test]
    fn old_outputs_are_deleted() {
        let root = tempfile::tempdir().expect("root");
        let kept = KeptOutputs::new(root.path(), Path::new("/one"));
        let (old, new) = (
            kept.keep("old").expect("old"),
            kept.keep("new").expect("new"),
        );
        let file = std::fs::File::options()
            .write(true)
            .open(&old)
            .expect("open");
        file.set_modified(SystemTime::now() - KEEP - Duration::from_secs(60))
            .expect("age");
        drop(file);
        delete_old(root.path());
        assert!(!old.exists());
        assert!(new.exists());
    }
}
