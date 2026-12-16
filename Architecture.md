# Architecture — ramharness

**Version:** 1.0
**Date:** 24 October 2026
**Status:** Approved architecture baseline for Phase 0
**Related:** PRD.md, Rules.md, Phases.md, PROGRESS.md, Specification v0.2

---

## 1. What we are building

A headless Rust agent engine that runs natively on Windows 10/11 x64/ARM64, macOS Intel/Apple Silicon, and Linux x64/ARM64. It exposes a seam for every replaceable capability, sandboxes every tool, and records everything the model sees in an append-only event log.

The codebase starts as a pinned OpenAI Codex CLI fork. We keep its platform, protocol and tool leverage, then refactor its model, context, policy and plugin layers into the ramharness seam kernel.

## 2. System context

~~~text
+-----------------------------+
| Human / CI / SDK / editor   |
+--------------+--------------+
               | JSON-RPC over stdio / UDS / TCP / WS / HTTP+SSE
               v
+-----------------------------+
| ramharness daemon         |
|  protocol server            |
|  session actors             |
|  turn loop                  |
|  context + models           |
|  policy + approvals         |
|  event log + blobs          |
|  seam kernel                |
+----+------------+-----------+
     |            |
     |            +---------------------------+
     v                                        v
+----------------------+              +----------------------+
| MXC sandbox          |              | OpenShell gateway    |
| Win11 / Linux / macOS|              | remote / container   |
| file, shell, MCP,    |              | credentials, policy, |
| hooks, plugins,      |              | audit, OCSF          |
| browser              |              +----------------------+
+----------+-----------+
           |
           v
+----------------------+
| Windows 10 fallback  |
| AppContainer + Job   |
+----------------------+
~~~

## 3. Process and trust boundaries

| Component | Trust | Responsibility |
| --- | --- | --- |
| Engine daemon | Trusted | Orchestration, model calls, policy, event log |
| Seam kernel | Trusted, small | Registry, generation pinning, dispatch, log append |
| MXC sandbox | Untrusted workload | Commands, file tools, MCP, hooks, plugins, browser |
| Windows 10 helper | Trusted launcher | AppContainer, ACL, Job Object |
| OpenShell gateway | Trusted computing base for remote | Policy, credentials, remote lifecycle |
| Model providers | Trusted code, untrusted data | Streaming completions |
| Plugins | Untrusted, capability-granted | Tools, hooks, reducers |
| Model output | Untrusted data | Never instructions |

The engine never executes model-generated shell commands or tools on the host without a selected sandbox backend. If a policy cannot be enforced, it fails closed.

## 4. Seam kernel

### 4.1 Three roles

A seam has:

1. **Definition:** a trait plus typed vocabulary. It owns the service key and contract.
2. **Provider:** one or more implementations.
3. **Consumer:** code that depends only on the trait.

A definition without a provider is a configuration error. A single-slot seam with two providers is a load error. Multi-provider seams (tools, subagents, retrievers) register by name.

### 4.2 Runtime generation

A profile is compiled into a RuntimeGeneration: a map from seam key to provider instance plus config. A session pins the generation at creation. Provider swaps create a new generation; existing sessions keep the old one until they end or migrate explicitly.

The session log records the generation hash. Replay uses the recorded generation or a compatible migration.

### 4.3 Kernel versus seams

The kernel is the small trusted layer:

- event envelope and append,
- runtime generation and registry,
- cancellation and resource accounting,
- tool dispatch state machine,
- policy enforcement points,
- protocol server.

Everything else is a seam. "Everything is a plugin" is the ambition, but the security boundary cannot be a plugin.

### 4.4 Configuration

Profiles and bundles are TOML validated by JSON Schema. No executable config, no JavaScript eval tag, no arbitrary code at boot. Providers are selected by name.

## 5. Codex fork strategy

### 5.1 What we keep

- MXC sandbox integration,
- Windows AppContainer/WFP sandbox,
- Linux sandbox,
- macOS Seatbelt path,
- app-server and protocol shapes,
- tool registry and tools,
- PTY and process supervision,
- MCP client,
- code mode runtime,
- subagent runtime.

### 5.2 What we replace

- model provider layer and Chat wire path,
- prompt/context layer,
- session-log semantics,
- policy engine,
- plugin/seam layer,
- branding, config paths and cloud assumptions.

### 5.3 Fork rules

- Pin a commit. Stop tracking upstream.
- Cherry-pick security fixes only.
- Preserve Apache-2.0, NOTICE and attribution.
- Rebrand binary, config and protocol names.
- Phase 0 fork gate decides keep-and-refactor vs fallback to a new kernel plus vendored sandbox/protocol crates.

### 5.4 Codex Chat Completions constraint

Current Codex only supports the OpenAI Responses wire API. Chat Completions was removed. NIM is Chat Completions.

Decision: restore a Chat Completions wire path in the fork. This is a first-class fork task, not a gateway workaround. A compatibility gateway is still used in the Harness Lab to run Claude Code against NIM.

