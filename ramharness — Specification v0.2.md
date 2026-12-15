# ramharness — Specification v0.2

**Status:** Architecture and provider revision. Supersedes the architecture and provider choices of v0.1; the functional detail in the baseline remains normative where not contradicted here.
**Date:** 23 October 2026
**Base:** OpenAI Codex CLI fork, pinned and refactored into the ramharness seam kernel
**Baseline:** ramharness — Functional Baseline v0.1
**Companions:** ramharness — Research & Decisions; ramharness — Development Plan v3

---

## 0. Summary

ramharness is a model-agnostic agent engine built as a **seam kernel**. Every capability that might reasonably be replaced — model provider, agent loop, session store, sandbox, filesystem, shell, policy, approval, memory, embeddings, vector store, reranker, subagent provider, workflow engine, code runtime, browser, telemetry — is a seam with a stable definition, one or more providers, and consumers.

The engine is assembled from a profile. A profile selects providers and configuration as data. A session pins a runtime generation, so a provider change never mutates a running turn. The session log is the source of truth; everything the model saw is reconstructable from it.

The codebase starts as a pinned **OpenAI Codex CLI fork** and is refactored into the seam kernel: keep its native MXC/Windows/Linux/macOS sandboxes, protocol, tools, MCP, code mode and subagents; replace its model, context, policy and plugin layers. The first provider is **NVIDIA NIM** (OpenAI-compatible free endpoint) with Nemotron 3.5 Super as the preferred primary when its endpoint is healthy, Nemotron 3.5 Lightning as the operational development default, Nemotron 3 Ultra as the planner fallback and MiniMax 3.1 Flash as the fast fallback. DeepSeek V4.1 Flash is configured but currently times out on the free account. The primary sandbox is **Microsoft MXC** (MIT, Rust, Windows/Linux/macOS), with a Windows 10 AppContainer fallback and OpenShell for remote/container policy. RAG is a swappable pipeline with NIM embeddings as the verified default, local rerank or none until NIM ranking is confirmed, and local/ONNX alternatives.

UI is out of scope until the engine is complete. The product surface is a headless CLI, a JSON-RPC daemon, and TypeScript and Python SDKs.

---

## 1. Product definition

### 1.1 What it is

A headless engine that turns any model into a safe, observable, reproducible coding and knowledge-work agent. It reads and edits code, runs commands, browses, uses MCP tools, delegates to subagents, runs workflows, creates tools at runtime, and runs for hours.

It runs natively on:

- Windows 10 and 11, x64 and ARM64.
- macOS Intel and Apple Silicon.
- Linux x64 and ARM64.

### 1.2 Goals

| ID | Goal | Meaning |
| --- | --- | --- |
| G1 | Best-in-class task success | Beat Claude Code on same-model benchmarks, then cost. |
| G2 | True swappability | Every provider can be replaced by config or plugin without changing consumers. |
| G3 | Native safety | Full-tool sandboxing on all three OSes, including native Windows 10/11 ARM64. |
| G4 | Reproducibility | Event-sourced replay, fork, audit, and trace-published evals. |
| G5 | Orchestration at scale | Parallel tools, 8 default subagents, 100+ agent workflows, teams. |
| G6 | Openness | Apache-2.0 core, open protocol, SDKs, self-host and air-gap. |
| G7 | Provider breadth | NIM, Anthropic, OpenAI, Google, DeepSeek, OpenAI-compatible, local. |

### 1.3 Non-goals

- Training or hosting models.
- Building a UI in this program.
- Defending against a hostile local root user.
- Reimplementing every OS sandbox when MXC provides one.
- Supporting every Windows Server or Linux distribution at launch.
- Matching every Claude Code cloud feature before engine GA.

---

## 2. The seam kernel

### 2.1 Three roles

A seam has exactly three roles:

1. **Definition:** a trait and typed vocabulary. It owns the service key and the contract.
2. **Provider:** one or more implementations of the trait.
3. **Consumer:** code that depends on the trait, never on a provider.

A definition without a provider is a configuration error. Two providers for a single-slot seam is a load error. Multi-provider seams (subagents, tools, retrieval sources) are explicitly registered by name.

### 2.2 Kernel versus seams

