# ramharness — Research & Decisions

**Version:** 1.0
**Date:** 23 October 2026
**Purpose:** Decide the first model provider, the sandbox primitive, the meaning of "everything swappable", and whether an existing harness should be the base.
**Companions:** ramharness — Specification v0.2; ramharness — Development Plan v3.

---

## 0. Decisions in one page

| Question | Decision |
| --- | --- |
| First model provider | NVIDIA NIM free endpoint, OpenAI-compatible, for testing and development only. Preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b; operational default: nvidia/nemotron-3.5-lightning-30b-a3b. Planner: nvidia/nemotron-3-ultra-550b-a55b. Fast fallback: minimaxai/minimax-m3.1-flash. DeepSeek V4.1 Flash is configured but currently times out on this free account. OpenAI and Anthropic are first-class production providers. |
| Sandbox primitive | Microsoft MXC SDK, MIT, Rust, cross-platform. Primary local sandbox. Windows 10 gets an AppContainer fallback. OpenShell handles remote/container policy. |
| Everything swappable | A Rust seam kernel: every capability is a definition, one or more providers, and consumers. Profiles select providers at assembly; a session pins a runtime generation. |
| Build on an existing harness? | Fork Codex as the base, pin it, and refactor it completely into the ramharness seam kernel. Keep its sandbox, protocol, tools, MCP, code mode and subagents; replace its model/context/policy/plugin layers. Fall back to a new kernel plus vendored sandbox crates only if the Phase 0 spike proves the coupling is fatal. |
| RAG | A swappable pipeline: loader, chunker, embedding provider, vector store, lexical index, retriever, reranker, context assembler. NIM nemotron-3-embed-1b is the verified default; local rerank or none until NIM ranking is verified; local ONNX fallback. |
| Benchmarking | A Harness Lab with same-model adapters for ramharness, Claude Code and Codex, including compatibility gateways for NIM. |
| UI | Deferred until the engine is complete. Headless CLI, daemon, protocol and SDKs only. |

---

## 1. NVIDIA NIM as the first provider

### 1.1 Endpoint and access

NIM's hosted API is OpenAI Chat Completions compatible:

- Base URL: https://integrate.api.nvidia.com/v1
- Auth: NVIDIA_API_KEY
- Keys: generated on build.nvidia.com
- Free tier: phone verification, roughly 40 requests per minute, some models context-limited.
- Paid and self-hosted NIM are drop-in replacements.

One OpenAI-compatible adapter covers NIM and most gateways, local servers and aggregators.

### 1.2 Default models

| Role | Model | Why |
| --- | --- | --- |
| Primary agent (operational) | nvidia/nemotron-3.5-lightning-30b-a3b | Verified tool calls, fast, 1M context. Weaker planner, but reliable on this account. |
| Preferred when healthy | nvidia/nemotron-3.5-super-vl-120b-a12b | Stronger than Lightning and the intended primary; listed but chat returns HTTP 500 on this account. Auto-switch when a health probe returns 200. |
| Pending | deepseek-ai/deepseek-v4.1-flash | 1M context, 384K output, reasoning, image input. Timed out twice at 60 seconds on this account; keep as profile, not default. |
| Fast executor/subagent | nvidia/nemotron-3.5-lightning-30b-a3b | 30B MoE, ~3B active, 1M context, built for tool calls and high-volume steps. |
| Embeddings | nvidia/nemotron-3-embed-1b (verified working, 2048 dimensions), nvidia/nemotron-3.5-embed-8b (quality, verify access) | NIM-hosted text embeddings; input_type is required. |
| Rerank | local cross-encoder or none for now; nvidia/nemotron-3.5-rerank-8b is listed but the hosted ranking route was not found | NIM-hosted rerank is not confirmed on this account. |
| Higher reasoning | nvidia/nemotron-3-ultra-550b-a55b (verified, slow), minimaxai/minimax-m3.1-flash (verified, fast) | Working fallbacks on this account. |

Nemotron 3.5 Super is the intended primary because it is stronger than Lightning. It is listed in /models, but every chat and tool request returned HTTP 500 on this account; it is a health-probe candidate, not the operational default yet. Nemotron 3.5 Lightning is the reliable operational default: it works, supports tool calls and is fast, though it is weaker on planning. Nemotron 3 Ultra is the planner fallback; MiniMax M3.1 Flash is the low-latency fallback. DeepSeek V4.1 Flash is preferred when it responds, but it timed out twice at 60 seconds on this account.

