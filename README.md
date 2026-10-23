# Ramya Engine

Ramya is a model-agnostic agent engine built as a seam kernel: every capability is a definition, one or more providers, and consumers. It starts as a pinned Codex CLI fork and is refactored into that kernel. It runs natively on Windows 10/11 x64/ARM64, macOS Intel/Apple Silicon, and Linux x64/ARM64. The first provider is NVIDIA NIM; the primary sandbox is Microsoft MXC.

## Source of truth

Start here:

1. [PRD.md](<PRD.md>) — what we are building, target users, features, success metrics.
2. [Architecture.md](<Architecture.md>) — system flow, seams, platform, repo layout, stack.
3. [Rules.md](<Rules.md>) — AI and engineering boundaries, testing, git, secrets, checkpoint protocol.
4. [Phases.md](<Phases.md>) — phase and checkpoint plan with acceptance criteria and gates.
5. [PROGRESS.md](<PROGRESS.md>) — live state, completed checkpoints, next action.

Technical references:

6. [Ramya Engine — Specification v0.2](<Ramya Engine — Specification v0.2.md>) — architecture, seam catalog, providers, sandbox, RAG, security, Harness Lab.
7. [Ramya Engine — Functional Baseline v0.1](<Ramya Engine — Functional Baseline v0.1.md>) — the detailed functional baseline: event kinds, tools, context rules, protocol, security controls.
8. [Ramya Engine — Research & Decisions](<Ramya Engine — Research & Decisions.md>) — why NIM, MXC and seam-first; why Codex is the base fork; benchmarking.
9. [Ramya Engine — Development Plan v3](<Ramya Engine — Development Plan v3.md>) — detailed phase, staffing, risk and benchmark reference. Execution is governed by Phases.md.

## Not created yet

- **Design.md** — deferred with the UI phase; there is no UI in the engine program.
- **Memory.md** — starts when coding begins; PROGRESS.md is the live tracker until then.

## Current status

Pre-implementation; environment readiness and the documentation baseline are complete. GitHub: https://github.com/suyashkrishangarg/ramya-engine (private). Next is C0.2, the unmodified Codex baseline build, awaiting the owner's go. Phase 0 then covers the fork gate, restoring the Chat Completions wire path, the seam kernel, NIM, MXC spikes, and the Harness Lab.

## Locked decisions

- First provider: NVIDIA NIM free endpoint, for testing and development only.
- Preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b (stronger; currently HTTP 500 on this account).
- Operational default: nvidia/nemotron-3.5-lightning-30b-a3b.
- Planner fallback: nvidia/nemotron-3-ultra-550b-a55b.
- Fast fallback: minimaxai/minimax-m3.1-flash.
- Pending: deepseek-ai/deepseek-v4.1-flash (times out on the free account).
- Primary sandbox: Microsoft MXC SDK.
- Windows 10 fallback: AppContainer + Job Object.
- Remote/container: OpenShell.
- Base: pinned Codex CLI fork, refactored into the Ramya seam kernel; the Phase 0 gate decides keep vs fallback.
- Subagents: in-process, worktree, container, Claude Code, Codex, DeepSeek Harness, ACP.
- RAG: fully swappable; nvidia/nemotron-3-embed-1b verified; local rerank or none until NIM ranking is verified.
- UI: deferred until after engine GA.
- Secrets: the NIM key is development-only; store it in env/keychain, never in the repo, and rotate it before shared use.

## Removed documents

The v1 and v2 plans, the older competitive research, and the standalone deep-analysis document were superseded and removed to keep one source of truth. Their content is folded into the four documents above.
