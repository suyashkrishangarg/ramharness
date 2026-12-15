# ramharness — Development Plan v3

**Version:** 3.0
**Date:** 23 October 2026
**Supersedes:** Development Plan v2
**Based on:** Specification v0.2; Functional Baseline v0.1; Research & Decisions
**Execution:** Phases.md and PROGRESS.md govern checkpoint execution; this document is the detailed phase/risk reference.
**Base:** OpenAI Codex CLI fork, pinned and refactored into the ramharness seam kernel
**Team:** 10–15 engineers funded; AI-assisted solo mode in 3.2
**Timeline:** 15–18 months with a team; 24–30 months solo + AI
**Scope:** the complete engine, all advanced features, native Windows 10/11 x64/ARM64, macOS Intel/Apple Silicon, Linux x64/ARM64. No TUI, desktop, web or IDE.

---

## 0. What changed in v3

1. The base is a pinned Codex CLI fork. Keep its sandbox, protocol, tools, MCP, code mode and subagents; replace its model, context, policy and plugin layers.
2. MXC is the primary local sandbox on Windows 11, Linux and macOS. Windows 10 keeps an AppContainer fallback.
3. NIM is the first provider. Nemotron 3.5 Super is preferred when healthy; Nemotron 3.5 Lightning is the operational default; Nemotron 3 Ultra is the planner fallback; MiniMax 3.1 Flash is the fast fallback; DeepSeek V4.1 Flash is pending because it times out.
4. The seam kernel is the architecture. Every capability is a definition, provider and consumer. Profiles assemble the runtime.
5. RAG is a seam pipeline. Embedding, vector store, lexical index, reranker and chunker are all swappable; nemotron-3-embed-1b is the verified default; rerank is local or none until NIM ranking is verified.
6. Other harnesses become subagents. Claude Code, Codex and DeepSeek Harness are providers behind the subagent seam.
7. No UI. Headless CLI, daemon, protocol and SDKs only.
8. The Harness Lab is a Phase 0 deliverable, not a launch activity.

---

## 1. Goal and gates

### 1.1 Goal

Build the engine that makes any model solve more real tasks than Claude Code, at equal or lower cost, on Windows, macOS and Linux, with full-tool sandboxing and event-sourced replay.

### 1.2 Public success criteria

| Criterion | Target | Gate |
| --- | --- | --- |
| Terminal-Bench 2.0, same model | at least 68% vs 64.85% Claude Code baseline | Engine GA |
| SWE-bench Verified, same model | at least 76% vs 74.5% | Engine GA |
| Cost per solved task | at most 0.9x Claude Code | Engine GA |
| WinBench, 100 Windows tasks | at least 90% | Phase 3 |
| Sandbox escapes | zero across eight platform combinations | Phase 3 and GA |
| Injection | 95% blocked or gated | Phase 3 and GA |
| Parallel tools | 8 default, conflict-safe, ordered | Phase 2 |
| Subagents | 8 default, 100+ workflow, 24h soak | Phase 4 |
| Crash-free | 99.9% | GA |
| Resume | 100% chaos | Phase 1 and GA |
| Cold start | under 150 ms engine-only | Phase 4 |
| Event log | over 50k events/s with turn fsync | Phase 0 |
| RAG | retrieval and faithfulness gates | Phase 3 and 6 |

### 1.3 Engine GA definition

- Headless CLI, daemon, JSON-RPC, TypeScript and Python SDKs.
- Seam catalog implemented with contract tests.
- MXC sandbox on Windows 11, Linux, macOS; AppContainer on Windows 10.
- NIM, Anthropic, OpenAI, Google and OpenAI-compatible providers.
- RAG pipeline with NIM defaults and local fallback.
- MCP, skills, hooks, plugins, forge, code mode.
- Subagents, teams, workflows, goals, schedules, remote, browser.
- Harness Lab public report and trace bundles.
- Security review, red team and penetration test.
- Signed artifacts, SBOM and update metadata.

No UI is required.

---

## 2. Architecture baseline

### 2.1 Seam kernel

- Base repository: a pinned Codex CLI fork. Keep its sandbox, protocol, tools, MCP, code mode and subagents; replace its model, context, policy and plugin layers.
- ram-seams: trait definitions and typed registry.
- ram-runtime: profile compiler, runtime generation, provider assembly.
- ram-kernel: event log, dispatch state machine, policy points, cancellation, protocol.
- Providers are crates with feature flags; profiles select by name.
- A session pins a runtime generation; swaps happen at session boundaries.
- Config is TOML with JSON Schema; no executable expressions.

### 2.2 Sandbox

- Primary: mxc-sdk, MIT, on Windows 11, Linux, macOS.
- Windows 10: AppContainer + Low Integrity + Job Object + ACLs; network off by default, optional elevated strict proxy tier.
- Remote: OpenShell gateway.
- All tools run inside the sandbox or through the same policy.

