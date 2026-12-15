//! The SQLite index: schema, incremental sync and statistics.
//!
//! One database file holds one generation. The generation id is derived from the
//! embedding spec, the chunker version and the schema version, so changing the
//! embedding model writes a new file and leaves the old one intact. Retrieval
//! opens the file for its spec and refuses a mismatch instead of mixing vectors
//! from two models.
//!
//! Layout:
//!
//! - `files` — one row per indexed file with the blake3 of its bytes.
//! - `chunks` — one row per chunk with its exact byte and line range, the text,
//!   its blake3 and the full float32 embedding used for reranking.
//! - `chunks_fts` — a contentless FTS5 table keyed by chunk id for BM25.
//! - `chunks_vec` — a `vec0` table of binary-quantized embeddings. Binary
//!   quantization keeps a 100k-chunk scan far inside the latency budget; the
//!   float32 copy in `chunks` is used to rerank the candidates exactly.
//!
//! The index is a cache. It can always be deleted and rebuilt from the
//! workspace, so a sync failure never loses source.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde::Serialize;

use crate::chunk::ChunkerConfig;
use crate::chunk::chunk_source;
use crate::embed::EmbeddingProvider;
use crate::embed::EmbeddingSpec;
use crate::error::RagError;
use crate::loader::Loader;
use crate::loader::SkippedFile;
use crate::register_sqlite_vec;

/// The on-disk index schema identity.
pub const INDEX_SCHEMA: &str = "ramharness.rag.index.v1";

/// The directory, relative to a workspace root, that holds index generations.
pub const INDEX_DIR: &str = ".ramharness/index/rag";

/// How a sync runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncConfig {
    pub chunker: ChunkerConfig,
    /// Files committed per transaction.
    pub batch_files: usize,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            chunker: ChunkerConfig::default(),
            batch_files: 128,
        }
    }
}

/// What one sync changed.
#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    pub generation: String,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub scanned: usize,
    pub inserted_chunks: usize,
    pub skipped: Vec<SkippedFile>,
    pub duration_ms: u64,
}

/// Index-wide counters.
#[derive(Debug, Clone, Serialize)]
pub struct IndexStats {
    pub path: String,
    pub generation: String,
    pub provider: String,
    pub model: String,
    pub dimension: usize,
    pub files: usize,
    pub chunks: usize,
    pub source_bytes: u64,
    pub database_bytes: u64,
}

