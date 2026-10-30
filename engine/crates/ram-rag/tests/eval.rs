//! RAG v1 evaluation baseline: recall@5, recall@10 and citation fidelity on a
//! deterministic corpus.
//!
//! The corpus is hand-written so every file contains its own signature terms.
//! Queries are designed so the right file is uniquely identifiable. This file
//! is not a random benchmark; it is the v1 baseline that any later retrieval
//! change must match or beat.
//!
//! Run with `cargo test -p ram-rag --test eval --offline`.

use ram_rag::{
    EmbeddingProvider, HashEmbedding, Index, Loader, RetrievalResult, SearchOptions, SyncConfig,
};

const CORPUS: &[(&str, &str)] = &[
    (
        "src/retrieval.rs",
        "\
//! Hybrid retrieval for the engine.
//!
//! We combine BM25 with vector search and merge the two ranked lists with
//! reciprocal rank fusion. Every result carries a citation whose exact byte
//! range is verifiable against the file plus a blake3 hash of the cited text.",
    ),
    (
        "src/scheduler.rs",
        "\
//! The parallel tool scheduler.
//!
//! A schedule groups tool calls that can run together. We compute an allowed
//! parallelism and build a conflict graph so two calls never run at once when
//! they write the same path.",
    ),
    (
        "src/policy.rs",
        "\
//! The policy engine.
//!
//! Rules are deny allow and ask. Deny has the highest precedence. A sandbox
//! denial maps to a structured violation with an operation and a path.",
    ),
    (
        "src/checkpoint.rs",
        "\
//! Byte-identical checkpoints and rewind.
//!
//! We keep a bare git shadow repository with the worktree snapshot as blobs
//! and a manifest as a blob per commit. Restoring streams from cat-file and
//! never touches the user's repository or index.",
    ),
    (
        "src/context.rs",
        "\
//! The context engine.
//!
//! The token ledger keeps a deterministic estimate apart from provider usage.
//! The verbatim buffer is bounded, older turns are summarized and constraints
//! are prioritized and never dropped.",
    ),
    (
        "src/embed.rs",
        "\
//! Embedding providers.
//!
//! The local provider hashes words and adjacent pairs into a vector. The NIM
//! provider calls a remote model. We normalize every vector to unit length so
//! a dot product is a cosine similarity.",
    ),
    (
        "src/index.rs",
        "\
//! The SQLite index.
//!
//! One file holds one generation identified by the embedding spec and the
//! chunker rules. Files are indexed by hash so changed files are re-chunked
//! and deleted files are removed incrementally.",
    ),
    (
        "src/loader.rs",
        "\
//! Workspace loader.
//!
//! We scan in sorted order with tree-sitter per file. We skip binary and
//! oversized files, reject non-utf8 content and never follow a symlink.",
    ),
    (
        "docs/rag.md",
        "\
//! RAG design.
//!
//! Retrieval is local first. Vectors are binary quantized for candidate
//! generation and float32 is kept for exact reranking. Reciprocal rank fusion
//! joins the lexical and vector lists without score calibration.",
    ),
    (
        "docs/context.md",
        "\
//! Context engine design.
//!
//! Segments 1 to 5 form a cache-stable prefix hashed with sha256. The token
//! ledger records reported usage exactly and reports the estimate delta.",
    ),
];

const QUERIES: &[(&str, &str)] = &[
    ("reciprocal fusion hybrid retrieval", "src/retrieval.rs"),
    ("bm25 hash byte range citation", "src/retrieval.rs"),
    ("parallelism conflict graph same path", "src/scheduler.rs"),
    ("deny allow highest precedence sandbox", "src/policy.rs"),
    (
        "restore bare git snapshot repository manifest",
        "src/checkpoint.rs",
    ),
    (
        "token ledger verbatim bounded summarized constraints",
        "src/context.rs",
    ),
    ("NIM cosine normalize dot product", "src/embed.rs"),
    ("sqlite generation sync chunk file", "src/index.rs"),
    ("tree-sitter utf8 binary ignore", "src/loader.rs"),
    ("cache-stable prefix sha256 segment", "docs/context.md"),
];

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