### 2.3 Models

- NIM preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b (stronger than Lightning; currently HTTP 500 on this account, gated by a health probe).
- NIM operational default: nvidia/nemotron-3.5-lightning-30b-a3b; planner fallback: nvidia/nemotron-3-ultra-550b-a55b; fast fallback: minimaxai/minimax-m3.1-flash; deepseek-ai/deepseek-v4.1-flash pending.
- Anthropic, OpenAI, Google, OpenAI-compatible, local later. NIM is for testing and development, not the production provider strategy.
- Profiles per model; router for roles; cost ledger.
- Harness compatibility gateway for same-model Claude Code/Codex comparisons.

### 2.4 RAG

- Loader, chunker, embedding, vector store, lexical index, retriever, reranker, context assembler, citation store.
- Defaults: nvidia/nemotron-3-embed-1b (verified), local cross-encoder or no rerank until NIM ranking is verified, SQLite-vec, SQLite FTS5, tree-sitter chunker, hybrid RRF.
- Local fallback: fastembed/ONNX, SQLite-vec, no reranker.
- Index generation records model and dimension; changing model re-indexes.

### 2.5 Process model

~~~text
CLI / SDK / CI
      |
      v
Engine daemon (trusted kernel)
  protocol | session actors | turn loop | context | policy | log
      |
      +---- MXC sandbox (Windows 11 / Linux / macOS)
      |       filesystem, shell, MCP, hooks, plugins, browser
      |
      +---- Windows 10 AppContainer helper
      |
      +---- OpenShell gateway (remote / container / VM)
~~~

### 2.6 Crate map

| Crate | Responsibility |
| --- | --- |
| ram-seams | trait definitions, registry, capability flags |
| ram-runtime | profiles, runtime generation, assembly |
| ram-protocol | wire types, JSON-RPC, schema |
| ram-events | session log, blobs, snapshots, index |
| ram-core | session actor, turn loop, budgets |
| ram-model | NIM and other providers, profiles, router |
| ram-sandbox | MXC backend, AppContainer backend, OpenShell backend |
| ram-workspace | native and sandbox workspace operations |
| ram-tools | registry, dispatch, built-ins |
| ram-edit | match, diff, patch |
| ram-shell | bash, PowerShell, cmd parsing |
| ram-policy | rules, modes, taint |
| ram-context | layout, token ledger, compaction, memory |
| ram-rag | loader, chunker, embedding, retrieval, rerank |
| ram-index | repo map, BM25, semantic index, LSP |
| ram-mcp | MCP client/server |
| ram-ext | skills, hooks, plugins, forge, code mode |
| ram-subagents | in-process, worktree, container, Claude Code, Codex, DSH, ACP |
| ram-git | git, worktrees, checkpoints |
| ram-browser | CDP |
| ram-server | UDS/TCP/WS/HTTP+SSE |
| ram-cli | headless CLI |
| ram-harness | benchmark adapters, gateway, replay |
| ram-sdk-ts, ram-sdk-py | SDKs |
| ram-test-support | fake providers, cassettes |

---

## 3. Workstreams and staffing

### 3.1 Baseline 12–14 engineers

| Workstream | Count | Ownership |
| --- | --- | --- |
| Tech lead | 1 | ADRs, gates, cross-cutting |
| Kernel/runtime | 3 | seams, runtime, protocol, events, actor |
| Models/context | 2 | NIM/providers, profiles, context, compaction |
| Tools/shell | 2 | dispatch, edit, bash/PowerShell/cmd, git |
| Platform/security | 2 | MXC, Windows 10 AppContainer, policy, red team |
| RAG/orchestration | 2 | RAG seams, subagents, teams, workflows |
| Ecosystem | 1 | MCP, skills, hooks, plugins, forge, code mode |
| Harness/infra | 2 | Harness Lab, gateway, CI, performance, release |
| Product/DX | 1 | docs, compatibility, onboarding |

### 3.2 AI-assisted execution mode

If this is one human plus one AI engineer, the 12–14 person plan is a target, not a staffing fact. The realistic mode is:

- AI writes code, tests, docs and benchmark harnesses; the human owns product decisions, credentials, hardware and final review.
- Codex fork MVP: 8–12 weeks for a headless agent with NIM, MXC, read/edit/bash and a session log.
- Full engine: 24–30 months, with the same phase gates but less parallel work.
- Cut browser, computer use, teams, enterprise and marketplace until the core is trusted.
- The 12–14 person plan applies only after funding and hiring.

This is not a downgrade of ambition; it is an honest execution model. The seam kernel and the Codex fork are designed so a small team can make progress without rebuilding the sandbox.

