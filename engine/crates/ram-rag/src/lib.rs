//! Local-first hybrid retrieval with citations.
//!
//! `ram-rag` indexes a workspace into one SQLite file per embedding generation
//! and answers queries with a hybrid of BM25 and vector search. It is
//! deliberately a library, not a service: the engine calls it on a blocking
//! pool, and the CLI wraps it for humans.
//!
//! # Rules this crate enforces
//!
//! - **Local first.** [`HashEmbedding`] is the default provider. It is
//!   deterministic, needs no model, no network and no key.
//! - **Remote is opt-in.** [`NimEmbedding`] is used only when the caller asks for
//!   it. A failed remote call returns [`RagError::Embedding`]; it never falls
//!   back to the local provider, because a silent fallback would write vectors
//!   from two different models into one index.
//! - **A generation is immutable.** [`EmbeddingSpec::generation`] covers the
//!   provider, model, dimension, chunker rules and schema. Changing any of them
//!   writes a new file under `.ramharness/index/rag/` and leaves the old generation
//!   intact.
//! - **Every result is citable.** A [`Citation`] carries the path, the byte and
//!   line range, the blake3 of the cited text and the generation id.
//!
//! # Example
//!
//! ```no_run
//! use ram_rag::EmbeddingProvider;
//! use ram_rag::HashEmbedding;
//! use ram_rag::Index;
//! use ram_rag::Loader;
//! use ram_rag::SearchOptions;
//! use ram_rag::SyncConfig;
//!
//! # fn main() -> Result<(), ram_rag::RagError> {
//! let root = std::path::Path::new(".");
//! let provider = HashEmbedding::new();
//! let mut index = Index::open_or_create(root, provider.spec())?;
//! let loader = Loader::new(root);
//! index.sync(&loader, &provider, SyncConfig::default())?;
//!
//! for result in index.search(&provider, "hybrid retrieval", &SearchOptions::default())? {
//!     println!("{} {:.4}", result.citation.source, result.score);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Storage
//!
//! One database holds `files`, `chunks`, the contentless FTS5 table
//! `chunks_fts` and the `vec0` table `chunks_vec`. The vector table stores
//! binary-quantized embeddings for candidate generation; the float32 copy in
//! `chunks` reranks the candidates exactly. On a 100k-chunk corpus this keeps a
//! hybrid query around 50 ms at the median in a release build.

pub mod chunk;
pub mod embed;
pub mod error;
pub mod index;
pub mod loader;
pub mod retrieve;

use std::sync::Once;

pub use chunk::CHUNKER_VERSION;
pub use chunk::Chunk;
pub use chunk::ChunkerConfig;
pub use chunk::DEFAULT_MAX_CHARS;
pub use chunk::Language;
pub use chunk::MIN_MAX_CHARS;
pub use chunk::chunk_source;
pub use embed::EmbeddingProvider;
pub use embed::EmbeddingSpec;
pub use embed::HashEmbedding;
pub use embed::LOCAL_DIMENSION;
pub use embed::LOCAL_MODEL;
pub use embed::LOCAL_PROVIDER;
pub use embed::NIM_DIMENSION;
pub use embed::NIM_MODEL;
pub use embed::NIM_PROVIDER;
pub use embed::NimConfig;
pub use embed::NimEmbedding;
pub use embed::SCHEMA_VERSION;
pub use error::RagError;
pub use index::INDEX_DIR;
pub use index::INDEX_SCHEMA;
pub use index::Index;
pub use index::IndexStats;
pub use index::SyncConfig;
pub use index::SyncReport;
pub use loader::DEFAULT_MAX_FILE_BYTES;
pub use loader::LoadReport;
pub use loader::Loader;
pub use loader::SkipReason;
pub use loader::SkippedFile;
pub use loader::SourceFile;
pub use retrieve::Citation;
pub use retrieve::DEFAULT_CANDIDATES;
pub use retrieve::DEFAULT_LIMIT;
pub use retrieve::MAX_CANDIDATES;
pub use retrieve::MAX_LIMIT;
pub use retrieve::RRF_K;
pub use retrieve::RetrievalResult;
pub use retrieve::SearchOptions;

static VEC_REGISTERED: Once = Once::new();

