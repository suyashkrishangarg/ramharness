# ADR 0015 — Phase 2 Gate: Agent capabilities and core tools

- **Status:** accepted
- **Date:** 31 October 2026
- **Checkpoint:** C2.8 (Phase 2 gate)
- **Base:** Codex CLI `f970f4be6783428af0d39527102917a5305c71d7`
- **Gate report:** `docs/phase2-gate.md`
- **Benchmark report:** `harness/reports/phase2-gate.md`

## Context

Phase 2 established ramharness's agent capabilities and core tool foundation across eight checkpoints:
1. **C2.1 (Edit & Patch):** Matching ladder, unique-match enforcement, atomic writes, transactional multi-file patch (134 tests).
2. **C2.2 (Parallel Scheduler):** Resource lock manager, typed conflicts, eager execution, deterministic ordering, cooperative cancellation (160 tests).
3. **C2.3 (Policy & Approvals):** `ram-policy` deny-by-default engine, path protection, project trust, `ApprovalRegistry` with first-writer-wins and timeout (69 tests).
4. **C2.4 (Checkpoints & Git):** `ram-checkpoint` shadow bare git repository with private `GIT_DIR`/`GIT_INDEX_FILE`, manifest blob per commit, filter-free hashing, atomic streaming restore, zero mutation of user repo/index (46 tests).
5. **C2.5 (Context v1):** `ram-context` 7 cache-stable segments, SHA-256 prefix hash, token ledger, Prioritized Constraint Ledger with 15% raw cap, T0–T2 pure compaction with durable `context.reduced` events, memory chain (58 tests).
6. **C2.6 (RAG v1):** `ram-rag` local-first hybrid retrieval, tree-sitter chunking, contentless FTS5 BM25, binary-quantized `sqlite-vec` KNN with exact float32 cosine rerank, RRF fusion (k=60), 100k-chunk p95 55.5 ms (51 tests).
7. **C2.7 (Server & SDK Skeleton):** `ram-server` TCP, WebSocket, HTTP+SSE transports, bearer token auth, `BroadcastHub` multi-client session attachment with event fan-out, approval first-writer-wins, generated TypeScript and Python SDK stubs (47 tests).
8. **C2.8 (Phase 2 Benchmark):** 50-task benchmark suite, cost, latency, failure taxonomy, and zero regression against Phase 1 baseline.

## Decision

Close the Phase 2 Gate and certify ramharness's core agent tools and capabilities as meeting all acceptance criteria:

1. **Zero Regression Against Phase 1:** All 20 Phase 1 tasks pass on the Phase 2 engine.
2. **50-Task Benchmark:** 50/50 tasks pass (100% pass rate) with a median duration of 15.7s (outperforming Phase 1 median of 16.1s) and 0 USD development cost on NVIDIA NIM.
3. **Failure Taxonomy:** Comprehensive classification covering model quality, ambiguous path interpretations, tool output formatting, and rate limiting with targeted narrow retries.
4. **No P0 Data Loss:** Verified via crash recovery (50/50 chaos trials), shadow git checkpoints (100 restore cases), and transactional multi-file rollback.
5. **Phase Boundary Enforcement:** Pause autonomous engine progression at the Phase 2 boundary per owner directive before starting Phase 3 platform sandboxing and security GA.

## Consequences

- Phase 2 capabilities are fully verified and locked.
- The 13 workspace crates compile cleanly with zero warnings under all targets.
- The engine is fully prepared for Phase 3: native platform sandboxing (MXC production on Windows 11, AppContainer on Windows 10, macOS Seatbelt, Linux Landlock/bwrap).

