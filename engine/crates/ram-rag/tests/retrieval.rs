//! End-to-end retrieval against a real workspace and a real SQLite index.
//!
//! Every assertion that matters here is about a citation being verifiable: the
//! file on disk, sliced by the citation's byte range, must equal the returned
//! text, and hashing that slice must equal the citation's hash. If the index and
//! the worktree ever disagree, these tests fail rather than returning a plausible
//! but unverifiable answer.

use std::path::Path;

use pretty_assertions::assert_eq;
use ram_rag::EmbeddingProvider;
use ram_rag::HashEmbedding;
use ram_rag::Index;
use ram_rag::Language;
use ram_rag::Loader;
use ram_rag::RagError;
use ram_rag::RetrievalResult;
use ram_rag::SearchOptions;
use ram_rag::SyncConfig;

fn ok<T, E: std::fmt::Display>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error}"),
    }
}

fn some<T>(value: Option<T>, what: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("{what}: missing"),
    }
}

const RETRIEVAL: &str = "\
//! Hybrid retrieval for the engine.

use crate::index::Index;

/// Fuses a lexical ranking and a vector ranking with reciprocal rank fusion.
pub struct RankFusion {
    pub k: f64,
}

impl RankFusion {
    pub fn reciprocal_rank(&self, position: usize) -> f64 {
        1.0 / (self.k + position as f64 + 1.0)
    }
}
";

const SCHEDULER: &str = "\
//! The parallel scheduler.

/// A batch of tool calls that may run at the same time.
pub struct Schedule {
    pub parallelism: usize,
}

/// Two calls conflict when they write the same path.
pub fn paths_conflict(left: &str, right: &str) -> bool {
    left == right
}
";

const SANDBOX: &str = "\
//! Sandbox backends.

/// Runs a command inside a process container.
pub struct ProcessContainer {
    pub image: String,
}

/// A denial that maps to a structured violation.
pub struct SandboxViolation {
    pub operation: String,
}
";

const CONTEXT_DOC: &str = "\
# Context engine

The context ledger keeps a deterministic token estimate apart from provider
reported usage. Compaction evicts thinking, deduplicates tool output, and
trims the verbatim buffer.

## Constraints

Every user message is a critical constraint and is never dropped.
";

const RAG_DOC: &str = "\
# RAG

Retrieval is local first. The SQLite index stores binary quantized vectors for
candidate generation and float32 vectors for exact reranking. Reciprocal rank
fusion combines the lexical and vector lists.
";

fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap_or_else(|error| panic!("root: {error}"));
    let files = [
        ("src/retrieval.rs", RETRIEVAL),
        ("src/scheduler.rs", SCHEDULER),
        ("src/sandbox.rs", SANDBOX),
        ("docs/context.md", CONTEXT_DOC),
        ("docs/rag.md", RAG_DOC),
    ];
    for (path, text) in files {
        let target = root.path().join(path);
        if let Some(parent) = target.parent() {
            ok(std::fs::create_dir_all(parent), "create parent");
        }
        ok(std::fs::write(&target, text), "write file");
    }
    root
}

fn build(root: &Path) -> (Index, HashEmbedding) {
    let provider = HashEmbedding::new();
    let mut index = ok(
        Index::open_or_create(root, provider.spec()),
        "open or create index",
    );
    let loader = Loader::new(root);
    let report = ok(
        index.sync(&loader, &provider, SyncConfig::default()),
        "sync",
    );
    assert_eq!(report.added, 5, "expected five indexed files");
    assert!(
        report.skipped.is_empty(),
        "unexpected skips: {:?}",
        report.skipped
    );
    (index, provider)
}