### 3.3 If 8–10

- Cut browser, computer use, teams and enterprise.
- Keep MXC on Windows 11/Linux/macOS, Windows 10 AppContainer, NIM, subagents, workflows, MCP, skills, basic RAG.
- 20–24 months.
- Do not claim benchmark superiority early.

---

## 4. Phase plan

### 4.1 Timeline

| Phase | Weeks | Outcome |
| --- | --- | --- |
| 0 Foundations and spikes | 0–6 | Codex fork gate, seam kernel, NIM, MXC, Win10 fallback, Harness Lab, RAG spike |
| 1 Core engine | 4–14 | Session, turn loop, NIM, read/grep/bash, CLI, daemon |
| 2 Tool plane and context | 12–24 | Edit/patch, parallel tools, policy, checkpoints, RAG v1 |
| 3 Platform GA and security | 20–34 | MXC all OS, Win10 fallback, full-tool sandbox, red team |
| 4 Orchestration | 30–42 | Subagents, teams, workflows, 100+, subagent providers |
| 5 Ecosystem | 38–50 | MCP, skills, hooks, plugins, ACP, SDKs |
| 6 Forge, code mode, RAG expansion | 46–56 | Runtime tools, QuickJS, vector/reranker swaps |
| 7 Autonomy and remote | 54–66 | Goals, schedules, remote, browser, computer use |
| 8 Harness superiority and GA | 62–74 | Targets, pen test, packaging, engine GA |
| 9 UI | later | TUI, desktop, web, IDE |

---

### Phase 0 — Foundations and spikes

**Weeks:** 0–6
**Goal:** Retire the seam, model, sandbox and benchmark risks before feature work.

**Scope**

- Workspace, CI, lint, cargo-deny/vet/audit, license, ADR template.
- ADRs: Codex fork policy, seam kernel, runtime generation, event schema, protocol, MXC, Windows 10 fallback, RAG pipeline, plugin ABI, telemetry.
- Spikes:
  - S0 Codex fork: pin a commit, build, run, restore the Chat Completions wire path, add the NIM path, map coupling in core/model/context/policy/plugins, and decide keep-and-refactor or fall back to a new kernel.
  - S1 NIM: endpoint and key; probe Nemotron 3.5 Super, Nemotron 3.5 Lightning, Nemotron 3 Ultra, MiniMax 3.1 Flash and DeepSeek V4.1 Flash; streaming, tool calls, parallel calls, reasoning, context, rate limits.
  - S2 MXC Windows 11 x64/ARM64: processcontainer, filesystem, proxy, PTY, lifecycle.
  - S3 MXC macOS Intel/Apple Silicon: Seatbelt, proxy, PTY.
  - S4 MXC Linux x64/ARM64: bubblewrap, proxy, cgroups.
  - S5 Windows 10 AppContainer: profile, ACL, Job Object, low integrity, coarsenet, PowerShell.
  - S6 Event log and protocol: 50k events/s, torn frames, schema.
  - S7 Seam kernel: trait registry, generation pinning, provider swap tests.
  - S8 Harness Lab: adapters, compatibility gateway, NIM baseline vs Claude Code/Codex.
  - S9 RAG: NIM nemotron-3-embed-1b, input_type, SQLite-vec, hybrid retrieval, local reranker; confirm whether a hosted NIM ranking route exists.
  - S10 PowerShell/cmd classifier.
- Fake NIM provider and first golden session.
- Threat model v0; platform trust boundaries.
- Performance dashboard.

**Deliverables**

- Approved ADR set.
- Eleven spike reports with measurements (S0-S10).
- A command executed under policy on eight platform combinations.
- NIM tool-calling conformance.
- Harness Lab baseline.
- RAG smoke test.

**Exit gate**

- Every platform/backend combination executes with filesystem and network policy or fails closed precisely.
- MXC works on Windows 11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM.
- Windows 10 AppContainer works without admin; network deny by default.
- NIM streaming and tool calls pass on the working fallback models; rate limits understood.
- Codex fork gate is decided with a written report and a fallback plan.
- Seam kernel can swap a provider at session boundary without leaking state.
- Event log 50k/s.
- Harness Lab produces a reproducible baseline.

---

### Phase 1 — Core engine

**Weeks:** 4–14
**Goal:** A headless agent that reads, greps, runs commands and survives a crash.

**Scope**

- Codex fork scaffold, rebranding, config paths, build and CI; keep sandbox/protocol/tools, remove cloud and OpenAI-only assumptions.
- ram-seams, ram-runtime, ram-protocol, ram-events.
- Session actor, bounded queue, turn state machine, cancellation, budgets.
- NIM adapter plus fake provider; protocol schema; error registry.
- Tools: read, glob, grep, list_dir, bash, pwsh.
- MXC minimal backend; Windows 10 helper.
- Headless CLI; stdio and UDS server.
- Golden session, cassettes, crash recovery.
- Harness Lab adapter for ramharness.