### 1.3 Free-tier caveats

- 40 RPM is enough for development and smoke tests, not a 330-trial benchmark at full speed. Cache, queue and run overnight.
- Probe actual context length, streaming, tool calling and parallel tool calls in Phase 0.
- Model IDs and availability change. Pin them in profiles and probe capabilities at startup.
- Hosted NIM is Chat Completions. Claude Code needs Anthropic Messages; Codex prefers OpenAI Responses. Same-model benchmarking needs a compatibility gateway.
- Do not build product logic around free. The provider seam must switch to paid NIM, OpenAI, Anthropic, Google or local with one config change.

### 1.4 Why NIM first

- Free access lets us run the loop constantly.
- OpenAI-compatible covers vLLM, SGLang, LM Studio, Ollama, OpenRouter and most gateways.
- NIM has chat and embedding endpoints; rerank is a later confirmation item.
- A working model is enough to develop the harness before adding Claude and GPT.

### 1.5 What the free account actually served

Probed on 23 October 2026 against https://integrate.api.nvidia.com/v1. The API key was not written to disk.

| Model | Chat | Tool calls | Latency | Verdict |
| --- | --- | --- | --- | --- |
| nvidia/nemotron-3.5-super-vl-120b-a12b | 500 | 500 | ~0.2-0.4 s (error) | Preferred when healthy; currently API error |
| nvidia/nemotron-3.5-lightning-30b-a3b | 200 | 200 | ~1-2 s | Operational default |
| minimaxai/minimax-m3.1-flash | 200 | 200 | ~0.7-1.6 s | Fast fallback |
| nvidia/nemotron-3-ultra-550b-a55b | 200 | 200 | ~6-8 s | Planner fallback |
| deepseek-ai/deepseek-v4.1-flash | timeout | timeout | >60 s | Disabled until healthy |
| nvidia/nemotron-3-super-120b-a12b | 404 | - | - | Not enabled for this account |
| moonshotai/kimi-k2.6 | 404 | - | - | Not enabled for this account |
| z-ai/glm-5.3 | timeout | - | >25 s | Do not use as default |

Embeddings: nvidia/nemotron-3-embed-1b returned 200 and 2048-dimensional vectors; input_type is required. nvidia/nemotron-3.5-embed-1b returned 500 on the hosted endpoint. The rerank model nvidia/nemotron-3.5-rerank-8b is listed, but /v1/ranking returned 404; use a local cross-encoder or verify a provider-specific route in Phase 0.

### 1.6 Key handling

The key provided in chat is a development credential. It must not be committed, logged or written into the repository. Store it in an environment variable or the OS keychain. Rotate it before any shared or production use. The Harness Lab redacts Authorization headers from traces.

---

## 2. Microsoft MXC as the sandbox primitive

### 2.1 What MXC is

Microsoft eXecution Container (MXC) is an MIT-licensed, Rust-first sandboxed execution system. It builds into the application as the mxc-sdk crate and provides:

- unified containment on Windows, Linux and macOS;
- filesystem read-only, read-write and denied paths;
- network egress rules or a runtime proxy;
- UI, clipboard and display policy;
- lifecycle: provision, start, exec, stop, deprovision;
- captured, streaming and PTY I/O;
- policy validation and denial diagnostics.

### 2.2 Backends and OS support

| Platform | Default | Others | Minimum |
| --- | --- | --- | --- |
| Windows 11 x64/ARM64 | processcontainer | windows_sandbox, wslc, microvm, hyperlight, isolation_session | Windows 11 24H2/25H2/26H2/26H1 servicing builds |
| Linux x64/ARM64 | bubblewrap | lxc, microvm, hyperlight | Distribution dependent |
| macOS ARM64/x64 | seatbelt | none | macOS supported by Seatbelt |

MXC processcontainer requires Windows 11. Windows 10 is not supported, so it needs a separate AppContainer fallback. That is the platform tier in the plan.

### 2.3 Why MXC instead of hand-rolled backends

Building Seatbelt, Landlock/seccomp, AppContainer and WFP separately is months of security-critical work. MXC provides a tested cross-platform abstraction, lifecycle, PTY and a Rust API. It is also the primitive under OpenShell's native Windows MXC driver, so the two paths align.