fn run_baseline() {
    let root = tempfile::tempdir().unwrap_or_else(|error| panic!("root: {error}"));
    for (path, text) in CORPUS {
        let target = root.path().join(path);
        ok(
            std::fs::create_dir_all(some(target.parent(), "parent")),
            "parent",
        );
        ok(std::fs::write(target, text), "write");
    }

    let provider = HashEmbedding::new();
    let mut index = ok(
        Index::open_or_create(root.path(), provider.spec()),
        "open index",
    );
    let report = ok(
        index.sync(&Loader::new(root.path()), &provider, SyncConfig::default()),
        "sync",
    );
    assert_eq!(report.added, CORPUS.len(), "indexed all corpus files");
    let stats = ok(index.stats(), "stats");
    println!(
        "corpus = {} files, {} bytes, {} chunks, {} generations",
        stats.files, stats.source_bytes, stats.chunks, stats.generation
    );

    let mut recall5 = 0;
    let mut recall10 = 0;
    let mut failures = Vec::new();

    for (query, expected_path) in QUERIES {
        let results = ok(
            index.search(&provider, query, &SearchOptions::default()),
            query,
        );
        let _top = some(results.first(), "at least one result");
        let expected_file_prefix = if expected_path.ends_with(".md") {
            "docs/"
        } else {
            "src/"
        };

        let mut hit5 = false;
        let mut hit10 = false;
        for (index, result) in results.iter().take(10).enumerate() {
            verify_citation(root.path(), result);
            if result.citation.path.starts_with(expected_file_prefix) {
                if index < 5 {
                    hit5 = true;
                }
                if index < 10 {
                    hit10 = true;
                }
            }
        }
        recall5 += hit5 as usize;
        recall10 += hit10 as usize;
        if !hit5 || !hit10 {
            let tops: Vec<String> = results
                .iter()
                .take(5)
                .map(|r| r.citation.path.clone())
                .collect();
            failures.push((query.to_string(), expected_path.to_string(), tops));
        }
    }

    println!();
    for (query, expected, tops) in &failures {
        println!("  recall miss: {query} (expected {expected}) -> top {tops:?}");
    }
    println!(
        "recall@5  = {recall5}/{} = {:.4}",
        QUERIES.len(),
        recall5 as f64 / QUERIES.len() as f64
    );
    println!(
        "recall@10 = {recall10}/{} = {:.4}",
        QUERIES.len(),
        recall10 as f64 / QUERIES.len() as f64
    );

    assert!(
        recall5 as f64 / QUERIES.len() as f64 >= 0.9,
        "recall@5 baseline"
    );
    assert!(
        recall10 as f64 / QUERIES.len() as f64 == 1.0,
        "recall@10 baseline"
    );

    let results = ok(
        index.search(&provider, "hybrid", &SearchOptions::default()),
        "verify pass",
    );
    for result in results {
        verify_citation(root.path(), &result);
    }
}

fn verify_citation(root: &std::path::Path, result: &RetrievalResult) {
    let citation = &result.citation;
    let source = ok(
        std::fs::read_to_string(root.join(&citation.path)),
        "read source",
    );
    let slice = source
        .get(citation.start_byte..citation.end_byte)
        .unwrap_or_else(|| panic!("citation range is not a char boundary"));
    assert_eq!(slice, result.text);
    assert_eq!(
        blake3::hash(slice.as_bytes()).to_hex().to_string(),
        citation.hash
    );
    let start_line = 1 + source[..citation.start_byte]
        .bytes()
        .filter(|b| *b == b'\n')
        .count();
    assert_eq!(start_line, citation.start_line);
}

#[cfg(test)]
mod baseline {
    use super::*;

    #[test]
    fn the_baseline_records_recall_and_fidelity() {
        run_baseline();
    }
}
