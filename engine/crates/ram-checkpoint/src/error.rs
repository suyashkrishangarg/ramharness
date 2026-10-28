//! Errors.

use std::path::Path;
use std::path::PathBuf;

use crate::store::CheckpointId;

/// A checkpoint or rewind failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckpointError {
    #[error("workspace {path} is unusable: {message}")]
    Workspace { path: PathBuf, message: String },
    #[error("git is not available: {0}")]
    GitUnavailable(String),
    #[error("git {command} failed: {message}")]
    GitFailed { command: String, message: String },
    #[error("the checkpoint store is corrupt: {0}")]
    Corrupt(String),
    #[error("checkpoint {0} does not exist")]
    Unknown(CheckpointId),
    #[error("path `{path}` is not a safe workspace-relative path")]
    UnsafePath { path: String },
    #[error("path {path} is not valid UTF-8")]
    UnsupportedPath { path: PathBuf },
    #[error("the workspace changed after the rewind plan was made")]
    StalePlan,
    #[error("{count} rewind warning(s) were not acknowledged")]
    UnacknowledgedWarnings { count: usize },
    #[error("{path} is a non-empty directory and blocks the restore")]
    BlockedByDirectory { path: PathBuf },
    #[error("symlinks are not supported on this host: {0}")]
    SymlinkUnsupported(String),
    #[error("checkpoint label is invalid: {0}")]
    InvalidLabel(String),
    #[error("io error at {path}: {message}")]
    Io { path: PathBuf, message: String },
}

impl CheckpointError {
    pub(crate) fn io(path: impl AsRef<Path>, error: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            message: error.to_string(),
        }
    }
}
