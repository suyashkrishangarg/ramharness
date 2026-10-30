//! Hybrid retrieval with citations.
//!
//! Two independent candidate generators run for every query:
//!
//! 1. BM25 over the FTS5 table, which is exact on identifiers and rare terms.
//! 2. A binary-quantized nearest-neighbour scan over `chunks_vec`, which is
//!    fuzzy and cheap. The top candidates are reranked with the exact float32
//!    embedding stored in `chunks`.
//!
//! The two ranked lists are fused with reciprocal rank fusion (RRF, `k = 60`),
//! which needs no score calibration between BM25 and cosine. Fusion is followed
//! by a deterministic tie-break, so the same index and query always produce the
//! same order.
//!
//! Every result carries a [`Citation`] whose byte range is verifiable: reading
//! `path` and slicing `start_byte..end_byte` yields the result text, and hashing
//! that slice yields `hash`. The citation also names the index generation, so a
//! result can never be attributed to a different embedding model.

use std::collections::HashMap;

use rusqlite::params;
use rusqlite::params_from_iter;
use serde::Serialize;

use crate::chunk::Language;
use crate::embed::EmbeddingProvider;
use crate::error::RagError;
use crate::index::Index;
use crate::index::float_from_blob;
use crate::index::pack_bits;

/// The reciprocal-rank-fusion constant. 60 is the value from the original RRF
/// paper and the common default.
pub const RRF_K: f64 = 60.0;

/// The default number of candidates each generator contributes.
pub const DEFAULT_CANDIDATES: usize = 128;

/// The largest accepted candidate count. It bounds the rerank work per query.
pub const MAX_CANDIDATES: usize = 1_024;

/// The default number of results.
pub const DEFAULT_LIMIT: usize = 10;

/// The largest accepted result count.
pub const MAX_LIMIT: usize = 100;

/// How to search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOptions {
    /// Results to return, clamped to `1..=MAX_LIMIT`.
    pub limit: usize,
    /// Candidates per generator, clamped to `8..=MAX_CANDIDATES`.
    pub candidates: usize,
    /// Restrict to these languages. Empty means every language.
    pub languages: Vec<Language>,
    /// Restrict to paths starting with this prefix, `/`-separated.
    pub path_prefix: Option<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIMIT,
            candidates: DEFAULT_CANDIDATES,
            languages: Vec::new(),
            path_prefix: None,
        }
    }
}

impl SearchOptions {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    fn normalized(&self) -> Self {
        Self {
            limit: self.limit.clamp(1, MAX_LIMIT),
            candidates: self.candidates.clamp(8, MAX_CANDIDATES),
            languages: self.languages.clone(),
            path_prefix: self
                .path_prefix
                .as_deref()
                .map(|prefix| prefix.trim().trim_start_matches("./").replace('\\', "/"))
                .filter(|prefix| !prefix.is_empty()),
        }
    }

    fn matches(&self, path: &str, language: Language) -> bool {
        if !self.languages.is_empty() && !self.languages.contains(&language) {
            return false;
        }
        match &self.path_prefix {
            Some(prefix) => path.starts_with(prefix.as_str()),
            None => true,
        }
    }
}

/// Where a result came from, with enough detail to verify it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Citation {
    /// A stable locator: `path#L{start}-L{end}`.
    pub source: String,
    /// Path relative to the workspace root, `/`-separated.
    pub path: String,
    /// One-based first line, inclusive.
    pub start_line: usize,
    /// One-based last line, inclusive.
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    /// blake3 of the cited text, hex encoded.
    pub hash: String,
    /// The index generation the result came from.
    pub generation: String,
}

/// One retrieved chunk.
#[derive(Debug, Clone, Serialize)]
pub struct RetrievalResult {
    pub citation: Citation,
    /// The fused RRF score. Higher is better; it is not a probability.
    pub score: f64,
    /// The BM25 score, when the chunk appeared in the lexical list. FTS5
    /// returns lower (more negative) values for better matches.
    pub bm25: Option<f64>,
    /// The exact cosine similarity, when the chunk appeared in the vector list.
    pub vector_score: Option<f32>,
    pub text: String,
    pub language: Language,
}