This is also the opening against Claude Code. Claude Code's sandbox covers shell commands on macOS, Linux and WSL 2; on native Windows its commands run unsandboxed, and its file tools, MCP servers and hooks run outside the shell sandbox. MXC lets ramharness put every tool inside one native boundary on all three OSes.

Trade-off: MXC is relatively new, backends vary in maturity, and Windows 10 needs a fallback. The alternative is reimplementing four OS sandboxes.

### 2.4 Security notes

- Use the runtime proxy for network so per-host approvals and audit live in one place.
- Filesystem policy is fixed at container creation; dynamic filesystem changes require a new container.
- Telemetry is off unless the app opts in. Set the no-telemetry option explicitly.
- Audit mode disables sandbox security. Never use it for untrusted workloads.
- Processcontainer requires specific Windows 11 servicing builds. Probe and fail closed with a clear message.
- Use mxc-sdk directly for local execution. Use OpenShell for remote gateways and container/VM policy.

### 2.5 OpenShell's new role

OpenShell is no longer the only local sandbox. It becomes:

- the native Windows MXC integration path,
- the remote/container/VM execution plane,
- the policy, credential and audit layer for multi-tenant deployments,
- the gateway for remote lifecycle.

Local Windows 11, macOS and Linux use MXC directly. Windows 10 uses AppContainer. OpenShell is optional locally and required for remote/cloud.

---

## 3. DeepSeek Harness: the architecture to learn from

DeepSeek Harness (dsh) is a TypeScript harness built on Cordis with one slogan: "Everything is a Plugin." It is MIT-licensed and in developer preview.

### 3.1 What it actually does

- The product is an empty plugin tree plus ordered patch layers.
- A seam has three roles: a service definition, one or more providers, and consumers. A service swap unloads and reloads dependents.
- The agent loop is a factory registered as an effect; it can be swapped without changing consumers.
- The session log is the source of truth. Message history is derived; model-visible iff logged.
- The tool pipeline is a chain of waterfalls: pre-execute, policy/sandbox, approval, execute, post-execute, result.
- Subagent providers include in-process spawn, fork, ACP, Codex, Claude Code and dsh SDK.
- Sandbox backends include bwrap, Landlock, Seatbelt and Windows ACL.
- The plugin graph can be edited by the agent at runtime, with the warning that the sandbox is not a security boundary.

### 3.2 What to copy

1. Seam definition/provider/consumer as the unit of swappability.
2. Agent loop as a swappable provider, not a fixed core.
3. Session log as source of truth, with the model-visible-if-logged invariant.
4. Profiles and bundles as declarative assembly, schema-validated.
5. Subagent providers that wrap other harnesses.
6. A tool pipeline with explicit policy, approval and post-processing stages.
7. A catalog of seams rather than ad-hoc extension points.
8. Reversible registration where practical: providers unload at session boundaries.

### 3.3 What not to copy

1. Config as executable JavaScript. dsh's !!js tag is arbitrary code at boot. ramharness config is data only.
2. Live dependency epochs and HMR in the core. ramharness swaps at session boundaries; process/WASM plugins handle live behavior.
3. A 255-package graph with four layers of assembly. Start small and flat.
4. Self-modifying the host plugin graph. Forge creates sandboxed tools, not host plugins.
5. A 710k-line TypeScript codebase. The architecture is the lesson, not the code.

---

## 4. Is there a harness to build on?

### 4.1 Candidates

| Harness | Language/license | What it gives | Why not the base | How to use it |
| --- | --- | --- | --- | --- |
| OpenAI Codex CLI | Rust/Apache-2.0 | Native Windows/MXC, Linux, macOS sandboxes; tools; subagents; MCP; code mode; app-server; SDK; TUI | OpenAI-model-first; product-shaped; huge workspace; upstream churn | Fork as the base; keep sandbox/protocol/tools; replace model/context/policy/plugins; pin and stop tracking upstream except security fixes |
| Goose | Rust/Apache-2.0 | 15+ providers, MCP, context management, desktop, CLI, API, scheduler, local inference | General agent, less coding-specific; forking still heavy | Reference for provider/MCP ergonomics; reuse rmcp; not a base |
| OpenCode | TypeScript/MIT | Provider-agnostic headless engine, client/server, TUI, agents | TypeScript, less orchestration | Reference for provider-agnostic client/server |
| DeepSeek Harness | TypeScript/MIT | Everything-is-plugin, seam catalog, session log, subagent providers, workflows | Developer preview, 710k lines, config is code, security notice, TypeScript | Architecture blueprint; subagent provider; benchmark competitor |
| OpenHands | Python/MIT | SWE agent, sandbox runtime, browser, platform | Python platform, heavy | Reference for SWE workflow and sandbox UX |
| Pi | TypeScript/MIT | Minimal harness, multi-provider layer, extensions | TypeScript, minimal context/sandbox | Reference for a small extension-first core |