The **kernel** is the small trusted layer that cannot be replaced at runtime:

- event envelope and session log append,
- runtime generation and provider registry,
- cancellation and resource accounting,
- the tool dispatch state machine,
- policy enforcement points,
- the protocol server.

Everything else is a seam. "Everything is a plugin" is the right ambition, but a security boundary cannot be a plugin. The kernel is small, audited and versioned; the seams are broad.

### 2.3 Runtime generation

A profile is compiled into a **RuntimeGeneration**: a map from seam key to provider instance plus configuration. A session pins the generation at creation. Provider swaps at runtime create a new generation; existing sessions keep the old one until they end or explicitly migrate. This avoids live dependency epochs and the bugs that come with swapping a provider mid-turn.

Each generation records a hash of the provider graph and config. The session log records the generation hash. Replay uses the recorded generation or a compatible migration.

### 2.4 Configuration is data

Profiles and bundles are TOML, validated by a JSON Schema. There is no JavaScript-eval tag, no eval, no arbitrary code at boot. A provider is selected by name; its configuration is a typed table.

Example shape:

~~~toml
[profile]
name = "default"
extends = ["base", "coding"]

[providers.llm]
default = "nim/nemotron-3.5-lightning"
planner = "nim/nemotron-3-ultra"
fallback = ["nim/minimax-m3.1-flash", "openai/gpt-6.1", "anthropic/opus-5.5"]
pending = ["nim/deepseek-v4.1-flash"]

[providers.sandbox]
backend = "mxc"
fallback = ["windows-appcontainer"]
network = "proxy"

[providers.embedding]
default = "nim/nemotron-3-embed-1b"
fallback = ["local/fastembed"]

[providers.vector_store]
default = "sqlite-vec"

[providers.reranker]
default = "local/cross-encoder"
fallback = ["none"]
~~~

### 2.5 Dynamic plugins

Runtime code loading is limited to the extension surface:

- WASM components for tools, hooks, reducers and retrieval providers, with a versioned WIT world and capability grants.
- Process plugins for tools and MCP servers, speaking JSON-RPC, sandboxed by the same policy.
- No dynamic loading of the agent loop, policy engine or kernel.

This gives extensibility without letting a plugin replace the security boundary.

### 2.6 Session log invariant

**Model-visible implies logged.** Every prompt section, tool schema, skill body, memory entry, injected note and model response is an event or is derivable from events. History is derived from the log, never stored separately. Failed attempts are logged without entering history. Fork, resume, replay and audit all read the same log.

---

### 2.7 Base fork

The first repository is a pinned fork of the OpenAI Codex CLI (Apache-2.0). It contributes the native MXC/Windows/Linux/macOS sandbox stack, app-server and protocol, tools, PTY and process supervision, MCP client, code mode and subagent runtime.

ramharness replaces the model provider layer, prompt/context layer, session-log semantics, policy engine, plugin/seam layer and branding. The fork stops tracking upstream after the pin; only security fixes are cherry-picked.

Phase 0 has a hard gate: if the Codex core is too coupled to OpenAI models or prompts to refactor cleanly, the project falls back to a new Rust kernel and vendors only the Apache-2.0 sandbox/protocol crates.

## 3. Seam catalog

The catalog is the product's parts list. Each row is a definition with at least one provider and at least one consumer.

