//! What the last snapshot found: a file whose size and times have not changed
//! since then has the same blob, so a later turn only reads what is new.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use crate::manifest::is_oid;
use crate::walk::Stamp;

/// Names the format; a file with another first line is ignored.
const HEADER: &str = "ramharness known files 1";
/// A file changed this close to the snapshot can change again without its
/// time moving, so it is read again next time.
const SETTLE: Duration = Duration::from_secs(3);

/// Blob ids by path, valid while the file's stamp stays the same.
#[derive(Debug, Default)]
pub(crate) struct Known {
    files: HashMap<String, (Stamp, String)>,
}

/// Kept inside the repository, so it never outlives the objects it names.
fn list(git_dir: &Path) -> PathBuf {
    git_dir.join("known-files")
}

impl Known {
    /// Anything unreadable counts as nothing known.
    pub(crate) fn load(git_dir: &Path) -> Self {
        let text = std::fs::read_to_string(list(git_dir)).unwrap_or_default();
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Self::default();
        }
        let files = lines
            .filter_map(|line| {
                let mut parts = line.splitn(5, ' ');
                let blob = parts.next().filter(|blob| is_oid(blob))?.to_string();
                let stamp = Stamp {
                    size: parts.next()?.parse().ok()?,
                    modified: parts.next()?.parse().ok()?,
                    changed: parts.next()?.parse().ok()?,
                };
                Some((parts.next()?.to_string(), (stamp, blob)))
            })
            .collect();
        Self { files }
    }

    pub(crate) fn blob(&self, path: &str, stamp: &Stamp) -> Option<&str> {
        self.files
            .get(path)
            .filter(|(known, _)| known == stamp)
            .map(|(_, blob)| blob.as_str())
    }

    /// Writes down `files` for the next snapshot. `walked_at` is when the
    /// walk that read their stamps began. A failure only costs time later.
    pub(crate) fn save<'a>(
        git_dir: &Path,
        walked_at: SystemTime,
        files: impl Iterator<Item = (&'a str, Stamp, &'a str)>,
    ) {
        let settled = walked_at
            .checked_sub(SETTLE)
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_nanos());
        let mut text = format!("{HEADER}\n");
        for (path, stamp, blob) in files {
            if stamp.modified == 0 || stamp.modified.max(stamp.changed) >= settled {
                continue;
            }
            let Stamp {
                size,
                modified,
                changed,
            } = stamp;
            text.push_str(&format!("{blob} {size} {modified} {changed} {path}\n"));
        }
        let Ok(mut file) = tempfile::NamedTempFile::new_in(git_dir) else {
            return;
        };
        if std::io::Write::write_all(&mut file, text.as_bytes()).is_ok() {
            let _ = file.persist(list(git_dir));
        }
    }
}