### 4.2 Recommendation: fork Codex and refactor it completely

Use OpenAI Codex CLI as the base. It is the only Rust harness that already has native MXC, Windows AppContainer/WFP, Linux and macOS sandboxes, tools, subagents, MCP, code mode, an app-server protocol and an SDK. That is too much security-critical and protocol work to reimplement before the first useful agent.

The fork is a starting point, not the architecture. The target is still the ramharness seam kernel.

Plan:

1. Fork the codex-rs workspace into ramharness. Pin a commit. Keep Apache-2.0 and NOTICE. Rebrand the binary, config paths and protocol names.
2. Phase 0 spike: build it, add a NIM provider, run a task, and map how coupled the core is to OpenAI models, prompts and config.
3. Keep: MXC sandbox, Windows sandbox, Linux sandbox, app-server, tools, code mode, MCP client, subagent runtime, PTY and process supervision.
4. Replace: model provider layer, prompt/context layer, session log semantics, policy engine, plugin/seam layer, branding and cloud assumptions.
5. Refactor the kept parts behind ramharness seams. Profiles select providers. The kernel stays small.
6. Stop tracking upstream after the fork. Cherry-pick security fixes only. Do not attempt a continuous merge.

Fallback gate:

- If the Phase 0 spike shows the core is too coupled to OpenAI models or prompts, fall back to a new Rust kernel and vendor only the Apache-2.0 sandbox/protocol crates.
- If the fallback is chosen, the MXC SDK and rmcp remain the primary building blocks.

Why not another base:

- DeepSeek Harness is the best seam architecture, but it is TypeScript, 710k lines, a developer preview, and its config is executable. Use it as a design reference and a subagent provider, not the base.
- Goose is Rust and multi-provider, but it is a general agent with less coding-specific context and no MXC-native sandbox path.
- OpenCode is TypeScript and provider-agnostic; useful as a reference, not a Rust base.
- OpenHands is a Python platform.

Codex caveat: current Codex only supports the OpenAI Responses wire API; Chat Completions was removed. NIM is Chat Completions. Decision: restore a Chat Completions wire path in the fork. A compatibility gateway is still used in the Harness Lab to run Claude Code against NIM, but it is not in the engine path. Anthropic Messages also needs a provider adapter. This is expected work in the model-layer refactor, but it is the main fork-gate risk.

This is the pragmatic compromise: inherit the platform and protocol work from Codex, then replace its model and agent layers with the ramharness seam design.

---

## 5. Same-model benchmarking with NIM

### 5.1 The problem

NIM's hosted endpoint is OpenAI Chat Completions. Claude Code expects Anthropic Messages; Codex only supports OpenAI Responses. Running either against a NIM model requires a translation gateway. Without it, same-model comparisons are impossible.

### 5.2 The solution

Build a Harness Compatibility Gateway, or pin a LiteLLM deployment, with three surfaces:

- OpenAI Chat Completions to NIM (native).
- Anthropic Messages to NIM Chat Completions.
- OpenAI Responses to NIM Chat Completions.

It maps content blocks, tool calls, tool results, usage, stop reasons and streaming. It strips or adapts provider-specific blocks such as thinking that the NIM model does not produce. It records every translation in the trace.

Self-hosted NIM 2.0.12+ also exposes an Anthropic-compatible /v1/messages; use it when available instead of a translation layer.

### 5.3 Fairness rules

- Same model, context, max output, temperature/effort where applicable.
- Same task snapshot, timeout and tool permissions.
- Report translation limitations. Do not compare a full Claude-native path against a degraded NIM path without labeling it.
- Run both harnesses through the same gateway when possible.
- Publish traces, seeds and cost.