| Seam | Definition | Default providers | Consumers |
| --- | --- | --- | --- |
| llm | chat/stream/tool model interface | NIM, Anthropic, OpenAI, Google, OpenAI-compatible, local | agent loop, compaction, subagents |
| model_router | role to model mapping, cascade, budgets | static, cascade, cost-aware | agent loop, subagents |
| tokenizer | token counting | tiktoken, HF tokenizers, provider count, heuristic | context ledger, compaction |
| agent_loop | turn/step state machine | standard, plan-first, best-of-N | sessions, workflows |
| session_store | append-only session log | JSONL segments, in-memory, replay | every consumer |
| event_index | query/index over events | SQLite FTS5, in-memory | search, inspector, eval |
| blob_store | content-addressed payloads | filesystem, S3 | artifacts, outputs, snapshots |
| workspace | file read/write/edit/stat/hash | local, MXC container, remote | file tools, git, LSP |
| fs | raw filesystem operations | local, MXC, remote | workspace, skills, plugins |
| subprocess | process spawn/stream/PTY | local, MXC, remote | shell, LSP, MCP stdio, hooks |
| shell | bash, PowerShell, cmd parsing/execution | native, MXC, remote | bash tool, hooks |
| sandbox | policy, isolation, network proxy | MXC, Windows AppContainer, OpenShell, none | subprocess, tools, browser |
| policy | allow/ask/deny decisions | rule engine, managed policy, classifier | dispatch, hooks, MCP |
| approval | request/resolve/timeout | protocol client, headless, auto | dispatch |
| secrets | keychain and injection | OS keychain, MXC/provider broker, env | tools, providers, hooks |
| egress | proxy, DNS pinning, ledger | MXC proxy, OpenShell proxy, direct | shell, web, browser, MCP |
| tools | registry and execution | built-ins, MCP, forge, plugin | agent loop |
| edit | match/diff/patch | exact/fuzzy, apply_patch | file tools |
| git | status/diff/commit/worktree/checkpoint | gix, git CLI | checkpoints, tools, workflows |
| context | assembly, reducers, budget | standard, aggressive, custom | agent loop |
| compaction | summarize/evict/rehydrate | LLM summary, deterministic, hybrid | context |
| memory | scratchpad, persistent, team | file, SQLite, vector, remote | context, tools |
| skills | discovery/load/execute | filesystem, plugin, registry | context, agent loop |
| hooks | lifecycle interception | command, HTTP, prompt, agent, WASM | every stage |
| mcp | client/server/transport/auth | rmcp, custom | tools, resources, prompts |
| plugins | install/load/verify | WASM, process, manifest | tools, hooks, providers |
| forge | tool creation/versioning | script, template, HTTP, WASM, workflow | tools |
| code_runtime | scripted tool orchestration | QuickJS, Python, Node, WASM | code mode, workflows |
| subagents | delegate to child agents | in-process, worktree, container, Claude Code, Codex, DSH, ACP | agent loop, workflows |
| workflow | scripted/DAG orchestration | native DAG, QuickJS, process | tools, goals, schedules |
| goals | long-horizon objective state | standard, verifier | agent loop, scheduler |
| scheduler | cron/triggers/queues | local, daemon, remote | goals, workflows |
| retrieval | candidate generation | BM25, vector, hybrid RRF, graph | codebase search, RAG |
| embedding | text/image vectors | NIM, OpenAI, Google, Cohere, local ONNX | vector store, retrieval |
| vector_store | ANN index | SQLite-vec, LanceDB, Qdrant, pgvector | retrieval |
| reranker | precision rerank | NIM, Cohere, local cross-encoder, none | retrieval |
| document_loader | files, PDFs, HTML, git | local, web, S3, connectors | RAG |
| chunker | syntax/semantic splitting | tree-sitter, heading, fixed | RAG |
| citation | source spans and hashes | SQLite | RAG, review |
| lsp | language server lifecycle | local, remote | diagnostics, symbols |
| browser | CDP automation | Chromium, Playwright, remote | web tasks |
| web | fetch/search | NIM, Brave, Tavily, SearXNG, MCP | research |
| artifact | large outputs and files | blob store, filesystem | tools, UI |
| telemetry | traces/metrics/audit | OTLP, local, no-op | operations |
| protocol | JSON-RPC transports | stdio, UDS, TCP, WS, HTTP+SSE | clients, SDKs |

The full provider matrix and capability flags live in the provider registry schema. A provider that cannot honor a policy fails at assembly.

---

## 4. Model provider layer

### 4.1 NIM first

