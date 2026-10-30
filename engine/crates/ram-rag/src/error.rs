//! Typed errors for the retrieval plane.

use std::path::PathBuf;

/// Everything that can fail in `ram-rag`.
///
/// Retrieval failures are never silent: a configured embedding provider that
/// fails returns [`RagError::Embedding`] and the caller decides what to do. The
/// crate never falls back from a failed provider to a different one.
#[derive(Debug, thiserror::Error)]
pub enum RagError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("sqlite error at {path}: {source}")]
    SqliteAt {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("embedding provider `{provider}` failed: {message}")]
    Embedding { provider: String, message: String },

    #[error("embedding dimension mismatch: expected {expected}, got {actual}")]
    Dimension { expected: usize, actual: usize },

    #[error("index generation mismatch: index is `{index}`, requested `{requested}`")]
    Generation { index: String, requested: String },

    #[error("index at {path} has no generation metadata")]
    MissingMetadata { path: PathBuf },

    #[error("index schema mismatch: found `{found}`, expected `{expected}`")]
    Schema { found: String, expected: String },

    #[error("unknown embedding provider `{0}`; expected `local` or `nim`")]
    UnknownProvider(String),

    #[error("invalid embedding spec: {0}")]
    InvalidSpec(String),

    #[error("invalid search query: {0}")]
    InvalidQuery(String),

    #[error("could not chunk {path}: {message}")]
    Chunk { path: String, message: String },

    #[error("unsupported tree-sitter language `{0}`")]
    Language(String),
}

impl RagError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn embedding(provider: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Embedding {
            provider: provider.into(),
            message: message.into(),
        }
    }

    pub(crate) fn sqlite_at(path: impl Into<PathBuf>, source: rusqlite::Error) -> Self {
        Self::SqliteAt {
            path: path.into(),
            source,
        }
    }
}
