# PRD — ramharness

**Version:** 1.0
**Date:** 24 October 2026
**Status:** Approved for Phase 0
**Owner:** Suyash
**Implementation:** solo human + AI lead agent
**Source of truth:** this PRD, Architecture.md, Rules.md, Phases.md, PROGRESS.md, and the technical specification.

---

## 1. Problem

Coding agents are useful, but the best harnesses are constrained in ways that matter:

- Claude Code does not sandbox native Windows commands at all; its file tools, MCP servers and hooks also run outside the shell sandbox. It is built around Anthropic models.
- Codex is open source and has native sandboxes, but it is OpenAI-model-first and its architecture is product-shaped rather than seam-first.
- Teams cannot easily swap the model, sandbox, retriever, vector store or subagent provider without forking or rewriting.
- Most harnesses do not provide a deterministic, replayable event log that can drive evals, audits and forks.
- Windows is usually a WSL afterthought, even though it is a primary developer platform.

ramharness exists to remove those constraints without giving up safety, quality or speed.

## 2. Vision

Build a model-agnostic agent engine that runs natively on Windows 10/11 x64 and ARM64, macOS Intel and Apple Silicon, and Linux x64 and ARM64; sandboxes every tool; exposes a seam for every replaceable capability; and makes every model-visible input reproducible from an append-only event log.

**One sentence:** the harness that makes any model solve more real tasks, on any operating system, with less cost and more auditability than Claude Code.

## 3. Target users

| Persona | Need | Why ramharness |
| --- | --- | --- |
| Solo developer on Windows | A safe agent that works in PowerShell and MSVC without WSL | Native Windows sandbox and shell support |
| Polyglot developer | One harness for Claude, GPT, Gemini, DeepSeek and local models | Model-agnostic seam and profiles |
| Platform team | Embed an agent in their own product or CI | Open protocol, SDKs, daemon, replay |
| Security-conscious team | Prove what the agent did and limit blast radius | Full-tool sandbox, audit, egress ledger |
| Agent builder | Swap sandbox, retriever, vector store, subagents | Seam kernel and profiles |
| Enterprise pilot | SSO, managed policy, audit, private marketplace | Later phases; not v1 |

## 4. Jobs to be done

1. Fix a failing test or bug in a repository.
2. Implement a feature across multiple files.
3. Explore and explain an unfamiliar codebase.
4. Run a long migration or review with parallel subagents.
5. Research the web and synthesize a cited answer.
6. Operate safely on Windows, macOS and Linux without a container by default.
7. Reproduce a failure from a trace.
8. Swap the model or RAG provider without a rewrite.

## 5. Product principles

1. **Seam-first.** Every replaceable capability has a definition, providers and consumers.
2. **Safe by default.** Full-tool sandbox, deny-by-default network, explicit approvals.
3. **Evidence over claims.** Every benchmark claim has a trace bundle.
4. **Windows first.** Windows 10/11 x64/ARM64 are tier-one.
5. **Model-agnostic.** NIM for development; OpenAI, Anthropic, Google, DeepSeek, compatible and local for production.
6. **Open.** Apache-2.0 core, documented protocol, SDKs, self-host.
7. **Engine first.** No TUI, desktop or web until the engine is trusted.
8. **Small kernel, broad seams.** The security boundary is not a plugin.

## 6. Scope

### 6.1 In scope for engine v1

- Headless CLI, JSON-RPC daemon, TypeScript and Python SDKs.
- Codex fork refactored into a Rust seam kernel.
- Native sandboxing: MXC on Windows 11, Linux, macOS; AppContainer on Windows 10.
- NIM development provider; OpenAI, Anthropic, Google, OpenAI-compatible and local adapters.
- Restored Chat Completions wire path for NIM.
- Read, edit, patch, write, glob, grep, bash, PowerShell, cmd, jobs, git.
- Context engine, compaction, memory, semantic and lexical retrieval.
- Parallel tool calls, subagents, teams, workflows, goals, best-of-N.
- MCP, skills, hooks, plugins, forge, code mode.
- Event log, replay, fork, rewind, checkpoints.
- Harness Lab and public benchmark reports.

### 6.2 Out of scope for engine v1

- Training or hosting models.
- TUI, desktop, web, IDE, mobile.
- Enterprise SSO, managed policy server, marketplace payments.
- Windows Server and every Linux distribution.
- Reimplementing every OS sandbox.

### 6.3 Deferred

- UI (Phase 9).
- Cloud control plane.
- Native Windows ARM64 if no test hardware is available.
- Voice and advanced multimodal.

## 7. Feature requirements

Priority: P0 engine GA, P1 first advanced release, P2 later.