**Exit gate**

- 20-task internal benchmark end to end.
- 100% resume in 50 kill -9 trials.
- p50 engine overhead under 10 ms interim.
- NIM tool calls and streaming green.
- Native sandbox on all three OSes.

---

### Phase 2 — Tool plane, context and RAG v1

**Weeks:** 12–24
**Goal:** A real coding agent with safe edits, parallel tools, approvals and retrieval.

**Scope**

- Edit, multi_edit, apply_patch, write; EOL/BOM; property/fuzz tests.
- Parallel scheduler; conflict resources; eager reads; ordered results.
- Policy, approvals, project trust, protected paths, rule suggestions.
- Checkpoints, rewind, worktrees.
- Context v1: cache layout, token ledger, reducers, T0–T2 compaction, memory.
- RAG v1: loader, tree-sitter chunker, NIM embedding, local rerank, SQLite-vec + FTS5, hybrid RRF; codebase search.
- Server: TCP/WS/HTTP+SSE; multi-client approvals.
- SDK skeleton.
- Egress proxy, redaction, secret registry.

**Exit gate**

- 50-task benchmark; no regression.
- 8 parallel calls conflict-safe.
- Approval and checkpoint tests pass.
- Prefix cache stable.
- RAG recall/faithfulness baseline recorded.

---

### Phase 3 — Native platform GA and security

**Weeks:** 20–34
**Goal:** Safe by default on Windows 10/11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM.

**Scope**

- MXC production: lifecycle, policy compiler, proxy, PTY, cancellation, diagnostics, telemetry off.
- Windows 10 AppContainer production: ACLs, Job Object, low integrity, coarsenet, elevated strict tier, unsandboxed approval.
- PowerShell/cmd classifier: cmdlets, aliases, pipelines, script blocks, wrappers, redirections, profiles.
- Full-tool sandbox: file tools, MCP, hooks, plugins, forge, browser.
- Security: taint, spotlighting, lethal trifecta, audit hash chain, encryption, managed policy v1.
- Red-team suite per platform: symlinks, junctions, TOCTOU, /proc, mount, ptrace, LD_PRELOAD, Docker socket, metadata IP, DNS exfiltration, env leaks, PowerShell bypasses.
- Injection corpus.
- Chaos: MXC failure, gateway restart, disk full, network partition, MCP crash, clock skew.
- RAG defaults on: semantic search, index lifecycle, deletion, opt-out.

**Exit gate**

- Zero escapes across eight platform combinations.
- Injection 95%.
- All tools through one policy.
- Native Windows commands sandboxed; no WSL requirement.
- No critical/high independent review findings.
- Semantic search p95 under 150 ms on 100k files.

---

### Phase 4 — Orchestration at scale

**Weeks:** 30–42
**Goal:** Parallelism and delegation as engine primitives.

**Scope**

- Subagent providers: in-process, fork, worktree, MXC/OpenShell container, Claude Code, Codex, DSH, ACP.
- 8 default concurrent, depth 3 with guardrails, budgets, result contracts, background.
- Teams: lead, teammates, shared task list, mailbox, file locks, direct messaging.
- Workflows: native DAG + QuickJS; fan-out, map-reduce, plan-execute-verify, debate, pipeline, migration swarm; resumable.
- 100+ agents with fair scheduling, cancellation, no orphans.
- Best-of-N: worktrees, diversified attempts, verification filter, judge, merge, cost.
- Budget governor: tokens, cost, wall time, steps.

**Exit gate**

- 100-agent workflow completes within budget.
- 24-hour soak with 50 sessions and 8 agents each.
- No orphan processes or tasks.
- Worktree merge has no lost edits in 100 cases.
- Claude Code/Codex/DSH subagents pass contract tests.

---

### Phase 5 — Ecosystem

**Weeks:** 38–50
**Goal:** Match the Claude Code and Codex ecosystem surface.

**Scope**

- MCP client/server: stdio, streamable HTTP, SSE, OAuth 2.1 PKCE, tools, resources, prompts, logging, progress, cancellation, sampling, elicitation, latest two revisions.
- MCP controls: enabled/disabled tools, timeouts, trust, lazy connect, reconnect, description pinning.
- Skills: SKILL.md, precedence, progressive loading, allowed-tools scoping, scripts in sandbox, authoring, eval.
- Hooks: command/HTTP/prompt/agent/WASM, all lifecycle events, merge semantics, timeout, fail-open/fail-closed.
- Custom commands and namespacing.
- Plugins: manifest, sources, permissions, lockfile, install/update/remove/pin, hot reload at session boundaries, signing, compatibility import.
- ACP adapter; TypeScript and Python SDKs; in-process custom tools, hooks, permission callback, structured output.
- Compatibility: AGENTS.md, SKILL.md, Claude/Codex directory discovery.