/// An open index generation.
pub struct Index {
    path: PathBuf,
    connection: Connection,
    spec: EmbeddingSpec,
    generation: String,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Index")
            .field("path", &self.path)
            .field("spec", &self.spec)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Index {
    /// The path of the index for a workspace and a spec.
    pub fn path_for(root: &Path, spec: &EmbeddingSpec) -> PathBuf {
        root.join(INDEX_DIR)
            .join(format!("{}.sqlite", spec.generation()))
    }

    /// Opens the index for a workspace and spec, creating it when missing.
    pub fn open_or_create(root: &Path, spec: &EmbeddingSpec) -> Result<Self, RagError> {
        let path = Self::path_for(root, spec);
        if path.exists() {
            let index = Self::open(&path)?;
            index.require_spec(spec)?;
            Ok(index)
        } else {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| RagError::io(parent, error))?;
                write_gitignore(parent)?;
            }
            Self::create(&path, spec)
        }
    }

    /// Opens an existing index file.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, RagError> {
        let path = path.as_ref().to_path_buf();
        register_sqlite_vec();
        let connection =
            Connection::open(&path).map_err(|error| RagError::sqlite_at(&path, error))?;
        configure(&connection)?;
        let meta = read_meta(&connection, &path)?;
        let schema = meta
            .get("schema")
            .ok_or_else(|| RagError::MissingMetadata { path: path.clone() })?;
        if schema != INDEX_SCHEMA {
            return Err(RagError::Schema {
                found: schema.clone(),
                expected: INDEX_SCHEMA.to_string(),
            });
        }
        let spec = EmbeddingSpec::new(
            meta.get("provider")
                .ok_or_else(|| RagError::MissingMetadata { path: path.clone() })?
                .clone(),
            meta.get("model")
                .ok_or_else(|| RagError::MissingMetadata { path: path.clone() })?
                .clone(),
            meta.get("dimension")
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| RagError::MissingMetadata { path: path.clone() })?,
        );
        spec.validate()?;
        let generation = meta
            .get("generation")
            .ok_or_else(|| RagError::MissingMetadata { path: path.clone() })?
            .clone();
        if generation != spec.generation() {
            return Err(RagError::Generation {
                index: generation,
                requested: spec.generation(),
            });
        }
        Ok(Self {
            path,
            connection,
            spec,
            generation,
        })
    }

    /// Creates a new index generation. Fails if the file already has content.
    pub fn create(path: impl AsRef<Path>, spec: &EmbeddingSpec) -> Result<Self, RagError> {
        spec.validate()?;
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| RagError::io(parent, error))?;
        }
        register_sqlite_vec();
        let connection =
            Connection::open(&path).map_err(|error| RagError::sqlite_at(&path, error))?;
        configure(&connection)?;
        create_schema(&connection, spec.dimension)?;
        let generation = spec.generation();
        let transaction = connection.unchecked_transaction()?;
        for (key, value) in [
            ("schema", INDEX_SCHEMA.to_string()),
            ("generation", generation.clone()),
            ("provider", spec.provider.clone()),
            ("model", spec.model.clone()),
            ("dimension", spec.dimension.to_string()),
            ("created_at", now_seconds().to_string()),
        ] {
            transaction.execute(
                "insert or replace into meta(key, value) values (?1, ?2)",
                params![key, value],
            )?;
        }
        transaction.commit()?;
        Ok(Self {
            path,
            connection,
            spec: spec.clone(),
            generation,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn generation(&self) -> &str {
        &self.generation
    }

    pub fn spec(&self) -> &EmbeddingSpec {
        &self.spec
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }

    fn require_spec(&self, spec: &EmbeddingSpec) -> Result<(), RagError> {
        if &self.spec == spec {
            Ok(())
        } else {
            Err(RagError::Generation {
                index: self.generation.clone(),
                requested: spec.generation(),
            })
        }
    }

    /// Brings the index in line with the workspace.
    ///
    /// Unchanged files are skipped by content hash. Changed and new files are
    /// re-chunked and re-embedded; deleted files are removed. A file is
    /// committed in one transaction, so a crash leaves either the old or the new
    /// version of that file, never a partial one.
    pub fn sync(
        &mut self,
        loader: &Loader,
        provider: &dyn EmbeddingProvider,
        config: SyncConfig,
    ) -> Result<SyncReport, RagError> {
        self.require_spec(provider.spec())?;
        let started = Instant::now();
        let report = loader.scan()?;

        let mut existing = BTreeMap::new();
        {
            let mut statement = self
                .connection
                .prepare("select path, hash, id from files order by path")?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (path, hash, id) = row?;
                existing.insert(path, (hash, id));
            }
        }

        let scanned: BTreeMap<&str, &crate::loader::SourceFile> = report
            .files
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();

        let removed: Vec<(String, i64)> = existing
            .iter()
            .filter(|(path, _)| !scanned.contains_key(path.as_str()))
            .map(|(path, (_, id))| (path.clone(), *id))
            .collect();
        if !removed.is_empty() {
            let transaction = self.connection.transaction()?;
            for (_, id) in &removed {
                delete_file_rows(&transaction, *id)?;
            }
            transaction.commit()?;
        }

        let mut sync_report = SyncReport {
            generation: self.generation.clone(),
            added: 0,
            updated: 0,
            removed: removed.len(),
            unchanged: 0,
            scanned: report.files.len(),
            inserted_chunks: 0,
            skipped: report.skipped.clone(),
            duration_ms: 0,
        };

        let mut pending: Vec<&crate::loader::SourceFile> = Vec::new();
        for file in &report.files {
            match existing.get(&file.path) {
                Some((hash, _)) if hash == &file.hash => sync_report.unchanged += 1,
                Some(_) => pending.push(file),
                None => pending.push(file),
            }
        }

        let batch_size = config.batch_files.max(1);
        for batch in pending.chunks(batch_size) {
            let mut prepared = Vec::with_capacity(batch.len());
            for file in batch {
                let text = match loader.read(&file.path) {
                    Ok(text) => text,
                    Err(_) => {
                        sync_report.skipped.push(SkippedFile {
                            path: file.path.clone(),
                            reason: crate::loader::SkipReason::Unreadable {
                                message: "the file changed or became unreadable".to_string(),
                            },
                        });
                        continue;
                    }
                };
                let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
                let chunks = chunk_source(&file.path, &text, file.language, config.chunker)?;
                if chunks.is_empty() {
                    continue;
                }
                let texts: Vec<String> = chunks.iter().map(|chunk| chunk.text.clone()).collect();
                let embeddings = provider.embed_documents(&texts)?;
                if embeddings.len() != chunks.len() {
                    return Err(RagError::embedding(
                        provider.spec().provider.clone(),
                        format!(
                            "asked for {} embeddings, received {}",
                            chunks.len(),
                            embeddings.len()
                        ),
                    ));
                }
                for embedding in &embeddings {
                    if embedding.len() != self.spec.dimension {
                        return Err(RagError::Dimension {
                            expected: self.spec.dimension,
                            actual: embedding.len(),
                        });
                    }
                }
                prepared.push((file, hash, chunks, embeddings));
            }

            if prepared.is_empty() {
                continue;
            }

            let transaction = self.connection.transaction()?;
            for (file, hash, chunks, embeddings) in prepared {
                if let Some((_, id)) = existing.get(&file.path) {
                    delete_file_rows(&transaction, *id)?;
                }
                transaction.execute(
                    "insert into files(path, hash, bytes, language, chunks, indexed_at)
                     values (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        file.path,
                        hash,
                        file.bytes as i64,
                        file.language.as_str(),
                        chunks.len() as i64,
                        now_seconds() as i64,
                    ],
                )?;
                let file_id = transaction.last_insert_rowid();
                for (chunk, embedding) in chunks.iter().zip(embeddings.iter()) {
                    transaction.execute(
                        "insert into chunks(
                            file_id, ordinal, start_line, end_line, start_byte, end_byte,
                            hash, text, embedding
                         ) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            file_id,
                            chunk.ordinal as i64,
                            chunk.start_line as i64,
                            chunk.end_line as i64,
                            chunk.start_byte as i64,
                            chunk.end_byte as i64,
                            chunk.hash,
                            chunk.text,
                            float_blob(embedding),
                        ],
                    )?;
                    let chunk_id = transaction.last_insert_rowid();
                    transaction.execute(
                        "insert into chunks_fts(rowid, text) values (?1, ?2)",
                        params![chunk_id, chunk.text],
                    )?;
                    transaction.execute(
                        "insert into chunks_vec(chunk_id, embedding) values (?1, vec_bit(?2))",
                        params![chunk_id, pack_bits(embedding)],
                    )?;
                }
                if existing.contains_key(&file.path) {
                    sync_report.updated += 1;
                } else {
                    sync_report.added += 1;
                }
                sync_report.inserted_chunks += chunks.len();
            }
            transaction.commit()?;
        }

        sync_report.duration_ms = started.elapsed().as_millis() as u64;
        // Fold the WAL back into the main database before returning. Queries
        // read the main file through mmap; a build that leaves a large WAL
        // behind makes every search traverse the WAL index instead. A busy
        // checkpoint means another reader is active, which is harmless.
        let _checkpoint: rusqlite::Result<()> =
            self.connection
                .query_row("pragma wal_checkpoint(truncate)", [], |_| Ok(()));
        Ok(sync_report)
    }

    /// Counters and sizes.
    pub fn stats(&self) -> Result<IndexStats, RagError> {
        let (files, source_bytes) = self.connection.query_row(
            "select count(*), coalesce(sum(bytes), 0) from files",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?;
        let chunks: i64 = self
            .connection
            .query_row("select count(*) from chunks", [], |row| row.get(0))?;
        let database_bytes = std::fs::metadata(&self.path)
            .map(|meta| meta.len())
            .unwrap_or(0);
        Ok(IndexStats {
            path: self.path.to_string_lossy().to_string(),
            generation: self.generation.clone(),
            provider: self.spec.provider.clone(),
            model: self.spec.model.clone(),
            dimension: self.spec.dimension,
            files: files as usize,
            chunks: chunks as usize,
            source_bytes: source_bytes as u64,
            database_bytes,
        })
    }

    /// The indexed file record, used by tests and diagnostics.
    pub fn file_hash(&self, path: &str) -> Result<Option<String>, RagError> {
        let hash = self
            .connection
            .query_row("select hash from files where path = ?1", [path], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(hash)
    }
}

fn configure(connection: &Connection) -> Result<(), RagError> {
    connection.execute_batch(
        "pragma journal_mode = wal;
         pragma synchronous = normal;
         pragma temp_store = memory;
         pragma foreign_keys = on;
         -- Keep the chunk and vector pages resident: a 100k-chunk index is
         -- ~200 MiB and the default 2 MiB page cache makes every query hit disk.
         pragma cache_size = -65536;
         pragma mmap_size = 268435456;",
    )?;
    Ok(())
}

fn create_schema(connection: &Connection, dimension: usize) -> Result<(), RagError> {
    let dimension = dimension.max(1);
    connection.execute_batch(&format!(
        "create table if not exists meta(
            key text primary key,
            value text not null
         ) without rowid;
         create table if not exists files(
            id integer primary key,
            path text not null unique,
            hash text not null,
            bytes integer not null,
            language text not null,
            chunks integer not null,
            indexed_at integer not null
         );
         create table if not exists chunks(
            id integer primary key,
            file_id integer not null references files(id) on delete cascade,
            ordinal integer not null,
            start_line integer not null,
            end_line integer not null,
            start_byte integer not null,
            end_byte integer not null,
            hash text not null,
            text text not null,
            embedding blob not null,
            unique(file_id, ordinal)
         );
         create index if not exists chunks_file on chunks(file_id);
         create virtual table if not exists chunks_fts using fts5(text, content='');
         create virtual table if not exists chunks_vec
            using vec0(chunk_id integer primary key, embedding bit[{dimension}]);"
    ))?;
    Ok(())
}

