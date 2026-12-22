//! Context errors.

use std::path::PathBuf;

/// Why a memory file could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    #[error("io error at {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("{path} is outside the workspace")]
    OutsideWorkspace { path: PathBuf },
}

impl ContextError {
    pub(crate) fn io(path: impl Into<PathBuf>, error: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            message: error.to_string(),
        }
    }
}
