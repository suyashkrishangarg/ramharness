//! Embedding providers and the index generation identity.
//!
//! Retrieval is local-first. The default provider is [`HashEmbedding`], a
//! deterministic feature-hashing embedder with no model, no network and no
//! runtime cost. [`NimEmbedding`] is the opt-in remote provider; it is never a
//! fallback. If a NIM embedding call fails, the error reaches the caller and the
//! index is not written.
//!
//! An [`EmbeddingSpec`] is the identity of an index generation. Changing the
//! provider, the model, the dimension or the chunker changes
//! [`EmbeddingSpec::generation`], and an index built for one generation refuses
//! to serve another.

use std::fmt;
use std::time::Duration;

use crate::chunk::CHUNKER_VERSION;
use crate::error::RagError;

/// The local provider id.
pub const LOCAL_PROVIDER: &str = "local";
/// The local model id.
pub const LOCAL_MODEL: &str = "ramharness-hash-v1";
/// The local embedding dimension.
pub const LOCAL_DIMENSION: usize = 384;

/// The NIM provider id.
pub const NIM_PROVIDER: &str = "nim";
/// The default NIM embedding model.
pub const NIM_MODEL: &str = "nvidia/nv-embedqa-e5-v5";
/// The default NIM embedding dimension.
pub const NIM_DIMENSION: usize = 1024;

/// The on-disk schema version. A bump invalidates every generation.
pub const SCHEMA_VERSION: u32 = 1;

/// What produced an index: provider, model and dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingSpec {
    pub provider: String,
    pub model: String,
    pub dimension: usize,
}

impl EmbeddingSpec {
    pub fn new(provider: impl Into<String>, model: impl Into<String>, dimension: usize) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
            dimension,
        }
    }

    /// The local hash embedder.
    pub fn local() -> Self {
        Self::new(LOCAL_PROVIDER, LOCAL_MODEL, LOCAL_DIMENSION)
    }

    /// The default NIM embedder.
    pub fn nim() -> Self {
        Self::new(NIM_PROVIDER, NIM_MODEL, NIM_DIMENSION)
    }

    /// The index generation id.
    ///
    /// It covers everything that changes the bytes stored in the index: the
    /// provider, the model, the dimension, the chunker rules and the schema.
    pub fn generation(&self) -> String {
        let material = format!(
            "ramharness.rag\nschema={SCHEMA_VERSION}\nchunker={CHUNKER_VERSION}\nprovider={}\nmodel={}\ndimension={}",
            self.provider, self.model, self.dimension
        );
        let hash = blake3::hash(material.as_bytes()).to_hex().to_string();
        hash[..16].to_string()
    }

    /// A human-readable description used in errors and CLI output.
    pub fn describe(&self) -> String {
        format!("{}:{}:{}", self.provider, self.model, self.dimension)
    }

    /// Parses a spec from `provider:model:dimension`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(':');
        let provider = parts.next()?;
        let model = parts.next()?;
        let dimension = parts.next()?.parse().ok()?;
        if parts.next().is_some() || provider.is_empty() || model.is_empty() || dimension == 0 {
            return None;
        }
        Some(Self::new(provider, model, dimension))
    }

    pub(crate) fn validate(&self) -> Result<(), RagError> {
        if self.dimension == 0 {
            return Err(RagError::InvalidSpec(
                "the embedding dimension must be non-zero".to_string(),
            ));
        }
        if self.provider.is_empty() || self.model.is_empty() {
            return Err(RagError::InvalidSpec(
                "the provider and model must be non-empty".to_string(),
            ));
        }
        Ok(())
    }
}

impl fmt::Display for EmbeddingSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

/// A source of embeddings.
///
/// The trait is synchronous on purpose: indexing is blocking work and callers
/// run it on a blocking pool. A provider must return exactly one vector per
/// input, each with the spec's dimension, and each vector must be L2-normalized
/// so a dot product is a cosine similarity.
pub trait EmbeddingProvider {
    fn spec(&self) -> &EmbeddingSpec;

    /// Embeds documents for storage.
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, RagError>;

    /// Embeds one query.
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError>;
}

/// Normalizes a vector in place. Returns an error for a zero vector.
pub(crate) fn normalize(vector: &mut [f32], provider: &str) -> Result<(), RagError> {
    let norm = vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err(RagError::embedding(
            provider,
            "provider returned a zero or non-finite embedding",
        ));
    }
    for value in vector.iter_mut() {
        *value = (f64::from(*value) / norm) as f32;
    }
    Ok(())
}

/// A deterministic, local, model-free embedder.
///
/// Text is split into identifiers and words; each token and each adjacent token
/// pair is hashed into the vector with a signed feature hash. Term frequency is
/// damped with `1 + ln(count)` and the result is L2-normalized. The output is a
/// lexical embedding: it is strong on identifiers and exact terms and weak on
/// paraphrase, which is why hybrid retrieval also runs FTS5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashEmbedding {
    spec: EmbeddingSpec,
}