fn read_meta(connection: &Connection, path: &Path) -> Result<BTreeMap<String, String>, RagError> {
    let mut statement = connection.prepare("select key, value from meta")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut meta = BTreeMap::new();
    for row in rows {
        let (key, value) = row?;
        meta.insert(key, value);
    }
    if meta.is_empty() {
        return Err(RagError::MissingMetadata {
            path: path.to_path_buf(),
        });
    }
    Ok(meta)
}

fn delete_file_rows(transaction: &rusqlite::Transaction<'_>, file_id: i64) -> Result<(), RagError> {
    let chunks: Vec<(i64, String)> = {
        let mut statement =
            transaction.prepare("select id, text from chunks where file_id = ?1")?;
        let rows = statement.query_map([file_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (chunk_id, text) in chunks {
        transaction.execute(
            "insert into chunks_fts(chunks_fts, rowid, text) values ('delete', ?1, ?2)",
            params![chunk_id, text],
        )?;
        transaction.execute(
            "delete from chunks_vec where chunk_id = ?1",
            params![chunk_id],
        )?;
    }
    transaction.execute("delete from chunks where file_id = ?1", [file_id])?;
    transaction.execute("delete from files where id = ?1", [file_id])?;
    Ok(())
}

/// Serializes a float32 vector as little-endian bytes.
pub(crate) fn float_blob(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Reads a little-endian float32 vector.
pub(crate) fn float_from_blob(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

/// Binary-quantizes a vector: one bit per dimension, set when the value is
/// positive. The sign is the only information the candidate scan needs; the
/// float32 copy in `chunks` reranks the candidates exactly.
pub(crate) fn pack_bits(vector: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0u8; vector.len().div_ceil(8)];
    for (index, value) in vector.iter().enumerate() {
        if *value > 0.0 {
            bytes[index / 8] |= 1 << (index % 8);
        }
    }
    bytes
}

fn write_gitignore(directory: &Path) -> Result<(), RagError> {
    let path = directory.join(".gitignore");
    if path.exists() {
        return Ok(());
    }
    std::fs::write(&path, "*\n!.gitignore\n").map_err(|error| RagError::io(&path, error))
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// A no-op provider used to prove that opening an index does not need a model.
#[cfg(test)]
pub(crate) struct FixedEmbedding {
    spec: EmbeddingSpec,
    dimension: usize,
}

#[cfg(test)]
impl FixedEmbedding {
    pub(crate) fn new(dimension: usize) -> Self {
        Self {
            spec: EmbeddingSpec::new("test", "fixed", dimension),
            dimension,
        }
    }
}

#[cfg(test)]
impl EmbeddingProvider for FixedEmbedding {
    fn spec(&self) -> &EmbeddingSpec {
        &self.spec
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, RagError> {
        texts
            .iter()
            .map(|text| {
                let mut vector = vec![0f32; self.dimension];
                for (index, byte) in text.bytes().enumerate() {
                    vector[index % self.dimension] += f32::from(byte);
                }
                crate::embed::normalize(&mut vector, "test")?;
                Ok(vector)
            })
            .collect::<Result<Vec<_>, RagError>>()
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        let mut vectors = self.embed_documents(&[text.to_string()])?;
        vectors
            .pop()
            .ok_or_else(|| RagError::embedding("test", "no vector"))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::chunk::Language;

    fn workspace(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("root");
        for (path, text) in files {
            let target = root.path().join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("parent");
            }
            std::fs::write(target, text).expect("write");
        }
        root
    }

    #[test]
    fn a_sync_indexes_new_files_and_reuses_unchanged_ones() {
        let root = workspace(&[
            ("src/lib.rs", "fn alpha() {}\nfn beta() {}\n"),
            ("README.md", "# ramharness\n\nhybrid retrieval\n"),
        ]);
        let spec = EmbeddingSpec::new("test", "fixed", 8);
        let path = root.path().join("index.sqlite");
        let mut index = Index::create(&path, &spec).expect("create");
        let provider = FixedEmbedding::new(8);
        let loader = Loader::new(root.path());

        let first = index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("first sync");
        assert_eq!(first.added, 2);
        assert_eq!(first.updated, 0);
        assert!(first.inserted_chunks >= 2);

        let second = index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("second sync");
        assert_eq!(second.added, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.unchanged, 2);
        assert_eq!(second.inserted_chunks, 0);
    }

    #[test]
    fn a_changed_file_replaces_its_chunks_and_a_deleted_file_disappears() {
        let root = workspace(&[("src/lib.rs", "fn alpha() {}\n")]);
        let spec = EmbeddingSpec::new("test", "fixed", 8);
        let mut index = Index::create(root.path().join("index.sqlite"), &spec).expect("create");
        let provider = FixedEmbedding::new(8);
        let loader = Loader::new(root.path());
        index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("first");

        std::fs::write(
            root.path().join("src/lib.rs"),
            "fn alpha() {}\nfn gamma() {}\n",
        )
        .expect("rewrite");
        let second = index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("second");
        assert_eq!(second.updated, 1);
        assert_eq!(second.added, 0);

        std::fs::remove_file(root.path().join("src/lib.rs")).expect("remove");
        let third = index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("third");
        assert_eq!(third.removed, 1);
        let stats = index.stats().expect("stats");
        assert_eq!(stats.files, 0);
        assert_eq!(stats.chunks, 0);
    }

    #[test]
    fn a_generation_mismatch_is_refused() {
        let root = workspace(&[("a.rs", "fn a() {}\n")]);
        let spec = EmbeddingSpec::new("test", "fixed", 8);
        let mut index = Index::create(root.path().join("index.sqlite"), &spec).expect("create");
        let other = EmbeddingSpec::new("test", "fixed", 16);
        let provider = FixedEmbedding::new(16);
        let loader = Loader::new(root.path());
        assert!(matches!(
            index.sync(&loader, &provider, SyncConfig::default()),
            Err(RagError::Generation { .. })
        ));
        let reopened = Index::open(index.path()).expect("open");
        assert_eq!(reopened.generation(), spec.generation());
        assert_ne!(spec.generation(), other.generation());
    }

    #[test]
    fn the_meta_round_trips_through_reopen() {
        let root = workspace(&[("a.rs", "fn a() {}\n")]);
        let spec = EmbeddingSpec::local();
        let index = Index::create(root.path().join("index.sqlite"), &spec).expect("create");
        let path = index.path().to_path_buf();
        drop(index);
        let reopened = Index::open(&path).expect("open");
        assert_eq!(reopened.spec(), &spec);
        assert_eq!(reopened.generation(), spec.generation());
    }

    #[test]
    fn the_bit_packing_is_little_endian_by_dimension() {
        let packed = pack_bits(&[1.0, -1.0, 1.0, 0.0, -0.5, 2.0, -2.0, 0.1, -0.1]);
        assert_eq!(packed, vec![0b1010_0101, 0b0000_0000]);
        assert_eq!(float_from_blob(&float_blob(&[1.5, -2.0])), vec![1.5, -2.0]);
    }

    #[test]
    fn the_index_path_is_derived_from_the_generation() {
        let root = Path::new("C:/workspace");
        let spec = EmbeddingSpec::local();
        let path = Index::path_for(root, &spec);
        assert!(path.ends_with(format!("{}.sqlite", spec.generation())));
        assert!(path.to_string_lossy().contains("ramharness"));
    }

    #[test]
    fn a_file_over_the_loader_limit_is_reported() {
        let root = workspace(&[("big.txt", &"a".repeat(100))]);
        let spec = EmbeddingSpec::new("test", "fixed", 8);
        let mut index = Index::create(root.path().join("index.sqlite"), &spec).expect("create");
        let provider = FixedEmbedding::new(8);
        let loader = Loader::new(root.path()).with_max_file_bytes(10);
        let report = index
            .sync(&loader, &provider, SyncConfig::default())
            .expect("sync");
        assert_eq!(report.added, 0);
        // The index file itself sits in this root, so filter to the file under
        // test; production indexes live under the reserved `.ramharness` directory.
        let big = report
            .skipped
            .iter()
            .find(|file| file.path == "big.txt")
            .expect("big.txt skipped");
        assert_eq!(big.reason.as_str(), "too-large");
        let _ = Language::Text;
    }
}