- Endpoint: https://integrate.api.nvidia.com/v1
- Auth: NVIDIA_API_KEY
- Preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b (stronger than Lightning; listed but returns HTTP 500 on this account, so a health probe gates use)
- Operational default: nvidia/nemotron-3.5-lightning-30b-a3b (verified tool calls, fast, 1M context)
- Planner fallback: nvidia/nemotron-3-ultra-550b-a55b (verified, slow)
- Fast fallback: minimaxai/minimax-m3.1-flash (verified, fast)
- Pending: deepseek-ai/deepseek-v4.1-flash (timed out twice at 60 s on this account)
- Embeddings: nvidia/nemotron-3-embed-1b (verified, 2048 dimensions, input_type required)
- Rerank: local cross-encoder or none until NIM ranking is verified; the hosted /v1/ranking route returned 404
- Free tier: phone verification, roughly 40 RPM, model access and context limits vary by account
- Key handling: env or OS keychain only; never commit or log; rotate after development
- NIM is for testing and development. OpenAI and Anthropic are first-class production providers from the same seam; NIM is not the production dependency.
- Codex fork constraint: current Codex only supports the OpenAI Responses wire API. NIM is Chat Completions. Decision: restore a Chat Completions wire path in the fork; use a gateway only in the Harness Lab to run Claude Code against NIM. Anthropic Messages needs an adapter.

The NIM adapter speaks OpenAI Chat Completions and translates to the internal message model. It supports streaming, tool calls, parallel tool calls, reasoning content, usage, stop reasons and images where the model supports them.

### 4.2 Other providers

- Anthropic Messages, including thinking signatures and cache breakpoints.
- OpenAI Responses and Chat Completions.
- Google Gemini.
- OpenAI-compatible gateways, vLLM, SGLang, LM Studio, Ollama, OpenRouter.
- Local in-process models later.

### 4.3 Profiles

A profile describes a model family: context window, effective context, max output, tool calling mode, parallel tools, images, reasoning mode, caching mode, quirks, edit format, prompt variant, compaction thresholds, repair level and sampling. Profiles are data, versioned and evaluated. The router maps roles (main, planner, explorer, executor, reviewer, summarizer, title, classifier) to profiles.

### 4.4 Same-model benchmarking

NIM's hosted endpoint is Chat Completions. Claude Code needs Anthropic Messages and Codex prefers Responses. The Harness Lab uses a compatibility gateway that translates both to NIM and records every translation. This makes same-model comparisons possible and auditable. If a full-fidelity translation is impossible, the report labels the limitation rather than hiding it.

### 4.5 Usage and cost

Every request records input, output, cache read/write, reasoning and provider-reported usage. A versioned price table computes cost. Budgets are enforced before and after a request. The router can cascade from a cheap executor to a strong planner when a task fails or a step is flagged hard.

---

## 5. Sandbox and platform layer

### 5.1 MXC primary

Microsoft MXC is the primary local sandbox:

- Windows 11 x64/ARM64: processcontainer (AppContainer + Low Integrity), Windows 11 24H2/25H2/26H2/26H1 servicing builds.
- Linux x64/ARM64: bubblewrap; lxc/microvm/hyperlight alternatives.
- macOS x64/ARM64: Seatbelt.
- Filesystem allow/deny, network egress/proxy, UI policy, PTY, lifecycle.

The engine uses mxc-sdk directly. OpenShell is not required for local single-user work. MXC's Rust SDK is synchronous, so calls run on a dedicated blocking pool or per-sandbox thread; the async reactor is never blocked.

### 5.2 Windows 10 fallback

MXC does not support Windows 10. The fallback is AppContainer + Low Integrity + Job Object + ACLs:

- Per-session AppContainer profile.
- ACL grants only on workspace, temp and explicit toolchain paths.
- Low Integrity token and security capabilities.
- Job Object with kill-on-close, active process, memory and CPU limits.
- No network by default. An optional elevated strict tier registers a loopback exemption and WFP/firewall rules for a host proxy.
- Explicit unsandboxed mode only with user approval, never in locked mode.

If the requested policy cannot be enforced, fail closed.

### 5.3 OpenShell

OpenShell is the remote/container layer:

- remote OpenShell gateway for cloud/CI/multi-tenant,
- MXC integration on Windows 11,
- policy, credentials, OCSF logs and audit for remote,
- container/VM isolation for untrusted workloads.

It is optional locally and required for remote. Its telemetry is disabled.

### 5.4 Platform matrix

