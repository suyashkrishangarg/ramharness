//! Release-only benchmark: 100k indexed chunks, 100 hybrid queries.
//!
//! Run manually with `cargo test -p ram-rag --test perf_100k --release --offline -- --ignored --nocapture`.
//! It creates a synthetic corpus on disk, indexes it with the local embedder,
//! and asserts that the p95 latency is below the 150 ms budget.

use ram_rag::{EmbeddingProvider, HashEmbedding, Index, Loader, SearchOptions, SyncConfig};

const NUM_FILES: usize = 2_000;
const ITEMS_PER_FILE: usize = 50;
const CHUNK_BUDGET: usize = 64;
const QUERY_COUNT: usize = 100;
const ITERATIONS: usize = 20;

struct Corpus {
    root: tempfile::TempDir,
}

impl Corpus {
    fn build() -> Self {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("root: {error}"));
        for file_index in 0..NUM_FILES {
            let path = format!("file_{file_index:04}.rs");
            let mut lines: Vec<String> = Vec::with_capacity(ITEMS_PER_FILE);
            for item_index in 0..ITEMS_PER_FILE {
                let line = format!(
                    "fn handler_{file_index:04}_{item_index:03}() {{ parse_config_value(123); }}\n"
                );
                lines.push(line);
            }
            let target = root.path().join(&path);
            ok(
                std::fs::create_dir_all(some(target.parent(), "parent")),
                "parent",
            );
            ok(std::fs::write(target, lines.join("")), "write file");
        }
        Self { root }
    }

    fn index(&self) -> (Index, HashEmbedding, usize) {
        let provider = HashEmbedding::new();
        let mut index = ok(
            Index::open_or_create(self.root.path(), provider.spec()),
            "open index",
        );
        let report = ok(
            index.sync(
                &Loader::new(self.root.path()),
                &provider,
                SyncConfig {
                    chunker: ram_rag::ChunkerConfig {
                        max_chars: CHUNK_BUDGET,
                        overlap_lines: 0,
                    },
                    batch_files: 128,
                },
            ),
            "sync",
        );
        let stats = ok(index.stats(), "stats");
        assert_eq!(report.inserted_chunks, NUM_FILES * ITEMS_PER_FILE);
        let expected = NUM_FILES * ITEMS_PER_FILE;
        assert_eq!(
            stats.files, NUM_FILES,
            "expected {expected} files, found {}",
            stats.files
        );
        assert_eq!(
            stats.chunks, expected,
            "expected {expected} chunks, found {}",
            stats.chunks
        );
        // A real build exits after sync and a search opens the index again, which
        // checkpoints the WAL. Querying the still-open build connection measures a
        // different state and is not what the engine will do.
        drop(index);
        let path = Index::path_for(self.root.path(), provider.spec());
        let index = ok(Index::open(path), "reopen index");
        (index, provider, stats.chunks)
    }
}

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

#[test]
#[ignore]
fn a_100k_corpus_searches_under_budget() {
    let corpus = Corpus::build();
    let (index, provider, chunk_count) = corpus.index();

    let stats = ok(index.stats(), "stats");
    let database_bytes = stats.database_bytes;
    println!(
        "index = {} files, {} chunks, {} MiB",
        stats.files,
        chunk_count,
        database_bytes / (1024 * 1024)
    );

    let mut queries: Vec<String> = Vec::with_capacity(QUERY_COUNT);
    for file_index in 0..QUERY_COUNT {
        queries.push(format!("file_{file_index:04} parse config"));
    }

    let mut times = Vec::with_capacity(QUERY_COUNT * ITERATIONS);
    for q in queries {
        for _ in 0..ITERATIONS {
            let start = std::time::Instant::now();
            let results = ok(
                index.search(
                    &provider,
                    &q,
                    &SearchOptions {
                        limit: 10,
                        candidates: 128,
                        languages: Vec::new(),
                        path_prefix: None,
                    },
                ),
                "search",
            );
            assert!(results.len() <= 10, "limit exceeded after RRF fusion");
            // Every result points back to the synthetic corpus.
            assert!(results.iter().all(|r| r.text.starts_with("fn handler_")));
            times.push(start.elapsed());
        }
    }
    drop(index);
    drop(corpus);

    times.sort_unstable();
    let percentile = |p: f64| times[((times.len() as f64 - 1.0) * p).round() as usize];
    println!(
        "p50 = {:?}   p95 = {:?}   max = {:?}",
        percentile(0.50),
        percentile(0.95),
        times.last()
    );
    let p95 = percentile(0.95);
    assert!(
        p95 < std::time::Duration::from_millis(150),
        "p95 budget exceeded: {p95:?}"
    );
}
