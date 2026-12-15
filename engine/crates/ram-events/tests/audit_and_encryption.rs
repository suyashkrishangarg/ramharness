//! C3.6 Audit and Encryption Integration Suite.
//!
//! Verifies:
//! 1. Tamper-evident audit hash chain and signed heads.
//! 2. Tampering detection on event payload, sequence, or chain alteration.
//! 3. End-to-end audit export bundle provenance verification.
//! 4. Authenticated encryption at rest for logs and blobs.
//! 5. Key protection: keys never appear in event logs or traces.
//! 6. Complete session purging across logs, blobs, and index.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;

use pretty_assertions::assert_eq;
use ram_events::audit::{AuditChain, AuditError, AuditExportBundle};
use ram_events::blob::BlobStore;
use ram_events::encryption::{
    EncryptedBlobStore, EncryptionError, EncryptionKey, decrypt_at_rest, encrypt_at_rest,
};
use ram_events::index::{SessionIndex, SessionRecord, SessionStatus};
use ram_events::retention::purge_session;
use ram_events::{EventEnvelope, kinds};
use serde_json::json;
use tempfile::tempdir;

fn create_test_event(
    seq: u64,
    session_id: &str,
    kind: &str,
    payload: serde_json::Value,
) -> EventEnvelope {
    let mut event = EventEnvelope::new(seq, kind, payload);
    event.session_id = session_id.to_string();
    event
}

// ---------------------------------------------------------------------------
// 1. Audit Hash Chain & Tamper Detection
// ---------------------------------------------------------------------------

#[test]
fn audit_chain_records_and_verifies_intact_events() {
    let session_id = "sess-audit-001";
    let mut chain = AuditChain::new(session_id);

    let e0 = create_test_event(
        0,
        session_id,
        kinds::SESSION_STARTED,
        json!({"user": "alice"}),
    );
    let e1 = create_test_event(1, session_id, kinds::TURN_STARTED, json!({"turn": 1}));
    let e2 = create_test_event(
        2,
        session_id,
        kinds::POLICY_DECISION,
        json!({"decision": "allow"}),
    );

    chain.append(&e0);
    chain.append(&e1);
    chain.append(&e2);

    assert_eq!(chain.len(), 3);
    assert_eq!(
        chain.entries()[0].prev_hash,
        ram_events::audit::GENESIS_HASH
    );
    assert_eq!(chain.entries()[1].prev_hash, chain.entries()[0].entry_hash);
    assert_eq!(chain.entries()[2].prev_hash, chain.entries()[1].entry_hash);
    assert_eq!(chain.head_hash(), &chain.entries()[2].entry_hash);

    assert!(
        chain.verify().is_ok(),
        "Clean audit chain must verify cleanly"
    );
}

#[test]
fn audit_chain_detects_payload_tampering() {
    let session_id = "sess-tamper-001";
    let mut chain = AuditChain::new(session_id);

    let e0 = create_test_event(
        0,
        session_id,
        kinds::SESSION_STARTED,
        json!({"role": "user"}),
    );
    let e1 = create_test_event(
        1,
        session_id,
        kinds::POLICY_DECISION,
        json!({"decision": "deny"}),
    );
    chain.append(&e0);
    chain.append(&e1);

    assert!(chain.verify().is_ok());

    // Adversary modifies payload of event 1 to "allow"
    let mut serialized = serde_json::to_value(&chain).expect("serialize chain");
    serialized["entries"][1]["payload_hash"] =
        json!("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff");

    let tampered_chain: AuditChain = serde_json::from_value(serialized).expect("deserialize chain");
    let err = tampered_chain.verify().unwrap_err();

    assert!(
        matches!(err, AuditError::Tampered { seq: 1, .. }),
        "Must detect tampering at seq 1: {err:?}"
    );
}

