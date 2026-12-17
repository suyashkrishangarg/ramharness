//! `write`: create a file, or replace one the session has read.
//!
//! Claude Code's Write tool. A new file is written at once. An existing file
//! is replaced only when this session read it (or wrote it) and it has not
//! changed since, so a whole-file rewrite cannot erase work the model has
//! not seen: a user's edit made meanwhile, or a file it guessed the content
//! of. The read ledger keeps each file's size and modification time.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use crate::error::ToolFailure;
use crate::text::write_atomic;

/// A normalized write request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRequest {
    pub path: PathBuf,
    pub content: String,
}

/// What a file looked like when the session last saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// The files this session has seen, as it saw them.
#[derive(Debug, Default)]
pub struct ReadLedger {
    seen: Mutex<HashMap<PathBuf, Stamp>>,
}

impl ReadLedger {
    /// Notes that the session saw `path` as it is now.
    pub fn record(&self, path: &Path) {
        if let Some(stamp) = Stamp::of(path) {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(path.to_path_buf(), stamp);
        }
    }

    /// Why `path` may not be replaced, if it may not.
    pub(crate) fn refuse(&self, path: &Path) -> Option<ToolFailure> {
        let now = Stamp::of(path)?;
        let seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
            .copied();
        match seen {
            None => Some(ToolFailure::invalid(
                "the file exists and was not read in this session",
                "Read the file first, then write it; for a small change use `edit`.",
            )),
            Some(seen) if seen != now => Some(ToolFailure::invalid(
                "the file changed since it was last read",
                "Read it again and base the new content on what is there now.",
            )),
            Some(_) => None,
        }
    }
}

/// Writes the file; returns whether it was created and the bytes written.
pub fn write(request: &WriteRequest, ledger: &ReadLedger) -> Result<(bool, usize), ToolFailure> {
    if request.path.is_dir() {
        return Err(ToolFailure::invalid(
            "the path is a directory",
            "Pass the path of a file.",
        ));
    }
    let created = !request.path.exists();
    if !created && let Some(refusal) = ledger.refuse(&request.path) {
        return Err(refusal);
    }
    if let Some(parent) = request.path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            ToolFailure::invalid(
                format!("cannot create the folder: {err}"),
                "Check the path.",
            )
        })?;
    }
    let bytes = request.content.as_bytes();
    write_atomic(&request.path, bytes)?;
    ledger.record(&request.path);
    Ok((created, bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &Path, content: &str) -> WriteRequest {
        WriteRequest {
            path: path.to_path_buf(),
            content: content.to_string(),
        }
    }

    #[test]
    fn a_new_file_is_written_and_an_unread_one_is_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let ledger = ReadLedger::default();
        let path = temp.path().join("sub/new.txt");
        assert_eq!(write(&request(&path, "hello"), &ledger), Ok((true, 5)));
        assert_eq!(
            std::fs::read_to_string(&path).ok().as_deref(),
            Some("hello")
        );
        // Written by this session: it may write again.
        assert_eq!(write(&request(&path, "again"), &ledger), Ok((false, 5)));

        let other = temp.path().join("other.txt");
        std::fs::write(&other, "user text").unwrap_or_else(|err| panic!("{err}"));
        let refused = write(&request(&other, "x"), &ledger)
            .err()
            .map(|f| f.message);
        assert_eq!(
            refused.as_deref(),
            Some("the file exists and was not read in this session")
        );
        ledger.record(&other);
        assert_eq!(write(&request(&other, "replaced"), &ledger), Ok((false, 8)));
    }

    #[test]
    fn a_file_changed_after_reading_is_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let ledger = ReadLedger::default();
        let path = temp.path().join("f.txt");
        std::fs::write(&path, "one").unwrap_or_else(|err| panic!("{err}"));
        ledger.record(&path);
        std::fs::write(&path, "changed by the user").unwrap_or_else(|err| panic!("{err}"));
        let refused = write(&request(&path, "x"), &ledger)
            .err()
            .map(|f| f.message);
        assert_eq!(
            refused.as_deref(),
            Some("the file changed since it was last read")
        );
        assert_eq!(
            std::fs::read_to_string(&path).ok().as_deref(),
            Some("changed by the user")
        );
    }

    #[test]
    fn a_directory_is_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let refused = write(&request(temp.path(), "x"), &ReadLedger::default());
        assert!(refused.is_err());
    }
}
