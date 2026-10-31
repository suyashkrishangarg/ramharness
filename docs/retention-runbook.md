# Ramya Engine — Audit, Encryption at Rest & Data Retention Runbook (C3.6)

**Date:** 31 October 2026  
**Status:** Production Standard  
**Crate:** `engine/crates/ram-events` (`audit.rs`, `encryption.rs`, `retention.rs`)

---

## 1. Overview & Data Classification

The Ramya Engine stores execution records across three primary storage tiers:
1. **Durable Event Log Segments:** Append-only framed binary records (`seg-000001.raml`, `seg-000001.raml.zst`) holding turn transitions, tool calls, and model completions.
2. **Content-Addressed Blob Storage:** Payloads exceeding 8 KB are stored in shard directories (`blobs/<shard>/<blake3>`) to maintain bounded log frame sizes.
3. **Session SQLite WAL Index:** `index.db` metadata tracking session lifecycle, sequence watermarks, start/update timestamps, and status.

---

## 2. Cryptographic Audit Hash Chain & Signed Heads

### Hash Chain Invariant
Every recorded event is linked to its preceding event via a BLAKE3 cryptographic hash chain:
- Genesis event (seq 0) has `prev_hash` = `0000000000000000000000000000000000000000000000000000000000000000`.
- Each subsequent entry satisfies:
  $$\text{entry\_hash} = \text{BLAKE3}(\text{b"ramya-audit-entry-v1\\n"} \mathbin{\Vert} \text{seq} \mathbin{\Vert} \text{session\_id} \mathbin{\Vert} \text{kind} \mathbin{\Vert} \text{payload\_hash} \mathbin{\Vert} \text{prev\_hash} \mathbin{\Vert} \text{timestamp\_ms})$$
- Deleting an event, modifying a payload, or swapping event order breaks the chain and triggers `AuditError::BrokenChain` or `AuditError::Tampered`.

### Signed Audit Heads
At session completion or audit milestones, the head hash is cryptographically signed:
```json
{
  "session_id": "sess-20261031-001",
  "head_seq": 42,
  "head_hash": "a1b2c3d4e5f6...",
  "signed_at_ms": 1793441000000,
  "key_id": "sec-ops-key-2026",
  "signature": "d4e5f6a1b2c3..."
}
```

### Audit Export Bundles
An `AuditExportBundle` aggregates all chained entries with the `SignedAuditHead`. Regulators or external auditors can independently verify:
```rust
let bundle: AuditExportBundle = serde_json::from_str(&bundle_json)?;
bundle.verify(&signing_key)?; // Verifies all hashes, links, and signature
```

---

## 3. Encryption at Rest & Key Management

### Memory Protection
- Keys are wrapped in `ram_events::EncryptionKey`.
- `Drop` invokes volatile memory zeroization across the 32-byte secret.
- Raw keys do not implement `Display` or `Serialize`. `Debug` prints `EncryptionKey([REDACTED])`.
- Verification suites enforce that raw key bytes never appear in logs, error strings, or traces.

### Authenticated Encryption Protocol
Data is encrypted using BLAKE3 Keyed XOF and Keyed MAC (Encrypt-then-MAC):
- **Header:** 16-byte cryptographically derived nonce.
- **Keystream:** `BLAKE3-XOF-Keyed(key, "ramya-encryption-keystream-v1\n" || nonce)`.
- **Ciphertext:** $\text{Plaintext} \oplus \text{Keystream}$.
- **Authentication Tag:** 32-byte MAC = `BLAKE3-Keyed(key, "ramya-encryption-auth-tag-v1\n" || nonce || ciphertext)`.
- Wire format: `[16-byte Nonce] [32-byte Auth Tag] [Ciphertext]`.
- Corrupted or tampered ciphertext returns `EncryptionError::AuthenticationFailed`.

---

## 4. Retention Policy & Complete Deletion

### Retention Horizons
- **Hot Workspace Logs:** Retained locally for active sessions (default 30 days).
- **Archival / Compliance:** Sessions exported to signed audit bundles may be retained per organization policy (default 90 days).
- **Cryptographic Shredding:** Once the key or session is purged, encrypted blobs and logs become mathematically unrecoverable.

### Purge Procedure (`purge_session`)
Executing a session purge removes all traces across all tiers:
1. **Segment Unlink:** All `seg-*.raml` and `seg-*.raml.zst` files in `<sessions_root>/<session_id>` are deleted.
2. **Blob Store Purge:** All unreferenced blobs in `<sessions_root>/<session_id>/blobs/` are unlinked.
3. **Directory Wipe:** `std::fs::remove_dir_all(&session_dir)` removes the folder from disk.
4. **Index Eviction:** `DELETE FROM sessions WHERE session_id = ?` in SQLite removes the session metadata row.
5. **Report Generation:** Returns a structured `SessionPurgeReport` documenting segments, blobs, and index deletion.

---

## 5. Verification & Acceptance Evidence

- `cargo test -p ram-events --test audit_and_encryption`: 8/8 tests pass.
- Tampering is detected on verification (payload modification, deletion, reordering).
- End-to-end audit export bundle verifies cleanly.
- Deletion removes log, blob, and index copies completely.
- Zero key leakage in event logs, traces, or debug outputs.