impl Default for HashEmbedding {
    fn default() -> Self {
        Self::new()
    }
}

impl HashEmbedding {
    pub fn new() -> Self {
        Self {
            spec: EmbeddingSpec::local(),
        }
    }

    pub fn with_dimension(dimension: usize) -> Self {
        Self {
            spec: EmbeddingSpec::new(LOCAL_PROVIDER, LOCAL_MODEL, dimension.max(1)),
        }
    }
}

impl EmbeddingProvider for HashEmbedding {
    fn spec(&self) -> &EmbeddingSpec {
        &self.spec
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, RagError> {
        Ok(texts.iter().map(|text| self.embed(text)).collect())
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        Ok(self.embed(text))
    }
}

impl HashEmbedding {
    fn embed(&self, text: &str) -> Vec<f32> {
        let dimension = self.spec.dimension;
        let mut vector = vec![0f32; dimension];
        let tokens = tokens(text);

        let mut counts: Vec<(&str, u32)> = Vec::new();
        for token in &tokens {
            match counts.iter_mut().find(|(seen, _)| *seen == token.as_str()) {
                Some((_, count)) => *count = count.saturating_add(1),
                None => counts.push((token.as_str(), 1)),
            }
        }

        for (feature, count) in counts {
            let weight = 1.0 + f64::from(count).ln();
            add_feature(&mut vector, feature, weight as f32);
        }

        for pair in tokens.windows(2) {
            let feature = format!("{}\u{1f}{}", pair[0], pair[1]);
            add_feature(&mut vector, &feature, 0.5);
        }

        let _ = normalize(&mut vector, LOCAL_PROVIDER);
        vector
    }
}

fn add_feature(vector: &mut [f32], feature: &str, weight: f32) {
    let digest = blake3::hash(feature.as_bytes());
    let bytes = digest.as_bytes();
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[..8]);
    let hash = u64::from_le_bytes(raw);
    let index = (hash % vector.len() as u64) as usize;
    let sign = if hash & (1 << 63) == 0 { 1.0 } else { -1.0 };
    vector[index] += sign * weight;
}

/// Splits text into lowercase word and identifier tokens.
fn tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in text.split(|character: char| !(character.is_alphanumeric() || character == '_')) {
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_lowercase();
        for part in identifier_parts(raw) {
            if part.chars().count() >= 2 {
                tokens.push(part);
            }
        }
        if tokens.last().map(String::as_str) != Some(lower.as_str()) {
            tokens.push(lower);
        }
    }
    tokens
}

/// Splits an identifier on `_` and camel-case boundaries.
fn identifier_parts(raw: &str) -> Vec<String> {
    let lower = raw.to_lowercase();
    let mut parts = Vec::new();
    for piece in lower.split('_') {
        if piece.is_empty() {
            continue;
        }
        let mut current = String::new();
        let mut previous_was_digit = false;
        for character in piece.chars() {
            let is_digit = character.is_ascii_digit();
            if is_digit != previous_was_digit && !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            current.push(character);
            previous_was_digit = is_digit;
        }
        if !current.is_empty() {
            parts.push(current);
        }
    }
    parts
}

/// Configuration for the opt-in NIM embedding provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NimConfig {
    /// The API root, for example `https://integrate.api.nvidia.com/v1`.
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub dimension: usize,
    /// Inputs per request.
    pub batch_size: usize,
    pub timeout: Duration,
}

impl NimConfig {
    /// Reads the configuration from the environment.
    ///
    /// `NIM_BASE_URL`, `NIM_API_KEY` (or `NVIDIA_API_KEY`), `NIM_EMBED_MODEL`
    /// and `NIM_EMBED_DIM`. There is no default key: an unset key is an error,
    /// not a reason to switch providers.
    pub fn from_env() -> Result<Self, RagError> {
        let api_key = std::env::var("NIM_API_KEY")
            .or_else(|_| std::env::var("NVIDIA_API_KEY"))
            .map_err(|_| {
                RagError::embedding(NIM_PROVIDER, "NIM_API_KEY or NVIDIA_API_KEY is not set")
            })?;
        // The variable can hold several keys; embedding uses the first.
        let api_key = api_key
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .find(|key| !key.is_empty())
            .unwrap_or_default()
            .to_string();
        let base_url = std::env::var("NIM_BASE_URL")
            .unwrap_or_else(|_| "https://integrate.api.nvidia.com/v1".to_string());
        let model = std::env::var("NIM_EMBED_MODEL").unwrap_or_else(|_| NIM_MODEL.to_string());
        let dimension = std::env::var("NIM_EMBED_DIM")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(NIM_DIMENSION);
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model,
            dimension,
            batch_size: 32,
            timeout: Duration::from_secs(60),
        })
    }

    pub fn spec(&self) -> EmbeddingSpec {
        EmbeddingSpec::new(NIM_PROVIDER, self.model.clone(), self.dimension)
    }
}