| Area | Requirement | Priority |
| --- | --- | --- |
| Core | Event-sourced session log: segmented, durable, replay, fork, rewind | P0 |
| Core | JSON-RPC over stdio/UDS/TCP/WS/HTTP+SSE | P0 |
| Core | TypeScript and Python SDKs | P0 |
| Models | NIM Chat Completions with tool calling | P0 |
| Models | OpenAI, Anthropic, Google, OpenAI-compatible, local | P0 |
| Models | Profiles, router, cost ledger, cache plan | P0 |
| Models | Restore Codex Chat Completions wire path | P0 |
| Sandbox | MXC on Windows 11, Linux, macOS | P0 |
| Sandbox | Windows 10 AppContainer fallback | P0 |
| Sandbox | All tools inside the policy boundary | P0 |
| Tools | Read/edit/patch/write/glob/grep/list | P0 |
| Tools | Bash, PowerShell, cmd, PTY, jobs | P0 |
| Tools | Git, worktrees, checkpoints | P0 |
| Tools | LSP, repo map, BM25, semantic search | P0/P1 |
| Context | Cache-stable layout, token ledger, reducers | P0 |
| Context | Compaction ladder, prioritized constraint ledger, rehydration | P0 |
| Context | Base prompt separated from provider profile overlay | P0 |
| Context | Memory, AGENTS.md/CLAUDE.md, rules | P0 |
| Orchestration | Parallel tool scheduler | P0 |
| Orchestration | Subagents, background, worktrees, budgets | P0 |
| Orchestration | Teams, workflows, 100+ agents, best-of-N | P1 |
| Orchestration | Goals, schedules, remote | P1 |
| Extension | MCP client/server, OAuth, resources, prompts, sampling | P0 |
| Extension | Skills, hooks, commands | P0 |
| Extension | Plugins, WASM, signing | P1 |
| Extension | Forge, code mode | P1 |
| RAG | Loader, chunker, embedding, vector store, reranker | P0 |
| RAG | NIM embedding default; local fallback | P0 |
| RAG | Provider swaps without consumer changes | P0 |
| Security | Policy, approvals, taint, injection, egress, audit | P0 |
| Security | Red-team suite and pen test | P0 |
| Quality | Harness Lab, traces, benchmark reports | P0 |
| UI | TUI, desktop, web, IDE | P2 |

## 8. Non-functional requirements

| Area | Requirement |
| --- | --- |
| Platforms | Windows 10/11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM |
| Startup | under 150 ms engine-only, warm cache |
| Memory | under 60 MB engine-only idle |
| Turn overhead | under 5 ms p50 |
| Tool dispatch | under 1 ms p50 |
| Event log | over 50k events/s with turn fsync |
| Sandbox | zero escapes in the red-team suite |
| Injection | 95% blocked or gated |
| Crash-free | 99.9% in beta |
| Resume | 100% in chaos tests |
| Cost | at most 0.9x Claude Code per solved task |
| Benchmarks | 68%+ Terminal-Bench 2.0, 76%+ SWE-bench Verified at the same model |
| License | Apache-2.0 core; NOTICE preserved for Codex |
| Secrets | never in tracked files, logs, telemetry or traces |

## 9. Success metrics

### 9.1 Engine quality

- Terminal-Bench 2.0 same-model score.
- SWE-bench Verified same-model score.
- WinBench native Windows pass rate.
- Context-Torture regression.
- Tool-call reliability by profile.
- Compaction retention.
- RAG recall and faithfulness.

### 9.2 Operations

- Crash-free sessions.
- Resume success.
- Sandbox escapes.
- Injection block rate.
- Cost per solved task.
- p50/p95 latency.

### 9.3 Adoption

- Time to first successful task.
- Time to install on a clean machine.
- SDK integration time.
- Weekly active sessions (later).

## 10. Constraints and assumptions

- Base is a pinned Codex CLI fork, refactored into the ramharness seam kernel.
- MXC is the primary sandbox; Windows 10 uses AppContainer.
- NIM is for testing and development only. Production providers are OpenAI, Anthropic, Google, compatible and local.
- The NIM key is stored locally in a gitignored file with a user-only ACL.
- Solo human + AI lead agent. The full engine is 24–30 months; the first Codex-fork MVP is 8–12 weeks.
- No UI until engine GA.
- Git repository is private at https://github.com/suyashkrishangarg/ramharness.
- The current machine is Windows 11 25H2 x64; other platforms need runners or hardware.

## 11. Release criteria

### Engine alpha

Codex fork builds; NIM tool call works; MXC sandbox works; read/grep/bash; session log; headless CLI.

### Engine beta

Full tool plane; context v1; RAG v1; native platforms; policy/approvals; MCP/skills basic; SDK.

### Engine GA

All P0 and P1 features; benchmark targets; security review; signed artifacts; docs.

## 12. Risks

| Risk | Mitigation |
| --- | --- |
| Codex is too OpenAI-coupled | Phase 0 fork gate; restore Chat wire; fallback to new kernel |
| MXC Windows 11 build/PSEC gaps | Probe; AppContainer fallback; fail closed |
| NIM Super instability | Health probe; Lightning operational default |
| Solo capacity | Narrow phases; cut ladder; no UI |
| Benchmark targets missed | Harness Lab; public re-baseline |
| Platform hardware gaps | CI runners; explicit support matrix |
| Secrets leak | .env.local ignored; ACL; redaction; rotation |

## 13. Open questions

1. When to make the GitHub repo public?
2. Weekly review cadence and hours.
3. Windows 10 network-off default confirmation.
4. SQLite-vec first confirmation.
5. LiteLLM gateway for Harness Lab confirmation.
6. Access to macOS/Linux/ARM64 hardware.

## 14. Related documents

- Architecture.md
- Rules.md
- Phases.md
- PROGRESS.md
- ramharness — Specification v0.2
- ramharness — Functional Baseline v0.1
- ramharness — Research & Decisions
- ramharness — Development Plan v3