| Platform | Version | Arch | Backend | Network |
| --- | --- | --- | --- | --- |
| Windows 11 | 26100/26200/26300/28000+ | x64, ARM64 | MXC processcontainer | proxy |
| Windows 10 | 22H2 | x64, ARM64 | AppContainer | deny by default; elevated strict proxy optional |
| macOS | 13+ | Intel, Apple Silicon | MXC Seatbelt | proxy |
| Linux | 5.13+ (6.2+ best) | x64, ARM64 | MXC bubblewrap | proxy |

### 5.5 All tools inside the boundary

File tools, shell, MCP servers, hooks, plugins, forge tools and browser run inside the sandbox or are mediated by the same policy and audit. There is no Bash-only sandbox split. This is a deliberate difference from Claude Code.

### 5.6 Security invariants

1. No tool executes without a selected sandbox backend.
2. No policy the backend cannot enforce is accepted.
3. No mutating tool without a durable ToolStarted event.
4. No secret in context, log or telemetry.
5. No egress without a record.
6. No auto mode without a sandbox.
7. No project executable config before trust.
8. No plugin, skill or forge tool above the session ceiling.
9. No unsupported Windows build advertised as supported.
10. No silent downgrade; fail closed with a reason.

---

## 6. RAG and retrieval

### 6.1 Pipeline

The RAG pipeline is a seam graph:

1. DocumentLoader discovers files, PDFs, HTML, notebooks and git content.
2. Chunker splits with tree-sitter syntax and headings.
3. EmbeddingProvider produces vectors.
4. VectorStore stores them with metadata.
5. LexicalIndex provides BM25.
6. Retriever fuses lexical and vector candidates (RRF).
7. Reranker orders the final candidates.
8. ContextAssembler fits the token budget and attaches citations.
9. CitationStore records source, range and hash.

### 6.2 Defaults and swaps

| Component | Default | Swaps |
| --- | --- | --- |
| Embedding | NIM nemotron-3-embed-1b (verified) | NIM 8B, OpenAI, Google, Cohere, Voyage, local ONNX, fastembed |
| Vector store | SQLite-vec | LanceDB, Qdrant, pgvector, Milvus, in-memory |
| Lexical | SQLite FTS5 | Tantivy, Elasticsearch |
| Rerank | local cross-encoder or none until NIM ranking is verified | NIM rerank, Cohere, local cross-encoder, none |
| Chunker | tree-sitter + headings | fixed, semantic, AST |
| Retriever | hybrid RRF | lexical, vector, graph |

### 6.3 Rules

- Changing the embedding model creates a new index generation; no silent dimension mismatch.
- Every result carries provenance and hash.
- RAG is local-first; API embedding is opt-in.
- Indexing is incremental, cancellable and budgeted.
- Retrieval is evaluated separately from generation: recall, MRR, faithfulness, citation accuracy, latency, cost.

---

## 7. Agent loop, tools and orchestration

### 7.1 Agent loop

The standard loop is a provider behind the agent_loop seam. It runs:

- budget check,
- steering drain,
- compaction if needed,
- context assembly,
- model stream,
- tool dispatch (parallel where safe),
- result reduction,
- loop/stall detection,
- verification and finishing gate.

Alternative loops (plan-first, best-of-N, Ralph-style fresh-agent rounds) are providers, not forks.

### 7.2 Tool pipeline

Every call passes:

parse -> validate -> normalize -> classify -> hooks -> policy -> approval -> checkpoint -> execute -> reduce -> log -> return.

The pipeline is a typed state machine. A failure at any stage becomes a model-visible error with a remedy. No stage can be skipped for mutating calls.

### 7.3 Parallel tool calls

The scheduler runs non-conflicting calls concurrently, serializes conflicts, preserves call-order results and supports eager dispatch for reads. Conflicts are typed resources, not string prefixes: paths (handle-canonicalized), shell sessions, ports, git index, browser tabs, databases. Unknown conflicts serialize.

### 7.4 Subagents

Subagent providers:

- in-process spawn,
- fork (inherit context),
- worktree (git isolation),
- MXC/OpenShell container (strong isolation),
- Claude Code via Agent SDK,
- Codex via app-server,
- DeepSeek Harness via SDK/CLI,
- ACP.

Default concurrency 8, depth 3 with guardrails. Each child has its own log, budget and policy ceiling. Results return a structured summary and artifact ids.