### 5.5 Wiring convergence

During Phase 1–3, `ramharness exec` retains the fork loop with the `EventTap` and restored Chat Completions wire path, while `ramharness run` and `ramharness serve` execute through `ram-core`. Before Phase 4 entry, `ram-core` converges as the single unified execution engine driving `ram-tools::scheduler`, `ram-policy`, and `ram-checkpoint` natively across all execution paths. Status (16 December 2026): `exec` runs on the actor; the fork loop remains only behind `exec --legacy` (ADR 0016).

## 6. Platform sandbox

### 6.1 MXC

MXC SDK is the primary sandbox:

- Windows 11: processcontainer, AppContainer + Low Integrity, Windows 11 24H2/25H2/26H2/26H1 servicing builds.
- Linux: bubblewrap; lxc/microvm/hyperlight alternatives.
- macOS: Seatbelt on Intel and Apple Silicon.
- Filesystem allow/deny, network egress/proxy, UI policy, PTY, lifecycle.

MXC's Rust SDK is synchronous, so calls run on a dedicated blocking pool or per-sandbox thread; the async reactor is never blocked.

### 6.2 Windows 10 fallback

MXC does not support Windows 10. The fallback is:

- per-session AppContainer profile,
- ACL grants only on workspace, temp and explicit toolchain paths,
- low-integrity token and security capabilities,
- Job Object with kill-on-close, active-process, memory and CPU limits,
- network off by default,
- optional elevated strict tier with a loopback exemption and WFP rules for a host proxy,
- explicit unsandboxed approval, never in locked mode.

### 6.3 OpenShell

OpenShell is the remote/container layer:

- remote gateway for cloud/CI/multi-tenant,
- MXC integration on Windows 11,
- policy, credentials, OCSF logs and audit,
- container/VM isolation for untrusted work.

It is optional locally and required for remote. Telemetry off.

### 6.4 Platform matrix

| Platform | Version | Arch | Backend |
| --- | --- | --- | --- |
| Windows 11 | 26100/26200/26300/28000+ | x64, ARM64 | MXC processcontainer |
| Windows 10 | 22H2 | x64, ARM64 | AppContainer |
| macOS | 13+ | Intel, Apple Silicon | MXC Seatbelt |
| Linux | 5.13+ (6.2+ best) | x64, ARM64 | MXC bubblewrap |

## 7. Model layer

### 7.1 NIM development provider

- Base URL: https://integrate.api.nvidia.com/v1
- Wire API: OpenAI Chat Completions.
- Operational default: nvidia/nemotron-3.5-lightning-30b-a3b.
- Preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b (currently HTTP 500).
- Planner fallback: nvidia/nemotron-3-ultra-550b-a55b.
- Fast fallback: minimaxai/minimax-m3.1-flash.
- Pending: deepseek-ai/deepseek-v4.1-flash.
- Embedding: nvidia/nemotron-3-embed-1b (2048 dimensions, input_type required).
- Rerank: local cross-encoder or none until NIM ranking is verified.

NIM is for testing and development. OpenAI and Anthropic are first-class production providers.

### 7.2 Provider adapters

- NIM / OpenAI-compatible Chat Completions.
- OpenAI Responses.
- Anthropic Messages.
- Google Gemini.
- Local models later.

Each adapter maps streaming, tool calls, parallel tools, reasoning, usage, stop reasons and images into the internal message model.

### 7.3 Profiles and router

A profile describes context window, effective context, max output, tool calling mode, parallel tools, images, reasoning, caching, quirks, edit format, prompt variant, compaction thresholds, repair level and sampling.

The router maps roles: main, planner, explorer, executor, reviewer, summarizer, title, classifier.

### 7.4 Harness Lab gateway

A compatibility gateway maps:

- Anthropic Messages to NIM Chat Completions,
- OpenAI Responses to NIM Chat Completions.

It is used only to run Claude Code/Codex as comparison harnesses. It records every translation and redacts credentials.

## 8. Session log and replay

Every session is an append-only event log. The model-visible history is derived from the log, never stored separately.

**Invariant:** model-visible implies logged. Every prompt section, tool schema, skill body, memory entry, injected note and model response is an event or derivable from events.

Segments are JSONL, rotated and zstd-compressed on close. SQLite is a rebuildable index. Blobs are content-addressed. Snapshots are versioned envelopes. Fork, resume, rewind, replay and audit read the same log.

## 9. Tool pipeline

Every tool call passes:

parse -> validate -> normalize -> classify -> hooks -> policy -> approval -> checkpoint -> execute -> reduce -> log -> return.

The pipeline is a typed state machine. No stage is skipped for mutating calls. A failure becomes a model-visible error with a remedy.

The scheduler runs non-conflicting calls concurrently, serializes conflicts, preserves call-order results and supports eager dispatch for reads. Conflicts are typed resources: paths, shell sessions, ports, git index, browser tabs, databases. Unknown conflicts serialize.