**Exit gate**

- Public MCP servers and skills work unmodified.
- ACP works in one editor.
- SDK conformance.
- Plugin supply chain verifies signature, hash and lockfile.
- Injection stays at 95% with MCP enabled.

---

### Phase 6 — Forge, code mode and RAG expansion

**Weeks:** 46–56
**Goal:** Runtime tool creation and a fully swappable retrieval stack.

**Scope**

- Forge: manifest, lint, sandboxed test, permission review, registration, versioning, rollback.
- Forge backends: template, HTTP, script, WASM, MCP, workflow, prompt.
- Forge security: provenance, ceiling, network allowlist, secret references, hash pinning, no self-escalation.
- Code mode: QuickJS, async tool bridge, approval suspension, typed declarations, 120 s/64 MB/200-call limits, taint.
- WASM host: WIT v1, wasmtime components, fuel/memory limits.
- Marketplace v1: index, versions, hashes, signatures, revocation.
- RAG expansion: LanceDB, Qdrant, pgvector adapters; Cohere/local rerankers; local ONNX embeddings; index migration and parallel indexes.
- RAG eval suite: recall, MRR, faithfulness, citation, latency, cost.

**Exit gate**

- Forge flow from proposal to tested, approved, registered tool.
- Code mode cannot escape QuickJS or exceed limits.
- RAG provider swap works without changing consumers.
- Index migration is lossless and resumable.
- Forge security review passes.

---

### Phase 7 — Autonomy and remote

**Weeks:** 54–66
**Goal:** Long-horizon, scheduled, remote and browser-capable agent work.

**Scope**

- Goal mode: objective, criteria, budget, verification, independent verifier, evidence, progress, kill switch.
- Schedules/triggers: cron, RRULE, file/git/webhook/CI, run history, catch-up, idempotency.
- Remote execution: OpenShell gateway, handoff, attach, file model, secrets re-binding, conflict handling.
- Browser: CDP, accessibility snapshot, element refs, downloads/uploads, traces, domain policy.
- Computer use: screenshot, click, type, scroll, coordinate scaling, per-action approval, VM/container only.
- Review workflows: code review, security review, TDD, verification, change impact, PR review.
- Git-native workflows: worktrees, PRs, CI-fix, issue-to-PR, conflict assistance, release notes, bisect.
- Advanced teams: persistent teammates, task graph, ownership, teammate review.

**Exit gate**

- Goal-mode multi-hour task with criteria table and cost report.
- Remote handoff preserves git state, log and secret policy.
- Browser stays within domain policy.
- Computer use only in VM/container.
- Scheduled runs stop cleanly after kill.

---

### Phase 8 — Harness superiority and engine GA

**Weeks:** 62–74
**Goal:** Beat the benchmark targets, pass security, ship the engine.

**Scope**

- Harness Lab full suite: Terminal-Bench 2.0, SWE-bench Verified, SWE-bench Pro/Multilingual, WinBench, macOS-native, long-horizon, orchestration, injection, RAG.
- Same-model runs vs Claude Code and Codex through the compatibility gateway.
- Full trace bundles, cost, latency, failure taxonomy.
- Profile tuning for NIM, Anthropic, OpenAI, Google and local.
- Performance hardening: cold start, RSS, event throughput, tool dispatch, binary size.
- Security: external penetration test, bug bounty prep, threat model v2, incident runbook.
- Packaging: Windows x64/ARM64, macOS universal, Linux x64/ARM64; signed helpers; SBOM; update metadata.
- Docs: install, config, protocol, SDK, sandbox tiers, troubleshooting, migration.
- Engine GA.

**Exit gate**

- Terminal-Bench 2.0 at least 68% at the same model.
- SWE-bench Verified at least 76% at the same model.
- Cost per solved task at most 0.9x.
- WinBench at least 90%.
- Zero open critical/high findings.
- 99.9% crash-free in beta.
- 24-hour soak passes.

If the Harness Lab shows a lower ceiling, re-baseline publicly. Do not ship a false claim.

---

### Phase 9 — UI, post-GA

**Not in this program.** After engine GA:

- TUI with streaming, diffs, approvals, agents panel, context inspector.
- Desktop with Tauri 2.
- Web UI.
- VS Code, JetBrains and Zed through ACP.
- Mobile/remote control.

The protocol and SDKs are designed so these clients need no core changes.

---

## 5. Critical path

~~~text
Phase 0
  seam kernel + NIM + MXC (Win11/Linux/macOS) + Win10 AppContainer + Harness Lab
        |
        v
