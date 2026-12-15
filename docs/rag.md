# RAG v1 — C2.6

- **Status:** done
- **Date:** 29 October 2026
- **Checkpoint:** C2.6 — RAG v1
- **Crate:** `engine/crates/ram-rag`
- **Entry points:** `Index`, `Loader`, `chunk_source`, `EmbeddingProvider`,
  `HashEmbedding`, `NimEmbedding`, `SearchOptions`, `Citation`
- **Tests:** `engine/crates/ram-rag/src/*.rs` (unit),
  `engine/crates/ram-rag/tests/retrieval.rs` (integration),
  `engine/crates/ram-rag/tests/eval.rs` (baseline),
  `engine/crates/ram-rag/tests/perf_100k.rs` (release-only benchmark)
- **Decision record:** ADR 0013

## 1. Shape

Retrieval is a library call, not a service. `Index::search` runs two independent
candidate generators over one SQLite file and fuses their ranked lists:

```text
query ──> HashEmbedding / NimEmbedding ──> vec_bit KNN ──> float32 rerank ─┐
      └─> FTS5 MATCH ──> bm25 ──────────────────────────────────────────────┴─> RRF ─> citations
```

- **Lexical.** FTS5 over a contentless `chunks_fts` table, ordered by `bm25()`.
  It is exact on identifiers, error strings and rare terms.
- **Vector.** A `vec0` table of binary-quantized embeddings for candidate
  generation, then an exact cosine rerank using the float32 copy stored in
  `chunks`.
- **Fusion.** Reciprocal rank fusion with `k = 60`. RRF needs no calibration
  between BM25 (lower is better) and cosine (higher is better), and it degrades
  gracefully when one list is empty.

There is no cross-encoder reranker in v1. The local embedder is lexical by
design, so the lexical path already covers exact terms; a cross-encoder would
add a model, a download and latency without a measured gain on this corpus.

## 2. Generation identity

`EmbeddingSpec::generation` is the first 16 hex characters of a blake3 hash over:

```text
ramharness.rag
schema=1
chunker=ramya-chunker-v1
provider=<provider>
model=<model>
dimension=<dimension>
```

The id covers the on-disk schema, the chunker rules and the embedding spec —
everything that changes the bytes in the index. The file is
`<root>/.ramharness/index/rag/<generation>.sqlite`.

- Changing the model, the dimension, the provider or the chunker writes a new
  file. The old generation is left intact and still opens.
- `Index::open` re-derives the generation from the stored `meta` row and refuses
  a file whose metadata is internally inconsistent.
- `Index::search` refuses a provider whose `EmbeddingSpec` differs from the
  index. A mismatched provider is `RagError::Generation`, never a silent mix of
  two embedding models.

`Index::open_or_create` writes `.ramharness/index/rag/.gitignore` (`*` plus
`!.gitignore`) once. `Index::create` never writes a `.gitignore`; an index at an
arbitrary path must not drop an ignore file next to unrelated files.

## 3. Loading

`Loader::scan` walks the workspace with the `ignore` crate:

- sorted paths, `.gitignore` and `.git/info/exclude` respected;
- no parent, global or home gitignore, so the scan depends only on the
  workspace;
- symlinks are not followed;
- `.git`, `.jj`, `.ram` and `.ramharness` are always skipped;
- files over `DEFAULT_MAX_FILE_BYTES` (1 MiB), files with a NUL byte in the
  first 8 KiB and non-UTF-8 files are reported in `skipped` with a
  `SkipReason`, never dropped silently.

A scan produces `SourceFile { path, bytes, language, hash }` where `path` is
`/`-separated and relative to the root, and `hash` is the blake3 of the bytes.
`Index::sync` compares that hash with the stored one, so an unchanged file costs
one read and no embedding call.

## 4. Chunking

`chunk_source` guarantees `source[start_byte..end_byte] == text`. That single
invariant is what makes a citation verifiable by re-reading the file.

- **Known languages.** Rust, Python, JavaScript, TypeScript, TSX, JSON, Bash,
  PowerShell and Markdown use a tree-sitter grammar. The top-level named
  children are packed greedily up to `max_chars`; an item larger than the budget
  is split on line boundaries.
- **Unknown or unparsable files.** A deterministic line window over the whole
  file. A parse that yields no usable ranges also falls back to line windows, so
  a non-empty file never indexes to nothing.
- **Oversized lines.** Split at character boundaries, never inside a UTF-8
  sequence.
- **Trimming.** Each range is trimmed; the byte range is adjusted to the trimmed
  text and blank ranges are dropped.