## 10. Context engine

Cache-stable segments:

1. static system prompt and profile overlay,
2. built-in tool specs in deterministic order,
3. project memory and always-on rules,
4. skills index,
5. deferred tool index,
6. conversation history, append-only and masked by compaction,
7. volatile tail: date, cwd, git, plan, notices.

Rules: deterministic serialization, segments 1-5 change only at documented events, new tools never edit segment 2, volatile data only in segment 7, facts append not patch.

Compaction: dedupe, stale eviction, thinking eviction, summarize, hand-off. Verbatim guarantee for user messages and explicit constraints. Summary schema validation and deterministic fallback.

## 11. RAG architecture

Pipeline seams:

1. DocumentLoader
2. Chunker
3. EmbeddingProvider
4. VectorStore + LexicalIndex
5. Retriever (hybrid RRF)
6. Reranker
7. ContextAssembler + citations

Default: nvidia/nemotron-3-embed-1b, SQLite-vec, SQLite FTS5, tree-sitter chunker, local rerank or none.

Every provider declares capabilities: modalities, dimensions, batch size, context, cost, latency, offline. Changing the embedding model creates a new index generation. No silent dimension mismatch.

## 12. Orchestration

- Parallel tool scheduler.
- Subagents: in-process, fork, worktree, MXC/OpenShell container, Claude Code, Codex, DeepSeek Harness, ACP.
- Teams: lead, teammates, shared task list, mailbox, file locks.
- Workflows: native DAG + QuickJS; fan-out, map-reduce, plan-execute-verify, debate, pipeline, migration swarm.
- Best-of-N: worktrees, diversified attempts, verification filter, judge, merge.
- Goals, schedules, remote execution.
- 8 default subagents, 100+ in a workflow.

## 13. Security architecture

- Project trust gate.
- Permission modes and rules; deny over ask over allow.
- Full-tool sandbox; protected paths.
- Egress proxy with DNS pinning and per-host approvals.
- Secret registry, redaction, env scrubbing.
- Taint tracking, spotlighting, lethal-trifecta escalation.
- MCP tool-description pinning.
- Plugin signing, hash pinning, permission diffs.
- Audit hash chain, encryption at rest, retention and deletion.
- Managed policy later.

Security invariants:

1. No tool without a selected sandbox backend.
2. No policy the backend cannot enforce.
3. No mutating tool without a durable ToolStarted event.
4. No secret in context, log or telemetry.
5. No egress without a record.
6. No auto mode without a sandbox.
7. No project executable config before trust.
8. No plugin/skill/forge tool above the ceiling.
9. No unsupported platform advertised.
10. No silent downgrade.

## 14. Repository layout

Current:

~~~text
coding/
  AGENTS.md
  PRD.md
  Architecture.md
  Rules.md
  Phases.md
  PROGRESS.md
  README.md
  .trail/
  .claude/
  .gemini/
  scripts/
    cargo.ps1
    load-env.ps1
    check-ready.ps1
  vendor/codex/        (evaluation clone, ignored)
~~~

Target after the fork:

~~~text
coding/
  docs/                (spec, baseline, research, plan)
  engine/
    Cargo.toml
    crates/
      ram-protocol/
      ram-events/
      ram-seams/
      ram-runtime/
      ram-core/
      ram-model/
      ram-sandbox/
      ram-tools/
      ram-context/
      ram-rag/
      ram-mcp/
      ram-ext/
      ram-subagents/
      ram-server/
      ram-cli/
      ram-harness/
  scripts/
  vendor/codex/
~~~

Exact fork layout is decided by the Phase 0 fork gate.

## 15. Build and development environment

- Windows 11 25H2 build 26200.9711 x64.
- Rust 1.99.1 MSVC.
- Visual Studio BuildTools 17.14, MSVC 14.44, Windows SDK 10.0.26100.
- Node 24.19, pnpm 11.7, Git 2.55, Python 3.14.
- Cargo wrapper: scripts/cargo.ps1 (loads vcvars64).
- Env loader: scripts/load-env.ps1 (.env.local).
- Readiness: scripts/check-ready.ps1.
- Git remote: https://github.com/suyashkrishangarg/ramharness (private).

## 16. Architecture decisions to record

1. Seam kernel and runtime generation.
2. Event schema and upcasting.
3. Protocol versioning and error registry.
4. Codex fork and Chat Completions restoration.
5. MXC primary and Windows 10 fallback.
6. OpenShell remote role.
7. NIM development provider and production providers.
8. RAG seam pipeline.
9. Plugin/WASM ABI.
10. Config schema and no executable config.
11. Telemetry and audit.
12. Unsafe code policy.
13. Release signing and update metadata.

## 17. What this architecture deliberately avoids

- A container dependency for local use.
- A model-specific core.
- A Bash-only sandbox.
- A monolithic harness that cannot swap providers.
- A UI-first build.
- A hidden event log or unreplayable state.
- A plugin that can replace the security boundary.
