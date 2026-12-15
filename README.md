# ramharness

ramharness is a model-agnostic agent engine built as a seam kernel: every capability is a definition, one or more providers, and consumers. It starts as a pinned Codex CLI fork and is refactored into that kernel. It runs natively on Windows 10/11 x64/ARM64, macOS Intel/Apple Silicon, and Linux x64/ARM64. The first provider is NVIDIA NIM; the primary sandbox is Microsoft MXC.

## Source of truth

Start here:

1. [PRD.md](<PRD.md>) — what we are building, target users, features, success metrics.
2. [Architecture.md](<Architecture.md>) — system flow, seams, platform, repo layout, stack.
3. [Rules.md](<Rules.md>) — AI and engineering boundaries, testing, git, secrets, checkpoint protocol.
4. [Phases.md](<Phases.md>) — phase and checkpoint plan with acceptance criteria and gates.
5. [PROGRESS.md](<PROGRESS.md>) — live state, completed checkpoints, next action.
6. [Memory.md](<Memory.md>) — cross-session handoff: gotchas and in-flight state.
7. [docs/adr/](<docs/adr>) - architecture decision records for fork-level changes, including ADR 0003 (keep and refactor the fork), ADR 0004 (engine workspace), ADR 0005 (event log, protocol and GA cut ladder), ADR 0006 (session actor and turn loop), ADR 0007 (tools v1 and the sandbox seam), ADR 0008 (CLI and daemon) and ADR 0009 (crash recovery).

Technical references:

8. [ramharness — Specification v0.2](<ramharness — Specification v0.2.md>) — architecture, seam catalog, providers, sandbox, RAG, security, Harness Lab.
9. [ramharness — Functional Baseline v0.1](<ramharness — Functional Baseline v0.1.md>) — the detailed functional baseline: event kinds, tools, context rules, protocol, security controls.
10. [ramharness — Research & Decisions](<ramharness — Research & Decisions.md>) — why NIM, MXC and seam-first; why Codex is the base fork; benchmarking.
11. [ramharness — Development Plan v3](<ramharness — Development Plan v3.md>) — detailed phase, staffing, risk and benchmark reference. Execution is governed by Phases.md.
12. [probes/mxc-probe](<probes/mxc-probe/README.md>) — C0.5 evidence that MXC ProcessContainer runs unprivileged on this host, with policy, timings and limits.
13. [harness/README.md](<harness/README.md>) — C0.6 Harness Lab: task contract, adapters, gateway, commands, results and limits.
14. [docs/fork-gate/report.md](<docs/fork-gate/report.md>) — C0.7 fork gate: measured coupling, refactor versus new-kernel cost, decision and fallback triggers.
15. [docs/cli.md](<docs/cli.md>) — the CLI and daemon contract: commands, NDJSON schema, exit codes, JSON-RPC methods and errors.

## Not created yet

- **Design.md** — deferred with the UI phase; there is no UI in the engine program.

## Current status