### 7.5 Teams and workflows

- Teams: lead, teammates, shared task list, mailbox, file locks, direct messaging.
- Workflows: native DAG and QuickJS scripts; fan-out, map-reduce, plan-execute-verify, debate, pipeline, migration swarm.
- 100+ agents with fair scheduling, budgets, cancellation and no orphan processes.
- Best-of-N: worktrees, diversified models/prompts, verification filter, judge ranking, merge, cost report.

### 7.6 Goals, schedules, remote

- Goals: objective, criteria, budget, verification, independent verifier, evidence, progress, kill switch.
- Schedules: cron/RRULE, file/git/webhook/CI triggers, run history, idempotency.
- Remote: OpenShell gateway, handoff, attach, secrets re-binding, conflict handling.
- Browser and computer use: CDP, accessibility snapshots, domain policy, per-action approval, VM/container only for computer use unless overridden.

---

## 8. Context, memory and quality

### 8.1 Cache-stable layout

Segments:

1. static system prompt and profile overlay,
2. built-in tool specs in deterministic order,
3. project memory and always-on rules,
4. skills index,
5. deferred tool index,
6. conversation history (append-only, masked by compaction),
7. volatile tail (date, cwd, git, plan, notices).

Rules: deterministic serialization, segments 1-5 change only at documented events, new tools never edit segment 2, volatile data only in segment 7, facts append not patch.

### 8.2 Compaction

Tiers: dedupe, stale eviction, thinking eviction, summarize, hand-off. Summary schema validation, citations, deterministic fallback. Rehydrate plan, scratchpad, active skills and top recent files.

**Prioritized Constraint Ledger.** Explicit user constraints are not retained as unbounded raw text. Each constraint is extracted into an indexed record with an id, source span, priority and status. The ledger is deduplicated and ordered by priority; compaction may summarize prose but must never drop an active constraint. The raw verbatim buffer (the exact user text kept for fidelity) is capped at **15% of usable context**. When the cap forces a reduction, the engine emits a durable `context.reduced` event naming the retained and dropped constraint ids, so replay explains a shorter visible history. The constraint retention test and the cap are C2.5 acceptance criteria.

**Prompt layers.** The Base System Prompt is provider-neutral and stable. Provider-specific guidance (for example Nemotron reasoning/stream quirks or tool-call formatting) lives only in the Provider Profile Overlay selected by the active profile. A separation test fails if provider-specific text appears in the base layer.

### 8.3 Memory

- AGENTS.md/CLAUDE.md chain, nested lazy loading, path rules.
- Session scratchpad.
- Persistent memory with provenance and review.
- Auto-memory off until consent/review UX is validated.
- Memory is semi-trusted, never policy.

### 8.4 Semantic search

On by default. Local NIM embedding or local ONNX, hybrid with BM25, incremental index, deletion, opt-out. Query p95 target under 150 ms on a 100k-file repo.

---

## 9. Security

### 9.1 Trust boundaries

- Engine host: trusted.
- Kernel: trusted, small.
- Providers: trusted code but untrusted data.
- Sandbox: untrusted workload.
- MXC/OpenShell runtime: trusted computing base.
- Plugins: untrusted, capability-granted.
- Model output: untrusted data.

### 9.2 Controls

- Project trust gate.
- Permission modes and rules, deny over ask over allow.
- Full-tool sandbox, protected paths.
- Network egress proxy with DNS pinning and per-host approvals.
- Secret registry, redaction, env scrubbing.
- Taint tracking, spotlighting, lethal-trifecta escalation.
- MCP tool-description pinning.
- Plugin signing, hash pinning, permission diffs.
- Audit hash chain, encryption at rest, retention and deletion.
- Managed policy, SSO, SIEM later.

### 9.3 Prompt injection

Instruction hierarchy, provenance delimiters with per-session tokens, taint labels, compaction-safe taint, the lethal-trifecta rule, client rendering rules, and an injection corpus at 95% blocked/gated.

---

## 10. Extensibility

### 10.1 MCP

Client and server: stdio, streamable HTTP, SSE, OAuth 2.1 PKCE, tools, resources, prompts, logging, progress, cancellation, sampling, elicitation. Latest two revisions. Tool description and schema hashes pinned.