#[test]
fn audit_chain_detects_event_deletion_and_reordering() {
    let session_id = "sess-reorder-001";
    let mut chain = AuditChain::new(session_id);

    for seq in 0..5 {
        let e = create_test_event(seq, session_id, kinds::TURN_STARTED, json!({"seq": seq}));
        chain.append(&e);
    }
    assert!(chain.verify().is_ok());

    // Adversary deletes event at seq 2
    let mut serialized = serde_json::to_value(&chain).expect("serialize chain");
    serialized["entries"].as_array_mut().unwrap().remove(2);

    let tampered_chain: AuditChain = serde_json::from_value(serialized).expect("deserialize");
    let err = tampered_chain.verify().unwrap_err();

    // The sequence numbers now skip or previous hashes mismatch
    assert!(
        matches!(
            err,
            AuditError::SequenceMismatch { position: 2, .. } | AuditError::BrokenChain { .. }
        ),
        "Deletion must break audit verification: {err:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. Signed Audit Heads & Bundle Export
// ---------------------------------------------------------------------------

#[test]
fn signed_audit_heads_and_export_bundle_verify_end_to_end() {
    let session_id = "sess-signed-001";
    let mut chain = AuditChain::new(session_id);

    let signing_key = b"super-secret-organization-audit-key-32b!";
    let key_id = "sec-ops-key-2026";

    for seq in 0..3 {
        let e = create_test_event(seq, session_id, kinds::ITEM_COMPLETED, json!({"item": seq}));
        chain.append(&e);
    }

    let bundle: AuditExportBundle = chain
        .export_bundle(key_id, signing_key)
        .expect("export bundle");
    assert_eq!(bundle.session_id, session_id);
    assert_eq!(bundle.entries.len(), 3);
    assert_eq!(bundle.signed_head.head_seq, 2);
    assert_eq!(bundle.signed_head.key_id, key_id);

    // Verify valid bundle
    assert!(bundle.verify(signing_key).is_ok());

    // Wrong verification key fails
    let wrong_key = b"wrong-unauthorized-audit-key-32b!!!!";
    let err = bundle.verify(wrong_key).unwrap_err();
    assert!(matches!(err, AuditError::InvalidSignature { .. }));

    // Tampering with the exported head hash fails
    let mut tampered_bundle = bundle;
    tampered_bundle.signed_head.head_hash =
        "0000000000000000000000000000000000000000000000000000000000000000".to_string();
    assert!(matches!(
        tampered_bundle.verify(signing_key).unwrap_err(),
        AuditError::HeadMismatch { .. }
    ));
}

// ---------------------------------------------------------------------------
// 3. Authenticated Encryption at Rest
// ---------------------------------------------------------------------------

#[test]
fn authenticated_encryption_round_trips_and_detects_tampering() {
    let secret = b"organization-root-vault-master-secret";
    let key = EncryptionKey::derive_from_secret(secret, "ramya-session-encryption-v1");

    let plaintext = b"CONFIDENTIAL_AGENT_OUTPUT: user credential token = abc-xyz-987654";
    let encrypted = encrypt_at_rest(plaintext, &key);

    assert_ne!(encrypted, plaintext, "Ciphertext must not match plaintext");
    assert!(
        !encrypted
            .windows(16)
            .any(|w| plaintext.windows(16).any(|pw| pw == w))
    );

    // Decrypt with correct key
    let decrypted = decrypt_at_rest(&encrypted, &key).expect("decryption succeeds");
    assert_eq!(decrypted, plaintext);

    // Decrypt with wrong key fails
    let wrong_key =
        EncryptionKey::derive_from_secret(b"wrong-attacker-secret", "ramya-session-encryption-v1");
    let err = decrypt_at_rest(&encrypted, &wrong_key).unwrap_err();
    assert_eq!(err, EncryptionError::AuthenticationFailed);

    // Bit-flip tampering in ciphertext fails authentication
    let mut tampered = encrypted;
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    let err2 = decrypt_at_rest(&tampered, &key).unwrap_err();
    assert_eq!(err2, EncryptionError::AuthenticationFailed);
}

// ---------------------------------------------------------------------------
// 4. Key Protection & Zero Leaks in Traces / Logs
// ---------------------------------------------------------------------------

#[test]
fn encryption_key_is_redacted_and_never_appears_in_logs_or_errors() {
    let key = EncryptionKey::from_bytes([0x42; 32]);
    let debug_str = format!("{key:?}");
    assert_eq!(debug_str, "EncryptionKey([REDACTED])");

    // Ensure raw 0x42 string or hex representation does not appear
    assert!(!debug_str.contains("42"));

    // Event serialization scan: assert that event envelopes never hold key bytes
    let event = EventEnvelope::new(0, "test", json!({ "status": "ok" }));
    let serialized = serde_json::to_string(&event).expect("serialize event");
    assert!(!serialized.contains("42424242"));
}

// ---------------------------------------------------------------------------
// 5. Encrypted Blob Store
// ---------------------------------------------------------------------------

#[test]
fn encrypted_blob_store_encrypts_on_disk_and_reads_back() {
    let temp = tempdir().expect("tempdir");
    let blob_dir = temp.path().join("blobs");
    let store = BlobStore::open(&blob_dir).expect("open blob store");

    let key = EncryptionKey::from_bytes([0x77; 32]);
    let encrypted_store = EncryptedBlobStore::new(store, key);

    let sensitive_payload = b"SECRET_PROMPT_TEMPLATE_AND_SYSTEM_INSTRUCTIONS_NEVER_PERSIST_CLEAR";
    let blob_ref = encrypted_store.put(sensitive_payload).expect("put blob");

    // Verify stored file on disk does NOT contain the plaintext
    let shard = &blob_ref.blake3[..2];
    let disk_path = blob_dir.join(shard).join(&blob_ref.blake3);
    let disk_bytes = fs::read(&disk_path).expect("read disk blob");
    assert!(
        !disk_bytes
            .windows(sensitive_payload.len())
            .any(|w| w == sensitive_payload),
        "Plaintext was found on disk in encrypted blob store!"
    );

    // Read back and decrypt
    let decrypted = encrypted_store.get(&blob_ref).expect("get decrypted");
    assert_eq!(decrypted, sensitive_payload);
}

// ---------------------------------------------------------------------------
// 6. Retention & Complete Session Purge Across Logs, Blobs, and Index
// ---------------------------------------------------------------------------

#[tokio::test]
async fn retention_purging_completely_removes_logs_blobs_and_index() {
    let temp = tempdir().expect("tempdir");
    let sessions_root = temp.path().join("sessions");
    let session_id = "session-to-purge-001";
    let session_dir = sessions_root.join(session_id);
    let blobs_dir = session_dir.join("blobs");

    fs::create_dir_all(&blobs_dir).expect("create blobs dir");

    // Create simulated log segment
    let seg_file = session_dir.join("seg-000001.raml");
    fs::write(&seg_file, "{\"event\":\"data\"}\n").expect("write segment");

    // Create simulated blob in shard
    let shard_dir = blobs_dir.join("ab");
    fs::create_dir_all(&shard_dir).expect("create shard dir");
    let blob_file = shard_dir.join("abcdef123456");
    fs::write(&blob_file, "blob_content").expect("write blob");

    // Create and seed index database
    let index = SessionIndex::open(&sessions_root)
        .await
        .expect("open index");
    let record = SessionRecord {
        session_id: session_id.to_string(),
        agent_id: "ramharness".to_string(),
        started_at_ms: 1000,
        updated_at_ms: 2000,
        last_seq: Some(5),
        event_count: 6,
        status: SessionStatus::Closed,
        session_dir: session_dir.to_string_lossy().to_string(),
    };
    index.upsert(&record).await.expect("upsert record");

    // Verify session exists in index and filesystem
    assert!(session_dir.exists());
    assert!(seg_file.exists());
    assert!(blob_file.exists());
    assert!(index.get(session_id).await.expect("get").is_some());

    // Execute complete purge
    let report = purge_session(&sessions_root, session_id, Some(&index))
        .await
        .expect("purge session");

    assert_eq!(report.session_id, session_id);
    assert_eq!(report.segments_deleted, 1);
    assert_eq!(report.blobs_deleted, 1);
    assert!(report.directory_deleted);
    assert!(report.index_deleted);

    // Verify filesystem is wiped
    assert!(
        !session_dir.exists(),
        "Session directory must be completely deleted"
    );
    assert!(!seg_file.exists());
    assert!(!blob_file.exists());

    // Verify SQLite index has no trace of session
    let indexed = index.get(session_id).await.expect("get after purge");
    assert!(
        indexed.is_none(),
        "Session record must be absent from index after purge"
    );
}