fn verify_citation(root: &Path, result: &RetrievalResult) {
    let citation = &result.citation;
    assert_eq!(
        citation.source,
        format!(
            "{}#L{}-L{}",
            citation.path, citation.start_line, citation.end_line
        )
    );
    let source = ok(
        std::fs::read_to_string(root.join(&citation.path)),
        "read source file",
    );
    let slice = source
        .get(citation.start_byte..citation.end_byte)
        .unwrap_or_else(|| panic!("citation range is not a char boundary"));
    assert_eq!(slice, result.text, "citation bytes do not match the text");
    assert_eq!(
        blake3::hash(slice.as_bytes()).to_hex().to_string(),
        citation.hash,
        "citation hash does not match the slice"
    );
    let start_line = 1 + source
        .get(..citation.start_byte)
        .unwrap_or_else(|| panic!("prefix is not a char boundary"))
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    assert_eq!(start_line, citation.start_line);
    let end_line = start_line + result.text.bytes().filter(|byte| *byte == b'\n').count();
    assert_eq!(end_line, citation.end_line);
    assert!(!result.text.trim().is_empty());
    assert!(result.tokens() > 0);
}

#[test]
fn a_hybrid_query_ranks_the_matching_file_first_with_a_verifiable_citation() {
    let root = workspace();
    let (index, provider) = build(root.path());

    let results = ok(
        index.search(&provider, "reciprocal_rank", &SearchOptions::default()),
        "search",
    );
    assert!(!results.is_empty(), "no results");
    assert_eq!(results[0].citation.path, "src/retrieval.rs");
    assert!(results[0].text.contains("reciprocal_rank"));
    for result in &results {
        verify_citation(root.path(), result);
        assert_eq!(result.citation.generation, index.generation());
    }
    assert!(results[0].score > 0.0);
    assert!(results[0].bm25.is_some());
    assert!(results[0].vector_score.is_some());
}

#[test]
fn a_rare_identifier_is_found_by_the_lexical_path() {
    let root = workspace();
    let (index, provider) = build(root.path());

    let results = ok(
        index.search(&provider, "paths_conflict", &SearchOptions::default()),
        "search",
    );
    assert!(!results.is_empty());
    assert_eq!(results[0].citation.path, "src/scheduler.rs");
    let bm25 = some(results[0].bm25, "bm25 score");
    assert!(bm25 < 0.0, "FTS5 bm25 should be negative, got {bm25}");
}

#[test]
fn a_query_without_lexical_overlap_still_returns_vector_results() {
    let root = workspace();
    let (index, provider) = build(root.path());

    // The FTS expression is built from alphanumeric tokens, so this query has
    // lexical tokens but none appear in the corpus. The vector path still
    // produces candidates.
    let results = ok(
        index.search(&provider, "zzzznonexistentqqqq", &SearchOptions::default()),
        "search",
    );
    assert!(!results.is_empty(), "the vector path returned nothing");
    for result in &results {
        verify_citation(root.path(), result);
        assert!(result.vector_score.is_some());
    }
    assert!(results[0].vector_score.is_some());
}

#[test]
fn language_and_prefix_filters_apply_before_fusion() {
    let root = workspace();
    let (index, provider) = build(root.path());

    let rust_only = ok(
        index.search(
            &provider,
            "fusion conflict sandbox",
            &SearchOptions {
                languages: vec![Language::Rust],
                ..SearchOptions::default()
            },
        ),
        "rust only",
    );
    assert!(!rust_only.is_empty());
    assert!(
        rust_only
            .iter()
            .all(|result| result.citation.path.ends_with(".rs")),
        "a markdown result survived the language filter"
    );

    let docs_only = ok(
        index.search(
            &provider,
            "fusion conflict sandbox",
            &SearchOptions {
                path_prefix: Some("docs/".to_string()),
                ..SearchOptions::default()
            },
        ),
        "docs only",
    );
    assert!(!docs_only.is_empty());
    assert!(
        docs_only
            .iter()
            .all(|result| result.citation.path.starts_with("docs/")),
        "a result outside the prefix survived the filter"
    );

    let missing = ok(
        index.search(
            &provider,
            "fusion",
            &SearchOptions {
                path_prefix: Some("elsewhere/".to_string()),
                ..SearchOptions::default()
            },
        ),
        "missing prefix",
    );
    assert!(missing.is_empty());
}

