//! Checkpoints made before 27 December 2026, which are kept in git.
//!
//! They are only read, and only when one is asked for: it is then copied into
//! the store of today ([`crate::objects`]). Without git they stay where they
//! are and cannot be used, as before.
//!
//! Every command names the old store as `GIT_DIR` and as the place of the
//! index and leaves the user's own settings out, so none can touch the user's
//! repository.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::ChildStdout;
use std::process::Command;
use std::process::Stdio;

use crate::error::CheckpointError;
use crate::manifest::Manifest;
use crate::manifest::is_oid;
use crate::objects::Record;

/// The old store of a workspace.
#[derive(Debug, Clone)]
pub(crate) struct Older {
    git_dir: PathBuf,
    config: PathBuf,
}

impl Older {
    /// The old store under `root`, if there is one.
    pub(crate) fn find(root: &Path) -> Option<Self> {
        let git_dir = root.join("repo.git");
        git_dir.join("HEAD").exists().then(|| Self {
            git_dir,
            config: root.join("gitconfig"),
        })
    }

    /// The ids in use, which no new checkpoint may take. They are read from
    /// the disk, so they are known without git as well.
    pub(crate) fn last_id(&self) -> u64 {
        std::fs::read_dir(self.git_dir.join("refs/checkpoints"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .max()
            .unwrap_or(0)
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.git_dir)
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_INDEX_FILE", self.git_dir.join("shadow-index"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: it must not flash a console window.
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>, CheckpointError> {
        let output = self
            .command()
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(spawn_error)?;
        if !output.status.success() {
            return Err(CheckpointError::GitFailed {
                command: args.first().copied().unwrap_or("git").to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(output.stdout)
    }

    /// Lists `refs/checkpoints/*` in id order.
    pub(crate) fn list(&self) -> Result<Vec<Record>, CheckpointError> {
        let stdout = self.run(&[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(committerdate:unix)%09%(subject)",
            "refs/checkpoints",
        ])?;
        let text = String::from_utf8(stdout)
            .map_err(|_| CheckpointError::Corrupt("for-each-ref returned non-UTF-8".to_string()))?;
        let mut refs = Vec::new();
        for line in text.lines() {
            let mut parts = line.split('\t');
            let name = parts.next().unwrap_or_default();
            let commit = parts.next().unwrap_or_default();
            let seconds = parts.next().unwrap_or_default();
            let label = parts.next().unwrap_or_default();
            let Some(id) = name
                .strip_prefix("refs/checkpoints/")
                .and_then(|id| id.parse::<u64>().ok())
            else {
                continue;
            };
            if !is_oid(commit) {
                return Err(CheckpointError::Corrupt(format!(
                    "checkpoint ref `{name}` points at `{commit}`"
                )));
            }
            refs.push(Record {
                id,
                commit: commit.to_string(),
                created_at_ms: seconds.parse::<i64>().unwrap_or(0).saturating_mul(1000),
                label: label.to_string(),
            });
        }
        refs.sort_by_key(|info| info.id);
        Ok(refs)
    }

    /// The files of an old checkpoint, named by git's ids.
    pub(crate) fn manifest(&self, commit: &str) -> Result<Manifest, CheckpointError> {
        Manifest::decode(&self.run(&["cat-file", "blob", &format!("{commit}:manifest")])?)
    }

    /// Opens a long-lived `cat-file --batch` process that reads old contents.
    pub(crate) fn contents(&self) -> Result<Contents, CheckpointError> {
        let mut command = self.command();
        command.args(["cat-file", "--batch"]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(spawn_error)?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CheckpointError::Corrupt("cat-file has no stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CheckpointError::Corrupt("cat-file has no stdout".to_string()))?;
        Ok(Contents {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }
}

/// A streaming `git cat-file --batch` session.
#[derive(Debug)]
pub(crate) struct Contents {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Contents {
    /// Copies one blob into `writer`, returning its size.
    fn copy_blob(&mut self, oid: &str, writer: &mut impl Write) -> Result<u64, CheckpointError> {
        writeln!(self.stdin, "{oid}")
            .and_then(|()| self.stdin.flush())
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        let mut header = String::new();
        self.stdout
            .read_line(&mut header)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        let header = header.trim_end();
        let mut parts = header.split(' ');
        let _oid = parts.next();
        let kind = parts.next();
        let size = parts.next();
        if kind != Some("blob") {
            return Err(CheckpointError::Corrupt(format!(
                "object {oid} is not a blob: `{header}`"
            )));
        }
        let size: u64 = size
            .and_then(|size| size.parse().ok())
            .ok_or_else(|| CheckpointError::Corrupt(format!("bad object header `{header}`")))?;
        let copied = std::io::copy(&mut self.stdout.by_ref().take(size), writer)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        if copied != size {
            return Err(CheckpointError::Corrupt(format!(
                "blob {oid} ended after {copied} of {size} bytes"
            )));
        }
        let mut newline = [0u8; 1];
        self.stdout
            .read_exact(&mut newline)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        Ok(size)
    }

    /// Reads one blob into memory.
    pub(crate) fn read_blob(&mut self, oid: &str) -> Result<Vec<u8>, CheckpointError> {
        let mut buffer = Vec::new();
        self.copy_blob(oid, &mut buffer)?;
        Ok(buffer)
    }
}

impl Drop for Contents {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_error(error: std::io::Error) -> CheckpointError {
    if error.kind() == std::io::ErrorKind::NotFound {
        CheckpointError::GitUnavailable(error.to_string())
    } else {
        CheckpointError::io("<git>", error)
    }
}
