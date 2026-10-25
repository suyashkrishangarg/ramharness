---
title: "C1.2: segments are authoritative, SQLite stays off the append path"
author: Suyashkrishangarg
date: 2026-10-25
branch: main
cost: { minutes: 40 }
id: l-c496cc99
scope: repo
status: active
src: agent
---

C1.2 event log: keep SQLite off the append path and treat segments as authoritative. `ram-events` owns its own SQLite pool (crate-local `#[allow(clippy::disallowed_methods)]` on `SqlitePoolOptions::connect_with`) instead of codex-state's shim, because the seam runs fork -> ram, never ram -> fork. sqlx 0.9 rejects `sqlx::query(&format!(...))` at compile time (`SqlSafeStr`); `PRAGMA user_version` must be a literal. The tap queues index updates through `IndexWriter` on a dedicated thread so a slow disk cannot stall the model loop; a crash may lose the newest index row but never an event, and the index is rebuildable from `seg-*.raml`. Recovery appends `log.recovered` (consuming the next seq) before new events, and treats a compressed `.zst` copy as authoritative when both `seg-N.raml` and `seg-N.raml.zst` survive a crash. Replay with `resolve_blobs=false` must not create the blob directory.
