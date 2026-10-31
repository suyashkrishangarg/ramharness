//! BLAKE3 content-addressed blob storage for large payloads.
//!
//! A payload whose serialized JSON exceeds [`DEFAULT_BLOB_THRESHOLD_BYTES`]
//! (8 KB) is written here instead of inline in the log. The log then carries a
//! marker plus a [`BlobRef`], and replay resolves it through the store.
//!
//! Layout: `<session dir>/blobs/<first two hex chars>/<full hex>`. Sharding
//! keeps directory sizes sane, and content addressing deduplicates repeated
//! tool output within a session.

use crate::EventLogError;
use blake3::Hasher;
use serde::Deserialize;
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

/// Key used in an offloaded payload to point at the blob store.
pub const BLOB_MARKER_KEY: &str = "$blob";

/// Reference to one stored blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRef {
    /// Lowercase hex BLAKE3 hash of the stored bytes.
    pub blake3: String,
    /// Byte length of the stored bytes.
    pub size: u64,
}

/// A content-addressed blob directory.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    /// Opens (creating if needed) a blob store rooted at `root`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, EventLogError> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, hash: &str) -> PathBuf {
        let shard = hash.get(..2).unwrap_or(hash);
        self.root.join(shard).join(hash)
    }

    /// Stores bytes and returns their reference. Existing identical bytes are
    /// not rewritten (content addressing deduplicates).
    pub fn put(&self, bytes: &[u8]) -> Result<BlobRef, EventLogError> {
        let mut hasher = Hasher::new();
        hasher.update(bytes);
        let hash = hasher.finalize().to_hex().to_string();
        let blob = BlobRef {
            blake3: hash.clone(),
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        };

        let path = self.path_for(&hash);
        if path.exists() {
            return Ok(blob);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        // Write to a temporary sibling, fsync, then rename: a crash never
        // leaves a partial blob under its final content hash.
        let temp = path.with_extension("tmp");
        {
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(bytes)?;
            file.sync_data()?;
        }
        if let Err(err) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            // A concurrent writer may have stored the same content first.
            if path.exists() {
                return Ok(blob);
            }
            return Err(err.into());
        }
        Ok(blob)
    }

    /// Reads a blob back, verifying its size against the reference.
    pub fn get(&self, blob: &BlobRef) -> Result<Vec<u8>, EventLogError> {
        let path = self.path_for(&blob.blake3);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(EventLogError::BlobMissing {
                    hash: blob.blake3.clone(),
                });
            }
            Err(err) => return Err(err.into()),
        };
        let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if actual != blob.size {
            return Err(EventLogError::BlobSizeMismatch {
                hash: blob.blake3.clone(),
                expected: blob.size,
                actual,
            });
        }
        Ok(bytes)
    }

    /// Deletes a specific blob file if present.
    pub fn delete(&self, blob: &BlobRef) -> Result<bool, EventLogError> {
        let path = self.path_for(&blob.blake3);
        if path.exists() {
            std::fs::remove_file(&path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Deletes the entire blob store directory.
    pub fn purge(&self) -> Result<(), EventLogError> {
        if self.root.exists() {
            std::fs::remove_dir_all(&self.root)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn put_and_get_round_trip_and_deduplicate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = BlobStore::open(dir.path()).expect("open store");

        let bytes = vec![7u8; 10 * 1024];
        let first = store.put(&bytes).expect("put");
        let second = store.put(&bytes).expect("put again");
        assert_eq!(first, second, "content addressing must deduplicate");
        assert_eq!(first.size, 10 * 1024);
        assert_eq!(first.blake3.len(), 64);
        assert_eq!(store.get(&first).expect("get"), bytes);
    }

    #[test]
    fn a_missing_blob_is_reported_with_its_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = BlobStore::open(dir.path()).expect("open store");
        let missing = BlobRef {
            blake3: "0".repeat(64),
            size: 1,
        };
        match store.get(&missing) {
            Err(EventLogError::BlobMissing { hash }) => assert_eq!(hash, missing.blake3),
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn a_truncated_blob_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = BlobStore::open(dir.path()).expect("open store");
        let blob = store.put(b"hello world").expect("put");
        let path = store.path_for(&blob.blake3);
        std::fs::write(&path, b"hi").expect("truncate blob");
        assert!(matches!(
            store.get(&blob),
            Err(EventLogError::BlobSizeMismatch { .. })
        ));
    }
}