impl RetrievalResult {
    /// The number of tokens the cited text is estimated to occupy.
    pub fn tokens(&self) -> u64 {
        crate::estimate_tokens(&self.text)
    }
}

/// One chunk row loaded for ranking.
struct Candidate {
    id: i64,
    path: String,
    language: Language,
    start_line: usize,
    end_line: usize,
    start_byte: usize,
    end_byte: usize,
    hash: String,
    text: String,
    embedding: Vec<f32>,
}

impl Index {
    /// Runs one hybrid query against this index.
    ///
    /// The provider must match the index generation. A mismatched provider is an
    /// error, never a silent mix of two embedding models.
    pub fn search(
        &self,
        provider: &dyn EmbeddingProvider,
        query: &str,
        options: &SearchOptions,
    ) -> Result<Vec<RetrievalResult>, RagError> {
        if provider.spec() != self.spec() {
            return Err(RagError::Generation {
                index: self.generation().to_string(),
                requested: provider.spec().generation(),
            });
        }
        let query = query.trim();
        if query.is_empty() {
            return Err(RagError::InvalidQuery(
                "the query is empty after trimming".to_string(),
            ));
        }
        let options = options.normalized();

        let mut vector = provider.embed_query(query)?;
        if vector.len() != self.spec().dimension {
            return Err(RagError::Dimension {
                expected: self.spec().dimension,
                actual: vector.len(),
            });
        }
        crate::embed::normalize(&mut vector, &provider.spec().provider)?;

        let lexical = self.lexical_candidates(query, options.candidates)?;
        let semantic = self.vector_candidates(&vector, options.candidates)?;

        let mut ids: Vec<i64> = lexical
            .iter()
            .map(|(id, _)| *id)
            .chain(semantic.iter().map(|(id, _)| *id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut candidates: HashMap<i64, Candidate> = self
            .load_candidates(&ids)?
            .into_iter()
            .filter(|candidate| options.matches(&candidate.path, candidate.language))
            .map(|candidate| (candidate.id, candidate))
            .collect();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        // Exact rerank of the vector candidates.
        let mut semantic: Vec<(i64, f32)> = semantic
            .into_iter()
            .filter_map(|(id, _)| {
                candidates
                    .get(&id)
                    .map(|candidate| (id, cosine(&vector, &candidate.embedding)))
            })
            .collect();
        semantic.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        semantic.truncate(options.candidates);

        // Keep the lexical order, which is already BM25-best-first, and drop
        // candidates the filters removed.
        let lexical: Vec<(i64, f64)> = lexical
            .into_iter()
            .filter(|(id, _)| candidates.contains_key(id))
            .take(options.candidates)
            .collect();

        let mut fused: HashMap<i64, Fused> = HashMap::new();
        for (rank, (id, bm25)) in lexical.iter().enumerate() {
            let entry = fused.entry(*id).or_default();
            entry.score += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.bm25 = Some(*bm25);
        }
        for (rank, (id, similarity)) in semantic.iter().enumerate() {
            let entry = fused.entry(*id).or_default();
            entry.score += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.vector_score = Some(*similarity);
        }

        let mut ranked: Vec<(i64, Fused)> = fused.into_iter().collect();
        ranked.sort_by(|(left_id, left), (right_id, right)| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| {
                    let left_vector = left.vector_score.unwrap_or(f32::NEG_INFINITY);
                    let right_vector = right.vector_score.unwrap_or(f32::NEG_INFINITY);
                    right_vector.total_cmp(&left_vector)
                })
                .then_with(|| {
                    let left_candidate = candidates.get(left_id);
                    let right_candidate = candidates.get(right_id);
                    match (left_candidate, right_candidate) {
                        (Some(left), Some(right)) => left
                            .path
                            .cmp(&right.path)
                            .then_with(|| left.start_byte.cmp(&right.start_byte)),
                        _ => left_id.cmp(right_id),
                    }
                })
        });
        ranked.truncate(options.limit);

        let generation = self.generation().to_string();
        let mut results = Vec::with_capacity(ranked.len());
        for (id, fused) in ranked {
            let Some(candidate) = candidates.remove(&id) else {
                continue;
            };
            results.push(RetrievalResult {
                citation: Citation {
                    source: format!(
                        "{}#L{}-L{}",
                        candidate.path, candidate.start_line, candidate.end_line
                    ),
                    path: candidate.path,
                    start_line: candidate.start_line,
                    end_line: candidate.end_line,
                    start_byte: candidate.start_byte,
                    end_byte: candidate.end_byte,
                    hash: candidate.hash,
                    generation: generation.clone(),
                },
                score: fused.score,
                bm25: fused.bm25,
                vector_score: fused.vector_score,
                text: candidate.text,
                language: candidate.language,
            });
        }
        Ok(results)
    }