- **Identity.** `Chunk.hash` is the blake3 of the chunk text. The chunker never
  consults the clock or a model, so the same bytes produce the same chunks and
  the same hashes across rebuilds.

Defaults: `DEFAULT_MAX_CHARS = 2_000`, `MIN_MAX_CHARS = 64`,
`overlap_lines = 0`. Tree-sitter packing does not overlap; overlap only applies
to line windows and is off by default so a citation never repeats text.

## 5. Storage

One database file per generation:

| Table | Contents |
| --- | --- |
| `meta` | schema id, generation, provider, model, dimension, creation time |
| `files` | path, blake3, bytes, language, chunk count, indexed-at |
| `chunks` | file id, ordinal, line and byte range, blake3, text, float32 embedding |
| `chunks_fts` | contentless FTS5 table keyed by chunk id |
| `chunks_vec` | `vec0` table of `bit[dimension]` embeddings keyed by chunk id |

- The float32 vector is stored little-endian as a blob; it is the exact copy
  used for reranking.
- `chunks_vec` stores one sign bit per dimension. Bit `i` of dimension `i` lives
  in byte `i / 8` at bit `i % 8`; the query is packed with the same function.
- Deletes remove the FTS row with the contentless-table form
  `insert into chunks_fts(chunks_fts, rowid, text) values ('delete', ?, ?)` and
  the `chunks_vec` row, then the chunks and the file row.
- A file is written in one transaction: a crash leaves either the old version or
  the new one, never a partial file.
- `pragma journal_mode = wal`, `synchronous = normal`, `temp_store = memory`,
  `foreign_keys = on`, `cache_size = -65536` (64 MiB) and
  `mmap_size = 268435456` (256 MiB). The cache and mmap pragmas are not
  cosmetic: without them the 100k-chunk p95 crossed the 150 ms budget.
- `sync` ends with `pragma wal_checkpoint(truncate)`. Queries read the main file
  through mmap; a build that leaves a large WAL behind makes every search
  traverse the WAL index instead. A busy checkpoint (another reader) is
  harmless and ignored.

The index is a cache. It can always be deleted and rebuilt; a sync failure never
touches source.

## 6. Retrieval

`SearchOptions` is normalized before use: `limit` clamps to `1..=100`,
`candidates` to `8..=1024`, the path prefix is trimmed, `./`-stripped and
`\`-normalized. Empty queries are `RagError::InvalidQuery`.

The pipeline:

1. Embed the query and L2-normalize it.
2. Take `candidates` BM25 rows and `candidates` binary-KNN rows.
3. Union the ids and load the chunk rows; apply language and path-prefix
   filters.
4. Rerank the vector candidates with exact cosine against the float32 blob and
   truncate to `candidates`.
5. Fuse both lists with `1 / (60 + rank + 1)`, summing when a chunk appears in
   both.
6. Sort by fused score, then by vector score, then by path and start byte, and
   truncate to `limit`.

The tie-break makes the order deterministic for the same index and query. A
result carries the fused `score` (not a probability), the raw `bm25` and
`vector_score` when the chunk appeared in that list, the text and the language.

`fts_expression` lowercases and deduplicates up to 32 alphanumeric tokens and
joins them as quoted phrases with `OR`. Quoting makes punctuation and reserved
words safe; the `OR` keeps recall high. There is no phrase or `AND` mode in v1.

## 7. Citations

Every result carries a `Citation`:

```json
{
  "source": "engine/crates/ram-rag/src/retrieve.rs#L33-L35",
  "path": "engine/crates/ram-rag/src/retrieve.rs",
  "start_line": 33,
  "end_line": 35,
  "start_byte": 1248,
  "end_byte": 1389,
  "hash": "<blake3 of the cited text>",
  "generation": "cbf34e2a695cfb47"
}
```

`source` is the stable human locator, `path` is workspace-relative and
`/`-separated, the byte range slices the file exactly, `hash` hashes that slice
and `generation` names the embedding that produced the result. `verify_citation`
in both integration suites re-reads the file, slices the range, compares it with
the returned text and recomputes the hash, so the metadata is checked, not just
stored.

## 8. Evaluation baseline

`tests/eval.rs` is the recorded v1 baseline. It builds a 10-file corpus in
which every file has unique signature terms, runs ten queries, and requires the
expected file in the top five for at least 90% of queries and in the top ten for
all of them.

```text
cargo test -p ram-rag --test eval --offline