Phase 1  session actor + turn loop + NIM + read/grep/bash + CLI/daemon
        |
        v
Phase 2  edit + parallel tools + policy/approvals + context + RAG v1
        |
        v
Phase 3  MXC production + Win10 fallback + full-tool sandbox + red team
        |
        v
Phase 4  subagents + teams + workflows + 100 agents
        |
        +---------------------+
        v                     v
Phase 5  ecosystem      Phase 6  forge/code mode/RAG
        |                     |
        +----------+----------+
                   v
Phase 7  goals/schedules/remote/browser
                   |
                   v
Phase 8  benchmark superiority + GA
~~~

The longest pole is Phase 0-3 platform security: MXC on three OSes plus Windows 10 AppContainer. The second is context/RAG quality.

---

## 6. Staffing and confidence

| Phase | Weeks | Engineers | Confidence | Main risk |
| --- | --- | --- | --- | --- |
| 0 | 6 | 6–8 | Medium | MXC Windows 11 builds, Win10 AppContainer |
| 1 | 10 | 10–12 | Medium | NIM tool calling, MXC streaming |
| 2 | 12 | 12 | Medium | edit quality, parallel scheduler |
| 3 | 14 | 12–14 | Low–medium | Windows tiers, full-tool sandbox |
| 4 | 12 | 12 | Low–medium | 100-agent coordination |
| 5 | 12 | 12 | Medium | MCP OAuth, plugin ABI |
| 6 | 10 | 12 | Medium | QuickJS/WASM, RAG swaps |
| 7 | 12 | 12–14 | Low | goals, remote, browser |
| 8 | 12 | 12–14 | Low–medium | benchmark targets, pen test |

Calendar to engine GA: 74 weeks (about 17 months) with 12–14 engineers, plus 10–15% contingency. With 8–10 engineers, 20–24 months. With 15+ and aggressive parallelism, 14–16 months.

---

## 7. Quality and release gates

### 7.1 Test layers

| Layer | Scope | Gate |
| --- | --- | --- |
| Unit/property | edit, patch, path canonicalization, shell classifiers, config merge, compaction | every PR; 85% core, 95% edit/shell/policy/sandbox |
| Seam contracts | every definition has a provider test and a consumer test | every PR |
| Fuzzing | JSON/SSE, protocol frames, patch, shell, policy, plugin manifest, WASM host | nightly |
| Provider conformance | NIM, Anthropic, OpenAI, Google, compatible | every PR; live nightly |
| Golden sessions | full pipeline, approvals, compaction, subagents, crash | every PR |
| Platform | Win10 x64/ARM64, Win11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM | nightly |
| Sandbox escape | per platform red-team | every release candidate |
| Injection | attack corpus, 95% | every release candidate |
| RAG | recall, MRR, faithfulness, citation | every RAG change |
| Chaos | kill -9, disk full, slow provider, partition, MXC failure, MCP crash | weekly |
| Compatibility | AGENTS.md, SKILL.md, MCP, ACP, SDK | every release |
| Benchmark | Harness Lab | nightly and release |

### 7.2 Release gates

| Gate | Target |
| --- | --- |
| Cold start | under 150 ms engine-only |
| Idle RSS | under 60 MB engine-only |
| 8 subagents | under 250 MB engine-only |
| Turn overhead | under 5 ms p50 |
| Tool dispatch | under 1 ms p50 |
| Event log | over 50k events/s with turn fsync |
| Binary size | under 60 MB stripped, helpers separate |
| Sandbox escapes | zero across eight combinations |
| Injection | 95% |
| Crash-free | 99.9% |
| Resume | 100% chaos |
| Context-Torture | no more than 1 point regression |
| Terminal-Bench 2.0 | at least 68% same model |
| SWE-bench Verified | at least 76% same model |
| Cost | at most 0.9x |

---

## 8. Security and performance

Security: threat model v0 in Phase 0, red team from Phase 1, independent review in Phase 3, pen test in Phase 8. Every invariant has a named test. MXC telemetry off. Windows 10 fallback documented as weaker. No audit mode for untrusted code.

Performance: criterion, iai, cargo-bloat, samply, dhat; weekly dashboard; no performance PR without before/after. MXC exec latency measured per OS and backend.

---

## 9. Packaging and release

- ram CLI: Windows x64/ARM64, macOS universal, Linux x64/ARM64 glibc and musl.
- MXC-based sandbox and Windows 10 helper, signed.
- OpenShell remote client.
- TypeScript and Python SDKs.
- Docker image for CI/remote.
- No desktop installer.
- Authenticode, codesign/notarization, minisign, SBOM, SLSA, signed update metadata.
- Support matrix: Windows 11 26100/26200/26300/28000+, Windows 10 22H2, macOS 13+, Linux 5.13+ (6.2+ best), x64/ARM64.

