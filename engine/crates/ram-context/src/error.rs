//! Context errors.

use std::path::PathBuf;

/// A context construction, compaction or event failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    #[error("io error at {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("the context layout is invalid: {0}")]
    InvalidLayout(String),
    #[error("the summary is invalid: {0}")]
    InvalidSummary(String),
    #[error("{path} is outside the workspace")]
    OutsideWorkspace { path: PathBuf },
    #[error("{path} is {bytes} bytes, larger than the {limit}-byte memory limit")]
    MemoryTooLarge {
        path: PathBuf,
        bytes: usize,
        limit: usize,
    },
    #[error("cannot record the context event: {0}")]
    Event(String),
}

impl ContextError {
    pub(crate) fn io(path: impl Into<PathBuf>, error: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            message: error.to_string(),
        }
    }
}