generation = cbf34e2a695cfb47
recall@5  = 10/10 = 1.0000
recall@10 = 10/10 = 1.0000
```

Faithfulness is the citation check: every returned result's text equals the
cited byte slice and hashes to the cited blake3. The test asserts that for every
result, not a sample. This is a deterministic regression baseline, not a random
benchmark; any later retrieval change must match or beat it.

## 9. Performance

`tests/perf_100k.rs` is release-only and `#[ignore]`d. It writes 2,000 Rust
files of 50 one-line functions each, indexes them with a 64-character chunk
budget (100,000 chunks) and runs 100 distinct queries twenty times each.

```text
cargo test -p ram-rag --test perf_100k --release --offline -- --ignored --nocapture

index = 2,000 files, 100,000 chunks, 208 MiB
p50 = 50.3 ms   p95 = 55.5 ms   max = 77.9 ms
```

The 150 ms budget applies to p95, which is 56 ms — 63% under. The benchmark
measures chunks, not files: the vector scan and the rerank touch chunks, and
2,000 files with 50 chunks each exercise the same 100k-row tables a 100k-file
corpus with one chunk per file would. Debug builds must not be used for this
number: SQLite and sqlite-vec are unoptimized there.

The benchmark reopens the index before timing. A real build exits after `sync`
and a search opens the index again; `sync` also ends with a WAL checkpoint. A
timed query against the still-open build connection measures a different,
un-checkpointed state and is not what the engine does.

The spike that chose the storage shape, measured on the same 100k vectors:

| Shape | p95 |
| --- | --- |
| float32, 384-dim KNN | 104 ms |
| int8, 1024-dim | ~109 ms |
| bit, 1024-dim + float32 rerank | 16.6 ms |

Binary quantization plus an exact rerank is the only shape with headroom for
the rest of the query. It costs one extra read of the candidate rows, which the
page cache absorbs.

## 10. CLI

`ramharness index build|status|search` wraps the crate for humans:

```text
ramharness index build  [--root DIR] [--provider local|nim] [--model ID] [--dimension N] [--max-chars N] [--json]
ramharness index status [--root DIR] [--provider local|nim] [--model ID] [--dimension N] [--json]
ramharness index search <QUERY> [--root DIR] [--provider ...] [--limit N] [--candidates N]
                           [--path-prefix P] [--language L]... [--json]
```

`build` is incremental: unchanged files are skipped by hash. `status` and
`search` require the exact generation to exist and print the path to build when
it does not. A provider or embedding failure exits with code 6
(`ProviderUnavailable`); other RAG errors exit with 1.

## 11. Evidence

`cargo test -p ram-rag --offline`: **50 tests, 0 failed**
(40 unit, 9 integration, 1 baseline) plus **1 doctest**. The 100k benchmark is
ignored by default and was run separately in release.

| Criterion | Result |
| --- | --- |
| Recall and faithfulness baseline is recorded | **Met.** `the_baseline_records_recall_and_fidelity` records recall@5 = 10/10 and recall@10 = 10/10 and verifies every result's byte range and blake3 against the corpus |
| p95 is under 150 ms on 100k | **Met.** `a_100k_corpus_searches_under_budget` indexes 100,000 chunks over 2,000 files, reopens the index and measures p95 = 55.5 ms (p50 50.3 ms, max 77.9 ms, 208 MiB) in release |
| Every result carries citation metadata | **Met.** `Citation` is a required field of `RetrievalResult`; `verify_citation` re-reads each result's file, slices the byte range and recomputes the hash in `tests/retrieval.rs` and `tests/eval.rs` |
| An embedding change creates a new index generation | **Met.** `changing_the_embedding_writes_a_new_generation_and_the_old_one_still_opens` builds two generations, proves the files differ, reopens the first and asserts a search with the other provider is `RagError::Generation` |

## 12. Limits

- The FTS expression is `OR`-of-tokens. A query that needs a phrase or an `AND`
  is more precise in the vector path, not the lexical one.
- Filters apply after candidate generation. A narrow language or path filter can
  return fewer than `limit` results even when more matching chunks exist.
- There is no index pruning or garbage collection. Old generations and deleted
  rows are reclaimed only by deleting the file.
- The NIM provider has no live integration test: the test environment has no
  key. Request shape, batching, retry, dimension checks and reordering are unit
  tested against synthetic payloads; a live call is a manual check.
- The NIM provider retries 429 and 5xx three times and then fails. It never
  falls back to the local embedder, because that would put two models' vectors
  in one generation.
- `index status` and `index search` need the exact generation on disk. There is
  no "latest generation" shortcut, by design: the caller states which embedding
  it wants.
- The local embedder is lexical. It is strong on identifiers and exact terms
  and weak on paraphrase; hybrid retrieval compensates, but a semantic-only
  query in a vocabulary the corpus does not use will still rank poorly.
- The 100k benchmark is a synthetic one-line-function corpus. It measures index
  and query cost, not answer quality.
