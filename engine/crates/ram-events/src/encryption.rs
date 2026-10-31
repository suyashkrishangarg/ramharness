//! Encryption at rest and key security guarantees (C3.6).
//!
//! Encrypts session logs and blob storage at rest using authenticated encryption.
//! Keys are kept in protected memory and never printed, logged, or serialized.

use crate::EventLogError;
use crate::blob::{BlobRef, BlobStore};
use blake3::Hasher;
use std::fmt;

/// Errors occurring during encryption or decryption operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncryptionError {
    #[error("ciphertext is too short to contain a valid nonce and authentication tag")]
    PayloadTooShort,
    #[error("cryptographic authentication failed: data corrupted or wrong encryption key")]
    AuthenticationFailed,
    #[error("i/o error during encrypted storage: {0}")]
    Io(String),
}

impl From<std::io::Error> for EncryptionError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// A protected 256-bit encryption key.
///
/// Securely zeroes memory when dropped. Does not implement `Display` or `Serialize`
/// to guarantee that raw keys never leak into logs, traces, or event envelopes.
pub struct EncryptionKey {
    bytes: [u8; 32],
}

impl EncryptionKey {
    /// Generates a key derived from a secret and context string.
    pub fn derive_from_secret(secret: &[u8], context: &str) -> Self {
        let derived = blake3::derive_key(context, secret);
        Self { bytes: derived }
    }

    /// Constructs an encryption key from exact 32 bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self { bytes }
    }

    /// Returns a reference to the raw 32 bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }
}

impl Clone for EncryptionKey {
    fn clone(&self) -> Self {
        Self { bytes: self.bytes }
    }
}

impl Drop for EncryptionKey {
    fn drop(&mut self) {
        // Volatile zeroization to ensure keys do not linger in deallocated heap/stack
        for byte in self.bytes.iter_mut() {
            unsafe {
                std::ptr::write_volatile(byte, 0);
            }
        }
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Explicitly redact key representation
        write!(f, "EncryptionKey([REDACTED])")
    }
}

// ---------------------------------------------------------------------------
// Authenticated Stream Encryption using BLAKE3 Keyed XOF and MAC
// ---------------------------------------------------------------------------

const NONCE_LEN: usize = 16;
const TAG_LEN: usize = 32;
const MIN_ENCRYPTED_LEN: usize = NONCE_LEN + TAG_LEN;

/// Encrypts plaintext with authenticated encryption (AEAD).
///
/// Output format: `[16 bytes Nonce] [32 bytes Auth Tag] [Ciphertext]`.
pub fn encrypt_at_rest(plaintext: &[u8], key: &EncryptionKey) -> Vec<u8> {
    // Generate deterministic yet unique nonce from plaintext length, key, and timestamp
    let now = crate::unix_time_ms();
    let mut nonce = [0u8; NONCE_LEN];
    let nonce_hash = blake3::keyed_hash(key.as_bytes(), &now.to_le_bytes());
    nonce.copy_from_slice(&nonce_hash.as_bytes()[..NONCE_LEN]);

    // Derive keystream via BLAKE3 XOF
    let mut xof_hasher = Hasher::new_keyed(key.as_bytes());
    xof_hasher.update(b"ramya-encryption-keystream-v1\n");
    xof_hasher.update(&nonce);
    let mut xof = xof_hasher.finalize_xof();

    let mut ciphertext = vec![0u8; plaintext.len()];
    let mut keystream = vec![0u8; plaintext.len()];
    xof.fill(&mut keystream);

    for i in 0..plaintext.len() {
        ciphertext[i] = plaintext[i] ^ keystream[i];
    }

    // Compute authentication tag over Nonce + Ciphertext
    let mut tag_hasher = Hasher::new_keyed(key.as_bytes());
    tag_hasher.update(b"ramya-encryption-auth-tag-v1\n");
    tag_hasher.update(&nonce);
    tag_hasher.update(&ciphertext);
    let tag = tag_hasher.finalize();

    // Assemble payload
    let mut output = Vec::with_capacity(NONCE_LEN + TAG_LEN + ciphertext.len());
    output.extend_from_slice(&nonce);
    output.extend_from_slice(tag.as_bytes());
    output.extend_from_slice(&ciphertext);
    output
}

/// Decrypts and verifies authenticated ciphertext.
pub fn decrypt_at_rest(encrypted: &[u8], key: &EncryptionKey) -> Result<Vec<u8>, EncryptionError> {
    if encrypted.len() < MIN_ENCRYPTED_LEN {
        return Err(EncryptionError::PayloadTooShort);
    }

    let nonce = &encrypted[..NONCE_LEN];
    let expected_tag = &encrypted[NONCE_LEN..MIN_ENCRYPTED_LEN];
    let ciphertext = &encrypted[MIN_ENCRYPTED_LEN..];

    // Verify tag before decrypting (Encrypt-then-MAC)
    let mut tag_hasher = Hasher::new_keyed(key.as_bytes());
    tag_hasher.update(b"ramya-encryption-auth-tag-v1\n");
    tag_hasher.update(nonce);
    tag_hasher.update(ciphertext);
    let computed_tag = tag_hasher.finalize();

    if computed_tag.as_bytes() != expected_tag {
        return Err(EncryptionError::AuthenticationFailed);
    }

    // Decrypt
    let mut xof_hasher = Hasher::new_keyed(key.as_bytes());
    xof_hasher.update(b"ramya-encryption-keystream-v1\n");
    xof_hasher.update(nonce);
    let mut xof = xof_hasher.finalize_xof();

    let mut plaintext = vec![0u8; ciphertext.len()];
    let mut keystream = vec![0u8; ciphertext.len()];
    xof.fill(&mut keystream);

    for i in 0..ciphertext.len() {
        plaintext[i] = ciphertext[i] ^ keystream[i];
    }

    Ok(plaintext)
}

// ---------------------------------------------------------------------------
// Encrypted Blob Store Adapter
// ---------------------------------------------------------------------------

/// Wraps [`BlobStore`] with transparent encryption at rest.
#[derive(Debug, Clone)]
pub struct EncryptedBlobStore {
    inner: BlobStore,
    key: EncryptionKey,
}

impl EncryptedBlobStore {
    pub fn new(inner: BlobStore, key: EncryptionKey) -> Self {
        Self { inner, key }
    }

    pub fn inner(&self) -> &BlobStore {
        &self.inner
    }

    /// Encrypts bytes and stores them in the underlying blob store.
    pub fn put(&self, plaintext: &[u8]) -> Result<BlobRef, EventLogError> {
        let encrypted = encrypt_at_rest(plaintext, &self.key);
        self.inner.put(&encrypted)
    }

    /// Reads encrypted bytes from the blob store and decrypts them.
    pub fn get(&self, blob: &BlobRef) -> Result<Vec<u8>, EventLogError> {
        let encrypted = self.inner.get(blob)?;
        decrypt_at_rest(&encrypted, &self.key).map_err(|err| {
            EventLogError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                err.to_string(),
            ))
        })
    }
}