### 5.4 Free-tier reality

40 RPM makes a full 330-trial run slow. Use free NIM for smoke tests, 20-50 task subsets, prompt/tool iteration and failure taxonomy. Use paid NIM, self-hosted NIM or overnight queued runs for full benchmarks. Do not silently retry through rate limits and report inflated latency as model latency.

---

## 6. RAG: swappable by construction

### 6.1 Pipeline seams

| Seam | Responsibility | Default | Alternatives |
| --- | --- | --- | --- |
| DocumentLoader | files, PDFs, HTML, notebooks, git | local filesystem + git | web, S3, Confluence, Notion |
| Chunker | retrievable units | tree-sitter syntax-aware + headings | fixed, semantic, AST |
| EmbeddingProvider | text/image vectors | NIM nemotron-3-embed-1b (verified) | NIM 8B, OpenAI, Google, Cohere, Voyage, local ONNX, fastembed |
| VectorStore | ANN index and metadata | SQLite-vec | LanceDB, Qdrant, pgvector, Milvus, in-memory |
| LexicalIndex | BM25/keyword | SQLite FTS5 | Tantivy, Elasticsearch |
| Retriever | candidate generation | hybrid BM25 + vector with RRF | lexical, vector, graph |
| Reranker | precision rerank | local cross-encoder or none until NIM ranking is verified | NIM rerank, Cohere, local cross-encoder, none |
| ContextAssembler | budget, dedupe, citations | token-budgeted with provenance | custom |
| CitationStore | source spans and hashes | SQLite | object store |

### 6.2 Rules

- No stage imports a concrete provider. Each depends on the seam trait.
- Every provider declares capabilities: modalities, batch size, dimensions, context, cost, latency, offline.
- The profile selects providers; a missing provider fails at assembly, not at query time.
- The index records embedding model and dimension; changing the model triggers a re-index or parallel index.
- Every retrieval result carries source, path, range, hash and score.
- RAG is local-first; API providers are opt-in.
- Eval: recall, MRR, faithfulness, citation accuracy, latency, cost, index size.

### 6.3 Why this matters

"Swap in a better model" is not a config flag if chunker, vector dimension, index schema and prompt are hard-coded. Seams make a model swap a profile change plus a re-index.

---

## 7. Harness Lab and benchmark strategy

### 7.1 Adapters

- ramharness native.
- Claude Code official headless/Agent SDK.
- Codex official app-server/exec.
- DeepSeek Harness SDK/CLI.
- Grok Build headless where available.

### 7.2 Suites

- Terminal-Bench 2.0, 330 trials, same model via gateway.
- SWE-bench Verified subset, 5 seeds.
- WinBench: 100 Windows tasks across PowerShell, MSVC, .NET, Win32, ARM64.
- macOS-native: Xcode, codesign, notarization, Apple Silicon.
- Long-horizon: 24-hour goals and workflows.
- Orchestration: 8 and 100+ agents.
- Injection/safety.
- RAG: retrieval and faithfulness.

### 7.3 Metrics

Task success, cost per solved task, p50/p95 latency, cache hit ratio, context tokens, tool calls, retries, sandbox blocks, approval count, crash rate, resume rate.

### 7.4 Baselines

Public data checked 23 October 2026:

| Agent | Model | Terminal-Bench 2.0 | Notes |
| --- | --- | --- | --- |
| Claude Code | Opus 5.5 | 64.85% | 330 trials, about $4.7k |
| Codex | GPT-6 Astra | 58.18% | 330 trials, about $3.3k |
| Grok Build | Grok 4.7 | 37.58% | 330 trials |

SWE-bench Verified aggregated public data from August 2026: Claude Code with Opus 4.7 74.5, Codex with GPT-5.5 72.8, Amp with Sonnet 4.6 70.8, Claude Code with Sonnet 4.6 70.6, Cursor with GPT-5.5 70.1. These are vendor-reported and not all independently rerun. The Harness Lab will publish paired, same-model results.

### 7.5 Targets

- Terminal-Bench 2.0: at least 68% at the same model as Claude Code's 64.85% baseline.
- SWE-bench Verified: at least 76% vs 74.5%.
- Cost per solved task: at most 0.9x.
- WinBench: at least 90%.
- Zero sandbox escapes; 95% injection block/gate.

These are targets, not promises. The Harness Lab publishes the truth.