    /// BM25 candidates, best first.
    fn lexical_candidates(&self, query: &str, limit: usize) -> Result<Vec<(i64, f64)>, RagError> {
        let Some(expression) = fts_expression(query) else {
            return Ok(Vec::new());
        };
        let mut statement = self.connection().prepare(
            "select rowid, bm25(chunks_fts)
             from chunks_fts
             where chunks_fts match ?1
             order by bm25(chunks_fts)
             limit ?2",
        )?;
        let rows = statement.query_map(params![expression, limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Binary-quantized nearest neighbours, nearest first.
    fn vector_candidates(&self, query: &[f32], limit: usize) -> Result<Vec<(i64, f64)>, RagError> {
        let packed = pack_bits(query);
        // `k` is an integer literal because sqlite-vec parses it as a plan
        // hint, not as a bound value. `limit` is clamped and never user text.
        let sql = format!(
            "select chunk_id, distance
             from chunks_vec
             where embedding match vec_bit(?1) and k = {limit}"
        );
        let mut statement = self.connection().prepare(&sql)?;
        let rows = statement.query_map([packed], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Loads chunk rows with their file metadata.
    fn load_candidates(&self, ids: &[i64]) -> Result<Vec<Candidate>, RagError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=ids.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "select c.id, f.path, f.language, c.start_line, c.end_line,
                    c.start_byte, c.end_byte, c.hash, c.text, c.embedding
             from chunks c
             join files f on f.id = c.file_id
             where c.id in ({placeholders})"
        );
        let mut statement = self.connection().prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(ids.iter()), |row| {
            Ok(Candidate {
                id: row.get(0)?,
                path: row.get(1)?,
                language: Language::from_name(&row.get::<_, String>(2)?).unwrap_or(Language::Text),
                start_line: row.get::<_, i64>(3)? as usize,
                end_line: row.get::<_, i64>(4)? as usize,
                start_byte: row.get::<_, i64>(5)? as usize,
                end_byte: row.get::<_, i64>(6)? as usize,
                hash: row.get(7)?,
                text: row.get(8)?,
                embedding: float_from_blob(&row.get::<_, Vec<u8>>(9)?),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

/// One fused score and the per-generator evidence.
#[derive(Debug, Default, Clone, Copy)]
struct Fused {
    score: f64,
    bm25: Option<f64>,
    vector_score: Option<f32>,
}

/// Builds an FTS5 MATCH expression from a natural-language query.
///
/// Tokens are lowercased and deduplicated, and every token becomes a quoted
/// phrase joined with `OR`. The tokenizer splits on anything that is not
/// alphanumeric, which matches FTS5's `unicode61` treatment of punctuation and
/// underscores.
pub fn fts_expression(query: &str) -> Option<String> {
    let mut tokens: Vec<String> = Vec::new();
    for raw in query.split(|character: char| !character.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let token = raw.to_lowercase();
        if tokens.contains(&token) {
            continue;
        }
        tokens.push(token);
        if tokens.len() >= 32 {
            break;
        }
    }
    if tokens.is_empty() {
        return None;
    }
    Some(
        tokens
            .iter()
            .map(|token| format!("\"{}\"", token.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

/// Exact cosine similarity between two vectors of equal length.
fn cosine(left: &[f32], right: &[f32]) -> f32 {
    let mut dot = 0.0f64;
    let mut left_norm = 0.0f64;
    let mut right_norm = 0.0f64;
    for (a, b) in left.iter().zip(right.iter()) {
        let a = f64::from(*a);
        let b = f64::from(*b);
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    if left_norm == 0.0 || right_norm == 0.0 {
        return 0.0;
    }
    (dot / (left_norm.sqrt() * right_norm.sqrt())) as f32
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_query_becomes_a_quoted_or_expression() {
        assert_eq!(
            fts_expression("Parse the config-file, parse CONFIG"),
            Some("\"parse\" OR \"the\" OR \"config\" OR \"file\"".to_string())
        );
        assert_eq!(fts_expression("   ...   "), None);
        assert_eq!(fts_expression(""), None);
    }

    #[test]
    fn the_expression_is_bounded() {
        let query = (0..100)
            .map(|index| format!("token{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        let expression = fts_expression(&query).expect("expression");
        assert_eq!(expression.matches(" OR ").count(), 31);
    }

    #[test]
    fn cosine_is_scale_invariant_and_bounded() {
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[0.0, 1.0])).abs() < 1e-6);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert!((cosine(&[1.0, 1.0], &[1.0, 0.0]) - 0.707_106_77).abs() < 1e-5);
    }

    #[test]
    fn options_clamp_and_normalize() {
        let options = SearchOptions {
            limit: 0,
            candidates: 1,
            languages: vec![Language::Rust],
            path_prefix: Some("./src\\".to_string()),
        }
        .normalized();
        assert_eq!(options.limit, 1);
        assert_eq!(options.candidates, 8);
        assert_eq!(options.path_prefix.as_deref(), Some("src/"));

        let options = SearchOptions {
            limit: 10_000,
            candidates: 10_000,
            languages: Vec::new(),
            path_prefix: Some("   ".to_string()),
        }
        .normalized();
        assert_eq!(options.limit, MAX_LIMIT);
        assert_eq!(options.candidates, MAX_CANDIDATES);
        assert_eq!(options.path_prefix, None);
    }

    #[test]
    fn filters_apply_to_language_and_prefix() {
        let options = SearchOptions {
            languages: vec![Language::Rust],
            path_prefix: Some("engine/".to_string()),
            ..SearchOptions::default()
        };
        assert!(options.matches("engine/src/lib.rs", Language::Rust));
        assert!(!options.matches("engine/src/lib.rs", Language::Python));
        assert!(!options.matches("docs/rag.md", Language::Rust));

        let options = SearchOptions::default();
        assert!(options.matches("anything.txt", Language::Text));
    }

    #[test]
    fn fusion_prefers_a_document_found_by_both_generators() {
        // A document ranked third by both lists beats one ranked first by a
        // single list.
        let both = 1.0 / (RRF_K + 3.0) + 1.0 / (RRF_K + 3.0);
        let single = 1.0 / (RRF_K + 1.0);
        assert!(both > single);
    }

    #[test]
    fn an_empty_query_is_rejected_before_embedding() {
        let spec = crate::embed::EmbeddingSpec::local();
        let root = tempfile::tempdir().expect("root");
        let index = Index::create(root.path().join("index.sqlite"), &spec).expect("create");
        let provider = crate::embed::HashEmbedding::new();
        assert!(matches!(
            index.search(&provider, "   ", &SearchOptions::default()),
            Err(RagError::InvalidQuery(_))
        ));
    }

    #[test]
    fn a_provider_from_another_generation_is_rejected() {
        let root = tempfile::tempdir().expect("root");
        let index = Index::create(
            root.path().join("index.sqlite"),
            &crate::embed::EmbeddingSpec::local(),
        )
        .expect("create");
        let provider = crate::embed::HashEmbedding::with_dimension(256);
        assert!(matches!(
            index.search(&provider, "query", &SearchOptions::default()),
            Err(RagError::Generation { .. })
        ));
    }
}