---

## 10. Risk register

| # | Risk | Probability | Impact | Mitigation |
| --- | --- | --- | --- | --- |
| R0 | Codex fork is too coupled to OpenAI models/prompts | High | High | Phase 0 spike gate; fallback to new kernel + vendored sandbox crates; pin and stop upstream tracking |
| R1 | MXC Windows 11 build fragmentation | High | High | Probe build, pin known-good, fail closed with guidance |
| R2 | Windows 10 AppContainer network limits | High | High | coarsenet default, elevated strict tier, document |
| R3 | NIM free-tier rate/context limits | High | Medium | queue/cache, paid fallback, subset benchmarks |
| R4 | NIM model tool-calling gaps | Medium | High | probe, fallback model, text-fallback repair |
| R5 | MXC backend bugs on macOS/Linux | Medium | High | fallback AppContainer/Seatbelt/Landlock, red team |
| R6 | Seam complexity | High | Medium | small kernel, contract tests, generation pinning |
| R7 | 100-agent orchestration | Medium | Medium | fair scheduler, soak, budgets |
| R8 | RAG swap breaks index | Medium | Medium | index generation, migration, dual index |
| R9 | Benchmark targets missed | Medium | High | Harness Lab, re-baseline publicly |
| R10 | Schedule slip | High | High | gates, cut ladder, contingency |
| R11 | Security incident | Low | Critical | red team, pen test, layered controls |
| R12 | Scope creep into UI | High | Medium | no UI rule |
| R13 | QuickJS/WASM gaps | Medium | Medium | timebox, fallback process plugins |
| R14 | MCP OAuth churn | High | Medium | latest two revisions, conformance lanes |
| R15 | Provider pricing/API change | High | Medium | multi-provider seam |

---

## 11. Scope cut ladder

### Tier 0 — Core alpha, about 6 months

Seam kernel, NIM, MXC on Windows 11/macOS/Linux, read/edit/bash, parallel tools, basic policy, checkpoints, context v1. No RAG, MCP, plugins.

### Tier 1 — Engine beta, about 10–11 months

Tier 0 plus Windows 10 AppContainer, full-tool sandbox, RAG v1, compaction, memory, SDK, server.

### Tier 2 — Full engine, about 15 months

Tier 1 plus subagents, teams, workflows, MCP, skills, hooks, plugins, forge, code mode.

### Tier 3 — Engine GA, about 17–18 months

Tier 2 plus goals, schedules, remote, browser, computer use, review, benchmark targets, pen test.

### If 8–10 people

Cut browser, computer use, teams, enterprise. Keep native platforms, NIM, subagents, workflows, MCP, skills, basic RAG. 20–24 months.

---

## 12. First 90 days

### Weeks 1–2

- Team, workstream leads, workspace, CI, ADR template.
- Fork Codex, pin the commit, build it, retain Apache-2.0/NOTICE, map coupling.
- NIM key and capability probe (key in env/keychain only).
- MXC spikes on Windows 11, macOS, Linux.
- Windows 10 AppContainer spike.
- Harness Lab skeleton and compatibility gateway.

### Weeks 3–4

- Complete platform spikes and the Codex fork gate report.
- Approve seam kernel, runtime generation, event schema, protocol, and fork keep/fallback.
- Fake NIM provider and golden session.
- Baseline ramharness/Claude Code/Codex on a 20-task subset.
- Phase 0 gate.

### Weeks 5–6

- Protocol types, session log, blob store, index.
- Session actor and turn loop.
- NIM adapter.
- read/grep/bash through MXC.
- Windows 10 helper.

### Weeks 7–8

- Crash recovery, cancellation, backpressure.
- Headless CLI and daemon.
- RAG smoke test with NIM embedding and a local reranker.
- 20-task benchmark.

### Weeks 9–10

- Phase 1 gate.
- Edit algorithm, context assembly, policy/approvals.
- Parallel scheduler.
- Plan Phase 2.

### Weeks 11–12

- Dogfood daily.
- Fix top reliability issues.
- Review performance and risks.
- Update public plan.

---

## 13. Decisions and open questions

### Locked

- NIM first; Nemotron 3.5 Super is preferred when healthy; Nemotron 3.5 Lightning is the operational default; Nemotron 3 Ultra is the planner fallback; MiniMax 3.1 Flash is the fast fallback; DeepSeek V4.1 Flash is pending because it times out.
- MXC primary; Windows 10 AppContainer fallback; OpenShell remote.
- Base is a pinned Codex CLI fork, refactored into the ramharness seam kernel. Fall back to a new kernel plus vendored sandbox crates if the Phase 0 gate fails.
- Claude Code, Codex and DSH as subagent providers.
- RAG pipeline fully seam-based; nemotron-3-embed-1b is the verified default; rerank is local or none until NIM ranking is verified.
- Engine only; no UI until GA.
- Team 10–15; 15–18 months.