#[test]
fn the_limit_is_respected_and_the_order_is_deterministic() {
    let root = workspace();
    let (index, provider) = build(root.path());

    let options = SearchOptions {
        limit: 2,
        ..SearchOptions::default()
    };
    let first = ok(index.search(&provider, "the a of", &options), "first");
    let second = ok(index.search(&provider, "the a of", &options), "second");
    assert!(first.len() <= 2);
    assert_eq!(
        first
            .iter()
            .map(|result| result.citation.source.clone())
            .collect::<Vec<_>>(),
        second
            .iter()
            .map(|result| result.citation.source.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_empty_index_returns_no_results() {
    let root = tempfile::tempdir().unwrap_or_else(|error| panic!("root: {error}"));
    let provider = HashEmbedding::new();
    let index = ok(
        Index::open_or_create(root.path(), provider.spec()),
        "open or create",
    );
    let results = ok(
        index.search(&provider, "anything at all", &SearchOptions::default()),
        "search",
    );
    assert!(results.is_empty());
}

#[test]
fn changing_the_embedding_writes_a_new_generation_and_the_old_one_still_opens() {
    let root = workspace();
    let (first, first_provider) = build(root.path());
    let first_path = first.path().to_path_buf();
    let first_generation = first.generation().to_string();
    drop(first);

    let other = HashEmbedding::with_dimension(256);
    let mut second = ok(
        Index::open_or_create(root.path(), other.spec()),
        "open second generation",
    );
    assert_ne!(second.generation(), first_generation);
    assert_ne!(second.path(), first_path);
    assert!(first_path.exists(), "the first generation was removed");
    assert!(second.path().exists());

    let loader = Loader::new(root.path());
    ok(
        second.sync(&loader, &other, SyncConfig::default()),
        "second sync",
    );
    let results = ok(
        second.search(&other, "reciprocal rank fusion", &SearchOptions::default()),
        "search second",
    );
    assert!(!results.is_empty());
    assert_eq!(results[0].citation.generation, second.generation());

    // A provider from the other generation is refused rather than mixed in.
    let reopened = ok(Index::open(&first_path), "reopen first");
    assert_eq!(reopened.generation(), first_generation);
    assert!(matches!(
        reopened.search(&other, "fusion", &SearchOptions::default()),
        Err(RagError::Generation { .. })
    ));
    assert!(
        reopened
            .search(&first_provider, "fusion", &SearchOptions::default())
            .is_ok()
    );
}

#[test]
fn the_index_directory_is_reserved_and_self_ignoring() {
    let root = workspace();
    let (index, provider) = build(root.path());
    let directory = root.path().join(ram_rag::INDEX_DIR);
    assert!(directory.is_dir());
    assert!(index.path().starts_with(&directory));
    let ignore = ok(
        std::fs::read_to_string(directory.join(".gitignore")),
        "read index gitignore",
    );
    assert!(ignore.contains('*'));

    // The loader never indexes the store it feeds.
    let report = ok(Loader::new(root.path()).scan(), "rescan");
    assert!(
        report
            .files
            .iter()
            .all(|file| !file.path.starts_with(".ramharness")),
        "the loader indexed its own store"
    );
    assert_eq!(report.files.len(), 5);

    // A second sync after adding a file only touches that file.
    ok(
        std::fs::write(
            root.path().join("src/loader.rs"),
            "//! Loader.\npub fn scan() {}\n",
        ),
        "add file",
    );
    let mut index = index;
    let report = ok(
        index.sync(&Loader::new(root.path()), &provider, SyncConfig::default()),
        "incremental sync",
    );
    assert_eq!(report.added, 1);
    assert_eq!(report.updated, 0);
    assert_eq!(report.unchanged, 5);
}

#[test]
fn syncing_removes_chunks_for_deleted_files() {
    let root = workspace();
    let (mut index, provider) = build(root.path());
    ok(
        std::fs::remove_file(root.path().join("src/sandbox.rs")),
        "delete file",
    );
    let report = ok(
        index.sync(&Loader::new(root.path()), &provider, SyncConfig::default()),
        "sync",
    );
    assert_eq!(report.removed, 1);
    let results = ok(
        index.search(&provider, "process container", &SearchOptions::default()),
        "search",
    );
    assert!(
        results
            .iter()
            .all(|result| result.citation.path != "src/sandbox.rs"),
        "a deleted file is still retrievable"
    );
    let stats = ok(index.stats(), "stats");
    assert_eq!(stats.files, 4);
}
