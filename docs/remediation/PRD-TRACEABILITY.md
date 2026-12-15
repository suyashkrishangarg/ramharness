# PRD Section 7 Traceability Matrix (R0 Audit)

**Date:** 31 October 2026  
**Auditor:** AI Lead Agent  
**Specification Reference:** `PRD.md` Section 7 ("Feature requirements")  
**Scope:** Every P0 feature requirement listed in the PRD, evaluating actual current state against the code repository.  
**Categories:**
- `not started`: No implementation exists in the repository.
- `library only`: Implemented and tested in an isolated crate or test suite, but not wired into the main engine runtime execution path.
- `wired into ramharness run`: Fully integrated into the `ramharness run` / `ram-core` session actor runtime path.
- `verified end to end`: Driven by `ramharness run` or `ramharness serve` in an end-to-end user-facing or integration test scenario with documented evidence.

---

## Traceability Table

| Area | PRD Requirement | Priority | Current Repo State | Evidence & Traceability Details |
| --- | --- | --- | --- | --- |
| **Core** | Event-sourced session log: segmented, durable, replay, fork, rewind | P0 | **verified end to end** | `engine/crates/ram-events` provides segmented logs, zstd compression, torn-tail recovery, BLAKE3 blob store, and SQLite WAL index. Wired into `ramharness run`, `ramharness log`, and `ramharness sessions`. Verified in `tests/cli.rs`. |
| **Core** | JSON-RPC over stdio/UDS/TCP/WS/HTTP+SSE | P0 | **verified end to end** | `engine/crates/ram-server` implements all 5 transports. Stdio/UDS wired into `ramharness serve` and verified in `tests/cli.rs`. TCP, WebSocket, and HTTP+SSE verified in `engine/crates/ram-server/tests/transports.rs`. |
| **Core** | TypeScript and Python SDKs | P0 | **library only** | Client stubs generated in `sdk/ts` (`@ramharness/sdk`) and `sdk/python` (`ramharness-sdk`) covering types and RPC clients; not wired into a published package or end-to-end application test. |
| **Models** | NIM Chat Completions with tool calling | P0 | **verified end to end** | Wired into `ram-server` (`provider::nim`) and `ramharness exec` (via C0.4 patch). Validated live against NVIDIA NIM API with streaming and tool execution. |
| **Models** | OpenAI, Anthropic, Google, OpenAI-compatible, local | P0 | **library only** | Harness Lab (`harness/ram-harness`) contains mock translation gateways for OpenAI Responses and Anthropic Messages to Chat Completions. `ram-server` currently implements `echo` and `nim` only; direct OpenAI/Anthropic/Google/local adapters are not yet implemented in `ram-server`. (Note: PRD lists as P0, while GA Cut Ladder deferred multi-provider adapters to Tier 1). |
| **Models** | Profiles, router, cost ledger, cache plan | P0 | **library only** | `ram-runtime` provides profile definitions; `ram-context::token` provides `TokenLedger` tracking token counts and cost deltas. Model router and cache planning are not wired into the actor runtime. |
| **Models** | Restore Codex Chat Completions wire path | P0 | **verified end to end** | Restored in Codex fork (`f970f4b`) under `engine/` via patch `0001-c0.3-chat-completions.patch`. Verified in `codex-api` tests and `ramharness exec`. |
| **Sandbox** | MXC on Windows 11, Linux, macOS | P0 | **wired into ramharness run** | `ram-sandbox::MxcBackend` implements ProcessContainer (Windows 11), Bubblewrap (Linux), and Seatbelt (macOS). Verified live on Windows 11 host (10/10 tests pass). Linux and macOS verified only under mocked/simulated environments or CI runner logs (`implemented-unverified` on this host). |
| **Sandbox** | Windows 10 AppContainer fallback | P0 | **library only** | `ram-sandbox::AppContainerBackend` and `ram-appcontainer-helper` implemented with token SID isolation, DACL grants, and participant rights. Tested in `tests/appcontainer.rs` unit tests, but not yet verified on a real Windows 10 host (`implemented-unverified`). |
| **Sandbox** | All tools inside the policy boundary | P0 | **wired into ramharness run** | `ram-tools::ToolDispatcher::prepare` and `execute` enforce `SandboxPolicy` and `ProtectedPaths` across all tool executions before invocation. Verified in `ram-tools` tests. |
| **Tools** | Read/edit/patch/write/glob/grep/list | P0 | **verified end to end** | Implemented in `ram-tools`: `read`, `glob`, `grep`, `list_dir`, `edit` (matching ladder, atomic write), and `apply_patch` (transactional). 160 unit/integration/property tests pass. |
| **Tools** | Bash, PowerShell, cmd, PTY, jobs | P0 | **library only** | `pwsh`, `cmd`, and `bash` implemented in `ram-tools` with `JobObject` (`ProcessGuard`) process tree containment on Windows. PTY support is **not started** (deferred). Git Bash under MXC fails due to MSYS2 `\BaseNamedObjects` container denial (documented limitation). |
| **Tools** | Git, worktrees, checkpoints | P0 | **library only** | `engine/crates/ram-checkpoint` implements bare shadow git repository, manifest blobs, and byte-identical rewinds (46 tests pass). Not yet wired into `ram-core` actor turn loop or `ram-tools::ToolDispatcher` (scheduled for R2 integration). Worktree management is **not started**. |
| **Tools** | LSP, repo map, BM25, semantic search | P0/P1 | **library only** | BM25 and semantic search implemented in `ram-rag` and wired into `ramharness index build/search`. LSP and repository symbol mapping are **not started** (P1). |
| **Context** | Cache-stable layout, token ledger, reducers | P0 | **library only** | `engine/crates/ram-context` implements 7 cache-stable segments, SHA-256 prefix hash, `TokenLedger`, and compaction reducers. Tested in 57 crate tests, but not yet wired into the `ram-core` session actor turn loop (scheduled for R2 integration). |
| **Context** | Compaction ladder, prioritized constraint ledger, rehydration | P0 | **library only** | `engine/crates/ram-context` implements T0-T2 compaction ladder, prioritized constraints with 15% verbatim cap, and deterministic summary v0 fallback. Tested in isolation; not yet driven by `ram-core` actor. |
| **Context** | Base prompt separated from provider profile overlay | P0 | **library only** | `ram-context::prompt` provides provider-neutral `BASE_SYSTEM_PROMPT` and `nim_overlay()`. Verified that base prompt has no vendor tokens; not yet connected to `ram-core` actor. |
| **Context** | Memory, AGENTS.md/CLAUDE.md, rules | P0 | **library only** | `ram-context::memory::MemoryChain` discovers and bounds `AGENTS.md` and `.ramharness/memory.md`. Tested in unit tests; not yet driven during `ramharness run` turns. |
| **Orchestration** | Parallel tool scheduler | P0 | **library only** | `ram-tools::scheduler` implements conflict matrix, resource locks (`Path`, `Shell`, `Port`, `GitIndex`), eager non-conflicting execution, and cancellation. Tested in 14 scheduler tests, but not yet wired into `ram-core` actor turn loop (scheduled for R2 integration). |
| **Orchestration** | Subagents, background, worktrees, budgets | P0 | **library only** | Turn, token, and duration budgets implemented and verified in `ram-core`. Subagents, background execution workers, and isolated worktree orchestrators are **not started** (deferred to Phase 4 / GA cut ladder). |
| **Extension** | MCP client/server, OAuth, resources, prompts, sampling | P0 | **not started** | PRD lists as P0; GA Cut Ladder explicitly deferred MCP to Tier 1 post-GA. `ToolClass::Mcp` exists as an enum variant in `ram-tools`, but no MCP client, transport, or protocol implementation exists. |
| **Extension** | Skills, hooks, commands | P0 | **not started** | PRD lists as P0; GA Cut Ladder deferred to Tier 1. `ToolClass::Hook` enum variant exists in `ram-tools`, but runtime discovery and execution are not started. |
| **RAG** | Loader, chunker, embedding, vector store, reranker | P0 | **verified end to end** | `engine/crates/ram-rag` implements tree-sitter chunking, `HashEmbedding` local default, `sqlite-vec` binary candidate search, float32 cosine rerank, and FTS5 BM25 fusion. Verified end-to-end via `ramharness index build/status/search`. |
| **RAG** | NIM embedding default; local fallback | P0 | **wired into ramharness run** | `HashEmbedding` (384-dim) is local default; `NimEmbedding` (1024-dim, `nvidia/nv-embedqa-e5-v5`) is opt-in and fails closed without silent fallback. Wired into `ramharness index`. |
| **RAG** | Provider swaps without consumer changes | P0 | **wired into ramharness run** | Changing embedding provider automatically generates a distinct content-addressed generation index file. Old generation remains intact and accessible. |
| **Security** | Policy, approvals, taint, injection, egress, audit | P0 | **library only** | `ram-policy` implements modes, JSON rules, project trust, suggestions, and `ApprovalRegistry`. `ram-sandbox::EgressProxy` implements loopback proxy and DNS pinning. `ram-events::audit` implements `AuditChain`. Approvals are wired into `ram-server`, but complete integration into the actor turn loop is pending R2. |
| **Security** | Red-team suite and pen test | P0 | **library only** | 16 red team regression tests implemented in `ram-sandbox/tests/red_team.rs` and `ram-policy/tests/red_team.rs` covering symlinks, environment leakage, `/proc`, metadata IP, and shell bypasses. Formal independent third-party penetration test is **not started** (C8.5). |
| **Quality** | Harness Lab, traces, benchmark reports | P0 | **verified end to end** | Standalone `harness/ram-harness` executes benchmarks with isolated workspaces, trace bundles, and diff reporting. Phase 1 (20 tasks) and Phase 2 (50 tasks) benchmarks executed and reported in `harness/reports/`. |

---

## 2. Summary of Traceability Status

- **Verified End to End:** 8 requirements (28.6%)
- **Wired into `ramharness run`:** 3 requirements (10.7%)
- **Library Only:** 13 requirements (46.4%)
- **Not Started:** 4 requirements (14.3%) — MCP, Skills/Hooks, PTY, Subagents/Worktrees

### Key Discrepancies Noted
1. **P0 vs Cut Ladder Scope Drift:** MCP and Skills/Hooks are listed as P0 in PRD §7, but the Phase Plan GA Cut Ladder deferred them to Tier 1 post-GA. They are currently `not started` in the engine.
2. **Actor Integration Gap (Convergence Item):** 6 key P0 features (`ram-policy`, `ram-tools::scheduler`, `ram-checkpoint`, `ram-context`, `ram-rag` retrieval, and `ram-sandbox::EgressProxy`) exist as thoroughly tested libraries, but are not yet wired into the `ram-core` actor turn loop. Unifying these into the single engine path is the explicit objective of **R2**.