/// The opt-in NIM embedding provider.
#[derive(Debug)]
pub struct NimEmbedding {
    config: NimConfig,
    spec: EmbeddingSpec,
    client: reqwest::blocking::Client,
}

impl NimEmbedding {
    pub fn new(config: NimConfig) -> Result<Self, RagError> {
        if config.api_key.trim().is_empty() {
            return Err(RagError::embedding(
                NIM_PROVIDER,
                "the API key is empty; set NIM_API_KEY or NVIDIA_API_KEY",
            ));
        }
        let spec = config.spec();
        spec.validate()?;
        let client = reqwest::blocking::Client::builder()
            .timeout(config.timeout)
            .build()
            .map_err(|error| RagError::embedding(NIM_PROVIDER, error.to_string()))?;
        Ok(Self {
            config,
            spec,
            client,
        })
    }

    /// Builds the provider from the environment.
    pub fn from_env() -> Result<Self, RagError> {
        Self::new(NimConfig::from_env()?)
    }

    fn request(&self, texts: &[String], input_type: &str) -> Result<Vec<Vec<f32>>, RagError> {
        let mut embeddings = Vec::with_capacity(texts.len());
        for batch in texts.chunks(self.config.batch_size.max(1)) {
            embeddings.extend(self.request_batch(batch, input_type)?);
        }
        Ok(embeddings)
    }

    fn request_batch(&self, batch: &[String], input_type: &str) -> Result<Vec<Vec<f32>>, RagError> {
        let body = serde_json::json!({
            "model": self.config.model,
            "input": batch,
            "input_type": input_type,
            "encoding_format": "float",
        });
        let url = format!("{}/embeddings", self.config.base_url);
        let mut attempt = 0u32;
        loop {
            attempt = attempt.saturating_add(1);
            let response = self
                .client
                .post(&url)
                .bearer_auth(&self.config.api_key)
                .json(&body)
                .send();
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    if attempt >= 3 {
                        return Err(RagError::embedding(NIM_PROVIDER, error.to_string()));
                    }
                    std::thread::sleep(Duration::from_millis(250 * u64::from(attempt)));
                    continue;
                }
            };

            let status = response.status();
            if status.is_success() {
                let payload: EmbeddingResponse = response
                    .json()
                    .map_err(|error| RagError::embedding(NIM_PROVIDER, error.to_string()))?;
                return self.parse_payload(payload, batch.len());
            }

            let retryable = status.as_u16() == 429 || status.is_server_error();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .map(|seconds| Duration::from_secs(seconds.min(5)));
            let snippet = response
                .text()
                .unwrap_or_default()
                .chars()
                .take(512)
                .collect::<String>();
            if !retryable || attempt >= 3 {
                return Err(RagError::embedding(
                    NIM_PROVIDER,
                    format!("HTTP {status}: {snippet}"),
                ));
            }
            std::thread::sleep(
                retry_after.unwrap_or(Duration::from_millis(500 * u64::from(attempt))),
            );
        }
    }

    fn parse_payload(
        &self,
        payload: EmbeddingResponse,
        expected: usize,
    ) -> Result<Vec<Vec<f32>>, RagError> {
        if payload.data.len() != expected {
            return Err(RagError::embedding(
                NIM_PROVIDER,
                format!(
                    "asked for {expected} embeddings, received {}",
                    payload.data.len()
                ),
            ));
        }
        let mut data = payload.data;
        data.sort_by_key(|item| item.index);
        let mut embeddings = Vec::with_capacity(data.len());
        for mut item in data {
            if item.embedding.len() != self.spec.dimension {
                return Err(RagError::Dimension {
                    expected: self.spec.dimension,
                    actual: item.embedding.len(),
                });
            }
            normalize(&mut item.embedding, NIM_PROVIDER)?;
            embeddings.push(item.embedding);
        }
        Ok(embeddings)
    }
}