Phase 0 is complete and C1.1 (fork scaffold and rebrand), C1.2 (event log
and protocol) and C1.3 (session actor and turn loop) are done. C0.3 restored
the Chat Completions wire path in the fork, C0.4 exercised it against NVIDIA
NIM with a real tool call and a Super→Lightning health fallback, C0.5 proved
MXC ProcessContainer works unprivileged with structured denials, C0.6 built the
Harness Lab: 20 tasks run through ramharness, Codex and headless Claude Code, with
trace bundles, a compatibility gateway and a first report (55/60 passed). C0.7
measured the fork at 168 packages and 2.15M Rust lines, mapped the coupling in
its session, model, context, policy and plugin layers, and the owner approved
**keep and refactor** (ADR 0003). C1.1 copied the fork to `engine/`, pruned it
to 140 packages (33 pruned, contract in `engine/ENGINE_ALLOWLIST.md`), and
rebranded the user-facing surface: `ramharness` 0.1.0, `RAMHARNESS_HOME` defaulting to
`~/.ramharness`, with a branding audit in CI (ADR 0004). C1.2 added the durable,
replayable event log (64 MB segments with zstd rotation, BLAKE3 blobs, SQLite
WAL index), the versioned JSON-RPC protocol with schema drift checking, the
`EventTap` that records the real `ramharness exec` pipeline, and `ramharness sessions` /
`ramharness log` for replay. Measured 491k events/s with turn fsync; a NIM
end-to-end run left a 21-event, replayable segment (ADR 0005). C1.3 added
`ram-core`, the session actor: one OS thread and one log writer per session, a
bounded command queue, the turn state machine with turn/token/time budgets, a
root/child cancellation tree, and a broadcast fan-out that resyncs slow
subscribers from history. Its 13 tests include an exact golden session and
prove that cancellation drops provider child tasks (ADR 0006). C1.4 added the
tool plane: `ram-sandbox` (policy, backend seam, `LocalBackend`, `MxcBackend`,
denial explanations) and `ram-tools` (`read`, `glob`, `grep`, `list_dir`,
`bash`, `pwsh`, and a prepare/execute dispatch split that makes the pre-spawn
log barrier structural). The same `SandboxPolicy` governs file tools and the
container; denials are model-visible with remedies. Git Bash cannot start
inside an MXC ProcessContainer on this host, so `pwsh` is the working Windows
shell and `bash` returns a remedy that names the limitation (ADR 0007). C1.5
added the headless control surface: `ram-server`, a fork-free JSON-RPC 2.0
plane over stdio and Unix domain sockets, with a session registry, resume from
the durable log, session list, doctor, and `echo` plus NIM Chat Completions
providers; `ramharness run` streams text or NDJSON (`session`, `event`, `result`),
`ramharness serve` hosts the plane, `ramharness sessions`/`log`/`version`/`doctor`
complete the CLI, and exit codes 0-6 are documented in `docs/cli.md`. Resume
records `session.resumed` and continues sequence and turn numbering. `ramharness
exec` keeps the fork exec path. C1.6 made crashes safe: `SessionLog::open`
truncates a torn frame and marks interrupted turns, tools and items; the actor
resumes Idle, reaps recorded process trees through a durable `ProcessIdentity`
(Windows job object, Unix process group, pid-reuse refusal), records a
`system.notice` and never re-runs a turn or a tool. `session/resume`,
`ramharness run --json` and `ramharness log --json` expose the repair. The chaos test
resumed 50/50 after real kills, including torn frames, with no duplicate side
effect and no surviving orphan (ADR 0009, `docs/recovery.md`). The Phase 1 gate
is next. See `PROGRESS.md` for evidence.
GitHub: https://github.com/suyashkrishangarg/ramharness
(private).

## Locked decisions

- First provider: NVIDIA NIM free endpoint, for testing and development only.
- Preferred when healthy: nvidia/nemotron-3.5-super-vl-120b-a12b (health-probe primary; answering as of 24 Oct 2026).
- Fallback and operational default: nvidia/nemotron-3.5-lightning-30b-a3b (working, tool calls).
- Planner fallback: nvidia/nemotron-3-ultra-550b-a55b.
- Fast fallback: minimaxai/minimax-m3.1-flash.
- Pending: deepseek-ai/deepseek-v4.1-flash (times out on the free account).
- Primary sandbox: Microsoft MXC SDK.
- Windows 10 fallback: AppContainer + Job Object.
- Remote/container: OpenShell.
- Base: pinned Codex CLI fork, refactored into the ramharness seam kernel; the Phase 0 gate decides keep vs fallback.
- Subagents: in-process, worktree, container, Claude Code, Codex, DeepSeek Harness, ACP.
- RAG: fully swappable; nvidia/nemotron-3-embed-1b verified; local rerank or none until NIM ranking is verified.
- UI: deferred until after engine GA.
- Secrets: the NIM key is development-only; store it in env/keychain, never in the repo, and rotate it before shared use.

## Removed documents

The v1 and v2 plans, the older competitive research, and the standalone deep-analysis document were superseded and removed to keep one source of truth. Their content is folded into the four documents above.
