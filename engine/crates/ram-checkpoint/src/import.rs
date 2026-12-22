//! Many files into the store at once.
//!
//! `hash-object` writes one small file per object and reads one file at a
//! time: the first snapshot of a project with 6,000 files took 12 seconds on
//! Windows, where a virus scanner looks at each. Here several threads read,
//! and one `git fast-import` writes everything into a single pack.

use std::io::BufWriter;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::mpsc::sync_channel;

use crate::error::CheckpointError;
use crate::manifest::is_oid;
use crate::repo::ShadowRepo;
use crate::repo::spawn_error;

/// Reading is mostly waiting, so more threads than this gain little.
const MAX_READERS: usize = 8;

impl ShadowRepo {
    /// Stores each file's bytes and returns the blob ids in the same order.
    /// Each file is held in memory while it is sent.
    pub(crate) fn pack_files(&self, files: &[PathBuf]) -> Result<Vec<String>, CheckpointError> {
        let readers = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .clamp(2, MAX_READERS);
        self.import(files.len(), |input| {
            let next = AtomicUsize::new(0);
            let (send, receive) = sync_channel(readers * 2);
            std::thread::scope(|scope| {
                for _ in 0..readers {
                    let (send, next) = (send.clone(), &next);
                    scope.spawn(move || {
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(path) = files.get(index) else { return };
                            if send.send((index, std::fs::read(path))).is_err() {
                                return;
                            }
                        }
                    });
                }
                drop(send);
                // The receiver goes when this ends, so an error frees the readers.
                for (index, bytes) in receive {
                    let bytes = bytes.map_err(|error| CheckpointError::io(&files[index], error))?;
                    write_blob(input, index + 1, &bytes).map_err(broken)?;
                }
                Ok(())
            })
        })
    }

    /// Writes the manifest and the commit that holds it, and points
    /// `refs/checkpoints/<id>` at the commit, which is returned.
    pub(crate) fn commit_manifest(
        &self,
        manifest: &[u8],
        label: &str,
        seconds: i64,
        id: u64,
        parent: Option<&str>,
    ) -> Result<String, CheckpointError> {
        let mut marks = self.import(2, |input| {
            write_blob(input, 1, manifest)
                .and_then(|()| {
                    let who = Self::signature(seconds);
                    let size = label.len();
                    write!(
                        input,
                        "commit refs/checkpoints/{id}\nmark :2\nauthor {who}\ncommitter {who}\ndata {size}\n{label}\n"
                    )?;
                    if let Some(parent) = parent {
                        writeln!(input, "from {parent}")?;
                    }
                    writeln!(input, "M 100644 :1 manifest\n")
                })
                .map_err(broken)
        })?;
        marks
            .pop()
            .ok_or_else(|| CheckpointError::Corrupt("fast-import made no commit".to_string()))
    }

    /// Runs `git fast-import` over what `write` sends, and returns the ids of
    /// marks 1 to `marks`.
    fn import(
        &self,
        marks: usize,
        write: impl FnOnce(&mut BufWriter<std::process::ChildStdin>) -> Result<(), CheckpointError>,
    ) -> Result<Vec<String>, CheckpointError> {
        let folder = tempfile::tempdir().map_err(|error| CheckpointError::io("<temp>", error))?;
        let list = folder.path().join("marks");
        let mut command = self.command();
        // One pack even for few objects, no search for deltas, light packing.
        command
            .args(["-c", "fastimport.unpackLimit=1"])
            .args(["-c", "core.compression=1"])
            .args(["fast-import", "--quiet", "--done", "--depth=0"])
            .arg(format!("--export-marks={}", list.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(spawn_error)?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CheckpointError::Corrupt("fast-import has no stdin".to_string()))?;
        let mut input = BufWriter::with_capacity(1 << 20, stdin);
        let sent = write(&mut input).and_then(|()| {
            input
                .write_all(b"done\n")
                .and_then(|()| input.flush())
                .map_err(broken)
        });
        // Without `done`, git throws away what a failed write left behind.
        drop(input);
        let output = child
            .wait_with_output()
            .map_err(|error| CheckpointError::io("<fast-import>", error))?;
        match sent {
            // When git closed its input, its own message says more.
            Ok(()) | Err(CheckpointError::GitFailed { .. }) if !output.status.success() => {
                Err(CheckpointError::GitFailed {
                    command: "fast-import".to_string(),
                    message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
                })
            }
            Ok(()) => read_marks(&list, marks),
            Err(error) => Err(error),
        }
    }
}

/// git closed its input; its own message says why.
fn broken(error: std::io::Error) -> CheckpointError {
    CheckpointError::GitFailed {
        command: "fast-import".to_string(),
        message: error.to_string(),
    }
}

fn write_blob(input: &mut impl Write, mark: usize, bytes: &[u8]) -> std::io::Result<()> {
    write!(input, "blob\nmark :{mark}\ndata {}\n", bytes.len())?;
    input.write_all(bytes)?;
    input.write_all(b"\n")
}

fn read_marks(list: &Path, count: usize) -> Result<Vec<String>, CheckpointError> {
    let text = std::fs::read_to_string(list).map_err(|error| CheckpointError::io(list, error))?;
    let mut ids = vec![String::new(); count];
    for line in text.lines() {
        if let Some((mark, id)) = line.trim_start_matches(':').split_once(' ')
            && let Ok(mark) = mark.parse::<usize>()
            && let Some(slot) = mark.checked_sub(1).and_then(|index| ids.get_mut(index))
        {
            *slot = id.trim().to_string();
        }
    }
    if ids.iter().all(|id| is_oid(id)) {
        Ok(ids)
    } else {
        Err(CheckpointError::Corrupt(
            "fast-import left out an id".to_string(),
        ))
    }
}