impl EmbeddingProvider for NimEmbedding {
    fn spec(&self) -> &EmbeddingSpec {
        &self.spec
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, RagError> {
        self.request(texts, "passage")
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        let mut embeddings = self.request(&[text.to_string()], "query")?;
        embeddings.pop().ok_or_else(|| {
            RagError::embedding(NIM_PROVIDER, "the endpoint returned no query embedding")
        })
    }
}

#[derive(Debug, serde::Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Debug, serde::Deserialize)]
struct EmbeddingItem {
    #[serde(default)]
    index: usize,
    embedding: Vec<f32>,
}

/// Builds the local provider.
pub fn local_provider() -> HashEmbedding {
    HashEmbedding::new()
}

/// Builds the NIM provider from the environment.
pub fn nim_provider_from_env() -> Result<NimEmbedding, RagError> {
    NimEmbedding::from_env()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn cosine(left: &[f32], right: &[f32]) -> f32 {
        left.iter().zip(right).map(|(a, b)| a * b).sum()
    }

    #[test]
    fn the_local_embedding_is_deterministic_and_normalized() {
        let provider = HashEmbedding::new();
        let first = provider
            .embed_query("parse the config file")
            .expect("first");
        let second = provider
            .embed_query("parse the config file")
            .expect("second");
        assert_eq!(first, second);
        assert_eq!(first.len(), LOCAL_DIMENSION);
        let norm = first.iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "norm {norm}");
    }

    #[test]
    fn related_text_scores_higher_than_unrelated_text() {
        let provider = HashEmbedding::new();
        let query = provider.embed_query("config parser").expect("query");
        let related = provider
            .embed_query("the parser reads the config file")
            .expect("related");
        let unrelated = provider
            .embed_query("a rendering test for the terminal widget")
            .expect("unrelated");
        assert!(cosine(&query, &related) > cosine(&query, &unrelated));
    }

    #[test]
    fn identifiers_are_split_into_parts() {
        let provider = HashEmbedding::new();
        let with_parts = provider.embed_query("parse_config_file").expect("parts");
        let with_words = provider.embed_query("parse config file").expect("words");
        assert!(cosine(&with_parts, &with_words) > 0.5);
    }

    #[test]
    fn the_generation_covers_the_spec() {
        let local = EmbeddingSpec::local();
        assert_eq!(local.generation(), EmbeddingSpec::local().generation());
        assert_ne!(local.generation(), EmbeddingSpec::nim().generation());
        assert_ne!(
            local.generation(),
            EmbeddingSpec::new(LOCAL_PROVIDER, LOCAL_MODEL, 256).generation()
        );
        assert_ne!(
            local.generation(),
            EmbeddingSpec::new(LOCAL_PROVIDER, "another-model", LOCAL_DIMENSION).generation()
        );
        assert_eq!(local.generation().len(), 16);
    }

    #[test]
    fn a_spec_round_trips_through_text() {
        let spec = EmbeddingSpec::nim();
        assert_eq!(EmbeddingSpec::parse(&spec.describe()), Some(spec));
        assert_eq!(EmbeddingSpec::parse("bad"), None);
        assert_eq!(EmbeddingSpec::parse("a:b:0"), None);
    }

    #[test]
    fn a_nim_payload_is_reordered_and_normalized() {
        let provider = NimEmbedding::new(NimConfig {
            base_url: "http://127.0.0.1:1".to_string(),
            api_key: "test".to_string(),
            model: "test-model".to_string(),
            dimension: 3,
            batch_size: 2,
            timeout: Duration::from_millis(10),
        })
        .expect("provider");
        let payload = EmbeddingResponse {
            data: vec![
                EmbeddingItem {
                    index: 1,
                    embedding: vec![0.0, 2.0, 0.0],
                },
                EmbeddingItem {
                    index: 0,
                    embedding: vec![3.0, 0.0, 0.0],
                },
            ],
        };
        let embeddings = provider.parse_payload(payload, 2).expect("payload");
        assert_eq!(embeddings[0], vec![1.0, 0.0, 0.0]);
        assert_eq!(embeddings[1], vec![0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_nim_dimension_mismatch_is_an_error() {
        let provider = NimEmbedding::new(NimConfig {
            base_url: "http://127.0.0.1:1".to_string(),
            api_key: "test".to_string(),
            model: "test-model".to_string(),
            dimension: 4,
            batch_size: 2,
            timeout: Duration::from_millis(10),
        })
        .expect("provider");
        let payload = EmbeddingResponse {
            data: vec![EmbeddingItem {
                index: 0,
                embedding: vec![1.0, 0.0],
            }],
        };
        assert!(matches!(
            provider.parse_payload(payload, 1),
            Err(RagError::Dimension { .. })
        ));
    }

    #[test]
    fn a_missing_nim_key_is_an_error_not_a_fallback() {
        // The test process does not set these; guard against a developer shell
        // that does by testing the config directly.
        let config = NimConfig {
            base_url: "http://127.0.0.1:1".to_string(),
            api_key: String::new(),
            model: NIM_MODEL.to_string(),
            dimension: NIM_DIMENSION,
            batch_size: 1,
            timeout: Duration::from_millis(10),
        };
        assert!(matches!(
            NimEmbedding::new(config),
            Err(RagError::Embedding { .. })
        ));
    }
}