/// Registers the statically linked `sqlite-vec` extension for this process.
///
/// SQLite applies auto extensions when a connection opens, so this must run
/// before the first [`rusqlite::Connection`]. [`Index`] calls it on every open;
/// the [`Once`] makes repeated calls free.
pub fn register_sqlite_vec() {
    VEC_REGISTERED.call_once(|| {
        // SAFETY: `sqlite3_vec_init` is the C entry point exported by the
        // statically linked sqlite-vec extension. It has the signature SQLite
        // expects from an auto extension and is registered exactly once, before
        // any connection in this process is opened.
        unsafe {
            let entry: unsafe extern "C" fn(
                *mut rusqlite::ffi::sqlite3,
                *mut *mut std::ffi::c_char,
                *const rusqlite::ffi::sqlite3_api_routines,
            ) -> std::ffi::c_int = std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ());
            rusqlite::ffi::sqlite3_auto_extension(Some(entry));
        }
    });
}

/// Estimates the tokens a text occupies, using four UTF-8 bytes per token and
/// counting each non-ASCII character as four bytes.
///
/// The estimate is a budget heuristic, not a tokenizer: it is identical to
/// `ram-context`'s, so a chunk's cost is comparable with a context segment's.
pub fn estimate_tokens(text: &str) -> u64 {
    let mut bytes = 0u64;
    for character in text.chars() {
        bytes = bytes.saturating_add(if character.is_ascii() { 1 } else { 4 });
    }
    bytes.div_ceil(4)
}

/// Builds an embedding provider by name.
///
/// `provider` is `local` or `nim`. `model` and `dimension` override the
/// defaults; the local provider accepts only its own model. A NIM build without
/// credentials fails here, before any index work starts.
pub fn build_provider(
    provider: &str,
    model: Option<&str>,
    dimension: Option<usize>,
) -> Result<Box<dyn EmbeddingProvider>, RagError> {
    match provider {
        LOCAL_PROVIDER => {
            if let Some(model) = model
                && model != LOCAL_MODEL
            {
                return Err(RagError::InvalidSpec(format!(
                    "the local provider only supports `{LOCAL_MODEL}`, not `{model}`"
                )));
            }
            Ok(Box::new(match dimension {
                Some(dimension) => HashEmbedding::with_dimension(dimension),
                None => HashEmbedding::new(),
            }))
        }
        NIM_PROVIDER => {
            let mut config = NimConfig::from_env()?;
            if let Some(model) = model {
                config.model = model.to_string();
            }
            if let Some(dimension) = dimension {
                config.dimension = dimension;
            }
            Ok(Box::new(NimEmbedding::new(config)?))
        }
        other => Err(RagError::UnknownProvider(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_token_estimate_matches_the_context_crate() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        // Four bytes per non-ASCII character.
        assert_eq!(estimate_tokens("é"), 1);
        assert_eq!(estimate_tokens("éééé"), 4);
        assert_eq!(estimate_tokens("aé"), 2);
    }

    #[test]
    fn the_sqlite_vec_extension_registers_once_and_loads() {
        register_sqlite_vec();
        register_sqlite_vec();
        let connection = rusqlite::Connection::open_in_memory().expect("open");
        let version: String = connection
            .query_row("select vec_version()", [], |row| row.get(0))
            .expect("vec_version");
        assert!(version.starts_with('v'), "unexpected version {version}");
    }

    #[test]
    fn the_provider_factory_is_explicit() {
        let local = build_provider("local", None, None).expect("local");
        assert_eq!(local.spec(), &EmbeddingSpec::local());

        let small = build_provider("local", Some(LOCAL_MODEL), Some(64)).expect("local 64");
        assert_eq!(small.spec().dimension, 64);

        assert!(matches!(
            build_provider("local", Some("other"), None),
            Err(RagError::InvalidSpec(_))
        ));
        assert!(matches!(
            build_provider("openai", None, None),
            Err(RagError::UnknownProvider(_))
        ));
    }

    #[test]
    fn a_nim_provider_without_a_key_fails_closed() {
        // The test harness does not set these variables. Guard against a
        // developer shell that does by skipping the assertion in that case.
        if std::env::var("NIM_API_KEY").is_ok() || std::env::var("NVIDIA_API_KEY").is_ok() {
            return;
        }
        assert!(matches!(
            build_provider("nim", None, None),
            Err(RagError::Embedding { .. })
        ));
    }
}
