//! `write`: create a file, or replace one the session has read.
//!
//! Claude Code's Write tool. A new file is written at once. An existing file
//! is replaced only when this session read it (or wrote it) and it has not
//! changed since, so a whole-file rewrite cannot erase work the model has
//! not seen: a user's edit made meanwhile, or a file it guessed the content
//! of. The read ledger keeps each file's size and modification time.
//!
//! A write that would drop most of a file is refused once: a 30B model with
//! a working fix sent only the changed top of the file, which deleted the
//! other 78 lines, and did not see it in the diff (2026-12-23).

use std::collections::HashMap;
use std::collections::HashSet;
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
    /// Files whose next write may drop most of them: the model was asked.
    asked: Mutex<HashSet<PathBuf>>,
}

/// Files shorter than this are often rewritten whole.
const LONG: usize = 40;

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

    /// Asks once when `content` has less than half the lines `path` has.
    fn shrinks(&self, path: &Path, content: &str) -> Option<ToolFailure> {
        let mut asked = self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if asked.remove(path) {
            return None;
        }
        let old = std::fs::read(path).ok()?;
        let old = String::from_utf8_lossy(&old).lines().count();
        let new = content.lines().count();
        if old < LONG || new * 2 >= old {
            return None;
        }
        asked.insert(path.to_path_buf());
        Some(ToolFailure::invalid(
            format!(
                "nothing was written: the file has {old} lines and this content only {new}, so the rest would be deleted"
            ),
            "`write` replaces the whole file. To change a part, use `edit`. If the file should really be this short, send the same call again.",
        ))
    }
}

/// Whether the file already holds exactly this. Told that the file was
/// "written", a model that wanted other bytes on disk sent the same ones five
/// times (26 December 2026).
pub fn holds(request: &WriteRequest) -> bool {
    std::fs::metadata(&request.path)
        .is_ok_and(|meta| meta.is_file() && meta.len() == request.content.len() as u64)
        && std::fs::read(&request.path).is_ok_and(|old| old == request.content.as_bytes())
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
    if !created && let Some(question) = ledger.shrinks(&request.path, &request.content) {
        return Err(question);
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
        assert!(!holds(&request(&path, "hello")));
        assert_eq!(write(&request(&path, "hello"), &ledger), Ok((true, 5)));
        assert!(holds(&request(&path, "hello")) && !holds(&request(&path, "hallo")));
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
    fn dropping_most_of_a_file_is_asked_about_once() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let ledger = ReadLedger::default();
        let path = temp.path().join("long.py");
        let long = "line\n".repeat(88);
        assert!(write(&request(&path, &long), &ledger).is_ok());
        let refused = write(&request(&path, "top\n"), &ledger).err();
        let message = refused.map(|f| f.message).unwrap_or_default();
        assert!(message.contains("88 lines"), "{message}");
        assert_eq!(std::fs::read_to_string(&path).ok(), Some(long.clone()));
        // It was meant.
        assert_eq!(write(&request(&path, "top\n"), &ledger), Ok((false, 4)));
        // A rewrite that is a bit shorter is ordinary.
        assert!(write(&request(&path, &long), &ledger).is_ok());
        assert!(write(&request(&path, &"line\n".repeat(50)), &ledger).is_ok());
    }

    #[test]
    fn a_directory_is_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let refused = write(&request(temp.path(), "x"), &ReadLedger::default());
        assert!(refused.is_err());
    }
}