### 10.2 Skills

SKILL.md, YAML frontmatter, progressive disclosure, allowed-tools scoped to session policy and source trust, scripts in sandbox, authoring and eval.

### 10.3 Hooks and commands

All lifecycle events, command/HTTP/prompt/agent/WASM handlers, merge semantics, timeout, fail-open/fail-closed, test command. Custom commands as markdown, namespaced.

### 10.4 Plugins

Manifest, sources, contents, permissions, namespacing, lockfile, install/update/remove/pin, hot reload at session boundaries, signing, WASM and process isolation.

### 10.5 Forge and code mode

Forge creates, tests, versions and registers tools: template, HTTP, script, WASM, MCP, workflow, prompt. Code mode runs QuickJS with typed tool bindings, async bridge, approval suspension, 120 s/64 MB/200-call limits and taint inheritance.

---

## 11. Protocol and SDK

- JSON-RPC 2.0 over stdio, UDS, TCP, WebSocket and HTTP+SSE.
- Version negotiation, capability flags, error registry, idempotency keys, lagged-subscriber resync.
- TypeScript and Python SDKs generated from the protocol.
- In-process custom tools, hooks, permission callback, structured output, async event iterator.
- ACP adapter for editors; MCP server mode for delegation.

---

## 12. Harness Lab

The Harness Lab is part of the engine, not an afterthought.

- Adapters: ramharness, Claude Code, Codex, DeepSeek Harness, Grok Build.
- Compatibility gateway: Anthropic Messages and OpenAI Responses to NIM Chat Completions.
- Suites: Terminal-Bench 2.0, SWE-bench Verified, WinBench, macOS-native, long-horizon, orchestration, injection, RAG.
- Same model, same tasks, same timeout, 5 seeds, paired confidence intervals.
- Full traces, cost, latency, failure taxonomy.
- Public reports with methodology and limitations.

Targets: 68%+ Terminal-Bench 2.0, 76%+ SWE-bench Verified, 0.9x cost, 90% WinBench, zero escapes, 95% injection.

---

## 13. Performance and operations

| Metric | Target |
| --- | --- |
| Cold start | under 150 ms engine-only |
| Idle RSS | under 60 MB engine-only |
| Turn overhead | under 5 ms p50 |
| Tool dispatch | under 1 ms p50 |
| Event log | over 50k events/s with turn fsync |
| Native sandbox exec | under 20 ms p50 warm |
| MXC create | under 500 ms p50 |
| Semantic query | under 150 ms p95 |
| Crash-free | 99.9% |
| Resume | 100% chaos |

Observability: tracing spans, OTLP, audit, cost ledger, sandbox logs, egress ledger, provider health.

---

## 14. Migration from v0.1

The functional baseline remains valid for tool catalogs, event kinds, context rules, security controls and protocol methods, except:

1. Architecture: replaced by the seam kernel and runtime generation.
2. Model provider: NIM first.
3. Sandbox: MXC primary; Windows 10 AppContainer fallback; OpenShell remote.
4. RAG: configurable seam pipeline, not a fixed index.
5. Orchestration: subagent providers include Claude Code, Codex and DSH.
6. UI: removed from the engine program.
7. Benchmark: Harness Lab is a release gate.
8. Config: no executable expressions.
9. Platform matrix: Windows 10/11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM.

---

## 15. Open questions

1. Codex fork gate: keep and refactor, or fall back to a new kernel after the Phase 0 spike.
2. Default NIM model once DeepSeek V4.1 Flash is healthy: DeepSeek, Nemotron 3 Ultra, or MiniMax 3.1 Flash.
3. Windows 10 fallback: network-off default vs elevated strict proxy.
4. First vector store: SQLite-vec vs LanceDB.
5. Compatibility gateway: Rust vs pinned LiteLLM.
6. Team size and start date.

---

## 16. Bottom line

ramharness v0.2 is a seam-first Rust engine with a small trusted kernel, a broad provider catalog, native MXC sandboxing on all three OSes, a Windows 10 fallback, a NIM-first model layer, a fully swappable RAG pipeline, and a Harness Lab that measures the claim.

The next document is the phase plan.