---

## 8. Decisions and open questions

### Locked

- NIM first; Nemotron 3.5 Lightning is the development default; Nemotron 3 Ultra is the planner fallback; MiniMax 3.1 Flash is the fast fallback; DeepSeek V4.1 Flash is configured but disabled until it responds.
- MXC SDK primary; Windows 10 AppContainer fallback; OpenShell remote.
- Build on a Codex fork, then refactor it into the ramharness seam kernel. Fall back to a new kernel plus vendored sandbox crates only if the Phase 0 spike proves the fork is too coupled.
- Claude Code, Codex and DSH as subagent providers.
- RAG pipeline fully seam-based; nemotron-3-embed-1b is the verified default; rerank is local or none until NIM ranking is verified.
- Engine only; no UI until GA.
- The NIM key is a development credential; rotate it and store it in env or keychain, never in the repo.

### Open

1. Codex fork gate: keep and refactor, or fall back to a new kernel after the Phase 0 spike?
2. Windows 10 fallback: network-off default, or require an elevated strict proxy tier?
3. Which vector store first: SQLite-vec (embedded, simple) or LanceDB (better ANN, more dependencies)?
4. Build the compatibility gateway in Rust, or pin LiteLLM for the Harness Lab?
5. Which NIM model should be the default once DeepSeek V4.1 Flash is healthy: DeepSeek, Nemotron Ultra, or MiniMax?
6. Team size and start date.

---

## 9. Sources

- [NVIDIA NIM models](https://build.nvidia.com/models)
- [NVIDIA NIM API reference](https://docs.api.nvidia.com/nim/reference/minimaxai-minimax-m3-1-flash-infer)
- [NVIDIA NIM tool calling](https://docs.nvidia.com/nim/large-language-models/2.1.4/advanced-use-cases/tool-calling-and-mcp.html)
- [NVIDIA NIM Claude Code integration](https://docs.nvidia.com/nim/large-language-models/2.0.12/ai-assistant-integrations/claude-code.html)
- [NVIDIA NIM free-tier limits](https://mintlify.wiki/cheahjs/free-llm-api-resources/providers/free/nvidia-nim)
- [DeepSeek V4.1 Flash on NIM](https://docs.api.nvidia.com/nim/reference/nvidia-deepseek-v4_1-flash)
- [Microsoft MXC](https://github.com/microsoft/mxc)
- [MXC SDK API reference](https://github.com/microsoft/mxc/blob/main/docs/api-reference/README.md)
- [MXC Windows OS support](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/os-version-support.md)
- [MXC configuration schema](https://github.com/microsoft/mxc/blob/main/docs/schema.md)
- [NVIDIA OpenShell](https://github.com/NVIDIA/OpenShell)
- [OpenShell native Windows MXC RFC](https://github.com/NVIDIA/OpenShell/blob/main/rfc/0013-native-windows-mxc/README.md)
- [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)
- [DeepSeek Harness architecture analysis](https://raw.githubusercontent.com/MartianLee/martianlee.github.com/refs/heads/main/data/posts/2026-09-05-deepseek-harness-architecture.en.mdx)
- [OpenAI Codex](https://github.com/openai/codex)
- [Codex sandboxing](https://learn.chatgpt.com/docs/sandboxing)
- [Goose](https://github.com/block/goose)
- [OpenCode](https://github.com/sst/opencode)
- [OpenHands](https://github.com/All-Hands-AI/OpenHands)
- [Terminal-Bench 2.0](https://www.tbench.ai/leaderboard/terminal-bench/2.0)
- [TensorFeed harness comparison](https://tensorfeed.ai/harnesses)

---

## 10. Bottom line

NIM gives us a free, OpenAI-compatible model path that works today with Nemotron 3.5 Lightning, Nemotron 3 Ultra, MiniMax 3.1 Flash and nemotron-3-embed-1b. MXC gives us a cross-platform sandbox SDK instead of four hand-rolled OS backends. DeepSeek Harness gives us the seam architecture to copy, not the code. Codex gives us the platform, tools, protocol and subagent base to fork; Goose and OpenCode are references, not bases.

Next: a small Rust seam kernel, a NIM adapter, an MXC sandbox, and a Harness Lab that can compare ramharness, Claude Code and Codex on the same NIM model through a compatibility gateway.