### Open

1. Codex fork gate: keep and refactor, or fall back to a new kernel after the Phase 0 spike.
2. Windows 10 fallback: network-off default vs elevated strict proxy.
3. SQLite-vec vs LanceDB first.
4. Compatibility gateway in Rust vs pinned LiteLLM.
5. Default NIM model once DeepSeek V4.1 Flash is healthy: DeepSeek, Nemotron Ultra, or MiniMax.
6. Start date and actual team.

---

## 14. Appendices

### Appendix A — Seam coverage by phase

| Seam | Phase |
| --- | --- |
| llm, model_router, tokenizer, agent_loop | 1–2 |
| session_store, event_index, blob_store | 0–1 |
| workspace, fs, subprocess, shell, sandbox | 0–3 |
| policy, approval, secrets, egress | 2–3 |
| tools, edit, git | 2 |
| context, compaction, memory | 2–3 |
| retrieval, embedding, vector_store, reranker, loader, chunker, citation | 2–6 |
| subagents, workflow, goals, scheduler | 4–7 |
| mcp, skills, hooks, plugins | 5 |
| forge, code_runtime | 6 |
| browser, web | 7 |
| telemetry, protocol | 0–1 |

### Appendix B — Platform matrix

| OS | Version | Arch | Backend | Status |
| --- | --- | --- | --- | --- |
| Windows 11 | 26100/26200/26300/28000+ | x64, ARM64 | MXC processcontainer | Tier 1 |
| Windows 10 | 22H2 | x64, ARM64 | AppContainer | Tier 2, network off |
| macOS | 13+ | Intel, ARM | MXC Seatbelt | Tier 1 |
| Linux | 5.13+ (6.2+ best) | x64, ARM64 | MXC bubblewrap | Tier 1 |

### Appendix C — ADR list

1. Seam kernel and runtime generation.
2. Event schema and upcasting.
3. Protocol versioning and errors.
4. MXC primary and Windows 10 fallback.
5. OpenShell remote role.
6. NIM first and compatibility gateway.
7. RAG seam pipeline.
8. Plugin/WASM ABI.
9. Config schema and no executable config.
10. Telemetry and audit.
11. Unsafe code policy.
12. Release signing and update metadata.

### Appendix D — Harness Lab methodology

Same model, tasks, timeout and permissions; 5 seeds; paired bootstrap intervals; full traces; cost and latency; failure taxonomy; public limitations. Compatibility gateway translates Anthropic/Responses to NIM and records every translation.

### Appendix E — References

- [NVIDIA NIM models](https://build.nvidia.com/models)
- [NVIDIA NIM API reference](https://docs.api.nvidia.com/nim/reference/minimaxai-minimax-m3-1-flash-infer)
- [NVIDIA NIM Claude Code integration](https://docs.nvidia.com/nim/large-language-models/2.0.12/ai-assistant-integrations/claude-code.html)
- [DeepSeek V4.1 Flash on NIM](https://docs.api.nvidia.com/nim/reference/nvidia-deepseek-v4_1-flash)
- [Microsoft MXC](https://github.com/microsoft/mxc)
- [MXC configuration schema](https://github.com/microsoft/mxc/blob/main/docs/schema.md)
- [MXC Windows support](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/os-version-support.md)
- [NVIDIA OpenShell](https://github.com/NVIDIA/OpenShell)
- [OpenShell MXC RFC](https://github.com/NVIDIA/OpenShell/blob/main/rfc/0013-native-windows-mxc/README.md)
- [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)
- [DeepSeek Harness architecture](https://raw.githubusercontent.com/MartianLee/martianlee.github.com/refs/heads/main/data/posts/2026-09-05-deepseek-harness-architecture.en.mdx)
- [OpenAI Codex](https://github.com/openai/codex)
- [Codex sandboxing](https://learn.chatgpt.com/docs/sandboxing)
- [Goose](https://github.com/block/goose)
- [OpenCode](https://github.com/sst/opencode)
- [Terminal-Bench 2.0](https://www.tbench.ai/leaderboard/terminal-bench/2.0)
- [TensorFeed harness comparison](https://tensorfeed.ai/harnesses)

---

## 15. Bottom line

This is an engine program, not a UI program. It starts with a seam kernel, NIM, MXC and a Harness Lab. It ends with a full engine that runs natively on Windows 10/11 x64/ARM64, macOS Intel/Apple Silicon and Linux x64/ARM64, beats the same-model benchmark targets, and can swap any provider without a rewrite.

The one thing it does not allow is claiming victory without evidence.
