# Phases — Ramya Engine

**Version:** 1.0
**Date:** 24 October 2026
**Status:** Active execution plan
**Owner:** Suyash
**AI lead:** DeepSeek Harness agent
**Related:** PRD.md, Architecture.md, Rules.md, PROGRESS.md

---

## 1. How to use this document

Each phase has:

- an objective and entry condition,
- a list of checkpoints with ids,
- acceptance criteria per checkpoint,
- artifacts and tests,
- a phase exit gate.

A checkpoint is the unit of work. Do not start a new checkpoint until the current one is done or explicitly blocked. Update PROGRESS.md and commit at every checkpoint.

Status values:

- **done** — acceptance criteria met, tested, committed.
- **in progress** — actively being worked.
- **blocked** — waiting on a decision, credential, hardware or dependency.
- **pending** — not started.

## 2. Checkpoint lifecycle

~~~text
pending -> in progress -> done
                  |
                  v
               blocked -> in progress
~~~

Definition of done for every checkpoint:

1. Code compiles.
2. Tests pass.
3. The user-visible behavior is exercised.
4. Failure paths are tested.
5. Measurement is recorded if performance is affected.
6. PROGRESS.md is updated.
7. Commit exists with the checkpoint id.
8. No secret or generated artifact is committed.

## 3. Current state

| Item | State |
| --- | --- |
| Phase | 0 — Foundations and fork gate |
| Active checkpoint | C0.2 — Codex baseline build |
| Last completed | C0.1 — Environment and repo readiness |
| Next | C0.2 |
| Base | Codex fork, pinned at f970f4b |
| Sandbox | MXC primary; Windows 10 AppContainer fallback |
| Development model | NIM; Lightning operational default, Super health-probed |
| UI | Deferred to Phase 9 |

C0.1 is done. The toolchain, key file, repo, Codex clone and readiness scripts are verified.

---

## 4. Phase 0 — Foundations and fork gate

**Duration:** 4–6 weeks for solo + AI.
**Entry:** repo, toolchain and docs ready.
**Goal:** prove the Codex fork is a viable base, restore the Chat Completions wire path, connect NIM, probe MXC, and stand up the Harness Lab.

### C0.1 — Environment and repo readiness

**Status:** done
**Acceptance:**
- Visual Studio BuildTools, MSVC and Windows SDK installed.
- Rust/Cargo usable through scripts/cargo.ps1.
- NIM key in .env.local, gitignored and ACL-protected.
- GitHub repo private and pushed.
- Codex clone pinned.
- scripts/check-ready.ps1 returns 0 failures.
- Trail initialized.

**Artifacts:** README, Phase 0 Kickoff, scripts, AGENTS.md, .trail/.

### C0.2 — Codex baseline build

**Status:** pending
**Goal:** build unmodified Codex on this Windows machine and run one headless task.
**Tasks:**
- Run scripts/cargo.ps1 build -p codex-cli.
- Run the test subset for core, exec and sandbox.
- Run a headless task against a mock/local endpoint.
- Record build time, binary size and failures.

**Acceptance:**
- Build succeeds on Windows 11 x64.
- At least one headless task completes.
- Exact commands and output are in PROGRESS.md.
- No source changes yet.

**Artifacts:** build log, binary path, baseline note.

### C0.3 — Restore Chat Completions wire path

**Status:** pending
**Goal:** add the Chat Completions wire API back to the fork.
**Tasks:**
- Add WireApi::ChatCompletions.
- Add the request/response and streaming mapping.
- Add tool call, tool result and usage mapping.
- Add tests with a local mock Chat server.
- Keep Responses behavior unchanged.

**Acceptance:**
- A Chat Completions request streams text and tool calls.
- Existing Responses tests still pass.
- No change to the sandbox or tool layers.
- A short ADR records the change.

**Artifacts:** patch, mock server tests, ADR.

### C0.4 — NIM provider and tool call

**Status:** pending
**Goal:** use NIM through the restored Chat path.
**Tasks:**
- Add NIM provider config: base URL, env key, model IDs.
- Add a health probe for Nemotron 3.5 Super; fall back to Lightning.
- Run a tool-calling prompt and record the result.
- Verify streaming, usage and stop reasons.

**Acceptance:**
- NIM returns a text answer.
- NIM returns a valid tool call.
- Super 500 falls back to Lightning.
- The key never appears in logs.

**Artifacts:** provider config, trace, test.

### C0.5 — MXC sandbox probe

**Status:** pending
**Goal:** prove MXC processcontainer works on this machine.
**Tasks:**
- Build a minimal Rust probe against mxc-sdk.
- Call platform_support and available_backends.
- Run cmd /c echo hello with network denied.
- Run a write test inside a temp root.
- Run a denial test outside the root.
- Record timings and error codes.

**Acceptance:**
- Processcontainer is selected or a precise reason is recorded.
- Read-only and write-root policies behave as expected.
- A denied write returns a structured violation.
- No admin elevation for the base path.

**Artifacts:** probe crate, output, timings.

### C0.6 — Harness Lab skeleton

**Status:** pending
**Goal:** a minimal runner that compares Ramya, Claude Code and Codex.
**Tasks:**
- Task manifest: repo, prompt, verify script, timeout.
- Trace bundle: events, prompts, tools, cost, duration.
- Adapters for Ramya and Codex; Claude Code via headless.
- Compatibility gateway for Anthropic/Responses to NIM.
- First 20-task subset.

**Acceptance:**
- One task runs end to end for each harness.
- Trace bundles are written and redacted.
- Cost and latency are recorded.
- The gateway translation is logged.

**Artifacts:** Harness Lab crate/scripts, first report.

### C0.7 — Fork gate report

**Status:** pending
**Goal:** decide keep-and-refactor vs fallback.
**Tasks:**
- Summarize build, Chat path, NIM, MXC and Harness Lab results.
- Map coupling points in core/model/context/policy/plugins.
- Estimate refactor cost vs new kernel.
- Recommend a path.

**Acceptance:**
- Written report with evidence.
- Owner signs off the decision.
- PROGRESS.md records the decision and next phase.

**Exit gate for Phase 0:**
- Codex builds and runs.
- Chat Completions path works.
- NIM tool call works.
- MXC works or fails with a precise documented reason.
- Harness Lab records a baseline.
- Fork decision signed off.

---

## 5. Phase 1 — Core engine skeleton

**Duration:** 6–8 weeks solo + AI.
**Entry:** Phase 0 gate passed.
**Goal:** headless agent with session, turn loop, NIM, read/grep/bash, CLI and crash recovery.

### C1.1 — Fork scaffold and rebrand

- Copy the pinned Codex workspace into engine/.
- Rename binary, config paths and protocol names.
- Preserve Apache-2.0 and NOTICE.
- Add Ramya crates for seams, runtime, protocol, events.
- CI builds the workspace.

**Acceptance:** clean build, no OpenAI branding in user-facing paths, license intact.

### C1.2 — Event log and protocol

- Segment log, blob store, SQLite index.
- Event envelope with schema_version and event_uid.
- JSON-RPC schema, error registry, version negotiation.
- Torn-frame recovery and old-log corpus.

**Acceptance:** 50k events/s with turn fsync; replay works; schema drift check passes.

### C1.3 — Session actor and turn loop

- Bounded command queue, one writer per session.
- Turn state machine, cancellation tree, budgets.
- Event broadcast with slow-subscriber resync.
- Fake provider and golden session.

**Acceptance:** one prompt produces a replayable transcript; cancel drops all tasks.

### C1.4 — Tools v1

- read, glob, grep, list_dir, bash, pwsh.
- Dispatch stages: parse, validate, normalize, classify, execute, reduce, log.
- MXC backend for execution.
- Path canonicalization and protected paths.

**Acceptance:** read/grep/bash work through MXC; denial is model-visible.

### C1.5 — CLI and daemon

- Headless CLI with text and NDJSON output.
- stdio and UDS server.
- Resume and session list.
- Version and doctor commands.

**Acceptance:** a script can run a prompt and consume NDJSON; resume works.

### C1.6 — Crash recovery

- Kill -9 mid-turn.
- Truncate torn frame.
- Mark in-flight tools interrupted.
- Reap orphans.
- Resume in Idle with a system notice.

**Acceptance:** 100% resume in 50 trials; no orphan processes.

**Phase 1 gate:** 20-task benchmark runs; NIM works; MXC works; crash recovery passes; no P0 data loss.

---

## 6. Phase 2 — Tool plane, context and RAG v1

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 1 gate.
**Goal:** a real coding agent with safe edits, parallel tools, policy, checkpoints, context and retrieval.

### C2.1 — Edit and patch

- Exact, whitespace, indentation and fuzzy match.
- Atomic write, EOL/BOM, symlink handling.
- apply_patch across files with all-or-nothing.
- Property and fuzz tests.

**Acceptance:** edit failure rate baseline; no silent multi-match; patch atomicity passes.

### C2.2 — Parallel scheduler

- Typed resources, conflict detection, eager reads, ordered results.
- 8 parallel calls; cancellation.
- Path/symlink/case tests.

**Acceptance:** conflict tests pass; results ordered; no deadlock.

### C2.3 — Policy and approvals

- Modes, rules, protected paths, project trust.
- Approval state machine, edited args, timeout.
- Rule suggestions.
- Multi-client resolution.

**Acceptance:** allow/ask/deny/edited/timeout tests pass.

### C2.4 — Checkpoints and git

- Shadow git repo, worktree, rewind.
- Restore byte-identical state.
- Uncheckpointed side-effect warning.

**Acceptance:** 100 restore cases pass.

### C2.5 — Context v1

- Cache-stable layout, token ledger, reducers.
- T0–T2 compaction, summary v0.
- Memory and AGENTS.md chain.

**Acceptance:** prefix hash stable; constraint retention test passes.

### C2.6 — RAG v1

- Loader, tree-sitter chunker, NIM embedding.
- SQLite-vec + FTS5 hybrid retrieval.
- Local reranker or none.
- Citations and index generation.

**Acceptance:** recall/faithfulness baseline; p95 under 150 ms on 100k files.

### C2.7 — Server and SDK skeleton

- TCP/WS/HTTP+SSE.
- Token auth, multi-client.
- TS/Python generated types.

**Acceptance:** two clients attach; approval resolves correctly; SDK ping works.

### C2.8 — Phase 2 benchmark

- 50-task benchmark.
- Cost and latency.
- Failure taxonomy.

**Acceptance:** no regression against Phase 1; baseline published internally.

**Phase 2 gate:** daily dogfood two weeks; 50-task benchmark; no data loss.

---

## 7. Phase 3 — Native platform GA and security

**Duration:** 8–12 weeks solo + AI.
**Entry:** Phase 2 gate.
**Goal:** safe by default on eight platform combinations.

### C3.1 — MXC production

- Lifecycle, policy compiler, proxy, PTY, diagnostics.
- Telemetry off.
- Host build probe and fail-closed.

### C3.2 — Windows 10 AppContainer

- Profile, ACL, Job Object, low integrity.
- Network off by default.
- Elevated strict tier.
- Unsandboxed approval.

### C3.3 — PowerShell and cmd

- Parsers, cmdlets, aliases, pipelines, script blocks.
- Wrapper unwrapping.
- Protected profiles.
- ARM64 tests.

### C3.4 — Full-tool sandbox

- File tools, MCP, hooks, plugins, forge, browser inside the boundary.
- No Bash-only split.

### C3.5 — Red team

- Symlinks, junctions, TOCTOU, /proc, mount, ptrace, LD_PRELOAD.
- Docker socket, metadata IP, DNS exfiltration, env leaks.
- PowerShell bypasses.

### C3.6 — Audit and encryption

- Hash chain, signed heads, export.
- Encryption at rest.
- Retention and deletion.

### C3.7 — Managed policy v1

- Root-owned file, signature, key ID, expiry.
- Lock mode and feature disables.

### C3.8 — Platform matrix report

- Windows 10 x64/ARM64, Win11 x64/ARM64, macOS Intel/ARM, Linux x64/ARM.
- Exact support tiers.

**Phase 3 gate:** zero escapes across eight combinations; injection 95%; no critical/high review findings.

---

## 8. Phase 4 — Orchestration at scale

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 3 gate.
**Goal:** parallel and delegated work as engine primitives.

### C4.1 — Subagents
- In-process, fork, worktree, container.
- Claude Code, Codex, DSH, ACP providers.
- Budgets, result contract, background.

### C4.2 — Worktrees and containers
- Isolation, merge, cleanup, lost-edit tests.

### C4.3 — Teams
- Lead, teammates, shared task list, mailbox, file locks.

### C4.4 — Workflows
- Native DAG + QuickJS.
- Fan-out, map-reduce, plan-execute-verify, debate, pipeline, migration swarm.
- Resumable runs.

### C4.5 — 100+ agents
- Fair scheduling, budgets, cancellation, no orphans.
- 24-hour soak.

### C4.6 — Best-of-N
- Diversified attempts, verification filter, judge, merge, cost.

### C4.7 — Budget governor
- Tokens, cost, wall time, steps.
- Graceful stop.

**Phase 4 gate:** 100-agent workflow within budget; 24h soak; no lost edits.

---

## 9. Phase 5 — Ecosystem

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 4 gate.
**Goal:** match the Claude Code/Codex ecosystem surface.

### C5.1 — MCP client/server
- stdio, streamable HTTP, SSE, OAuth, resources, prompts, sampling, elicitation.
- Latest two revisions.

### C5.2 — Skills
- SKILL.md, precedence, progressive loading, allowed-tools, scripts in sandbox.

### C5.3 — Hooks and commands
- All lifecycle events, command/HTTP/prompt/agent/WASM.
- Merge semantics, timeout, test command.

### C5.4 — Plugins
- Manifest, sources, permissions, lockfile, signing, hot reload.

### C5.5 — ACP
- Editor host adapter.

### C5.6 — SDKs
- TypeScript and Python, in-process tools, hooks, permission callback.

### C5.7 — Compatibility
- AGENTS.md, SKILL.md, Claude/Codex discovery; plugin import later.

**Phase 5 gate:** public MCP servers and skills work; ACP works; SDK conformance; injection 95%.

---

## 10. Phase 6 — Forge, code mode and RAG expansion

**Duration:** 6–8 weeks solo + AI.
**Entry:** Phase 5 gate.

### C6.1 — Forge core
### C6.2 — Forge backends
### C6.3 — Code mode
### C6.4 — WASM host
### C6.5 — Marketplace v1
### C6.6 — RAG provider expansion

**Phase 6 gate:** forge security review; code mode limits; RAG swaps without consumer changes.

---

## 11. Phase 7 — Autonomy and remote

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 6 gate.

### C7.1 — Goal mode
### C7.2 — Schedules and triggers
### C7.3 — Remote OpenShell
### C7.4 — Browser
### C7.5 — Computer use
### C7.6 — Review and security workflows
### C7.7 — Git-native workflows

**Phase 7 gate:** long-horizon eval; remote handoff; browser domain policy; 24h soak.

---

## 12. Phase 8 — Harness superiority and engine GA

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 7 gate.

### C8.1 — Harness Lab full suite
### C8.2 — Same-model benchmark runs
### C8.3 — Profile tuning
### C8.4 — Performance hardening
### C8.5 — Security review and pen test
### C8.6 — Packaging, docs and engine GA

**Phase 8 gate:** 68%+ Terminal-Bench 2.0, 76%+ SWE-bench Verified, 0.9x cost, zero critical findings.

---

## 13. Phase 9 — UI, deferred

Not in the current program. After engine GA:

- TUI
- Desktop (Tauri 2)
- Web
- VS Code / JetBrains / Zed via ACP
- Mobile / remote control

---

## 14. Timeline and checkpoint count

| Phase | Solo + AI | Checkpoints |
| --- | --- | --- |
| 0 Foundations | 4–6 weeks | 7 |
| 1 Core skeleton | 6–8 weeks | 6 |
| 2 Tool/context/RAG | 8–10 weeks | 8 |
| 3 Platform/security | 8–12 weeks | 8 |
| 4 Orchestration | 8–10 weeks | 7 |
| 5 Ecosystem | 8–10 weeks | 7 |
| 6 Forge/code mode | 6–8 weeks | 6 |
| 7 Autonomy/remote | 8–10 weeks | 7 |
| 8 Harness/GA | 8–10 weeks | 6 |
| 9 UI | later | — |

Total engine: roughly 64–84 weeks of work, 18–24 months calendar with review and rework. This is tighter than the earlier 24–30 month estimate because the Codex fork and MXC reduce platform work; it is still a solo effort, so treat the lower bound as optimistic.

## 15. Critical path

~~~text
C0.1 readiness
  -> C0.2 Codex build
  -> C0.3 Chat Completions wire
  -> C0.4 NIM tool call
  -> C0.5 MXC probe
  -> C0.6 Harness Lab
  -> C0.7 fork gate
  -> C1.2 event log/protocol
  -> C1.3 turn loop
  -> C1.4 tools
  -> C1.5 CLI
  -> C1.6 recovery
  -> C2.1 edit
  -> C2.2 scheduler
  -> C2.3 policy
  -> C3.1 MXC production
  -> C3.5 red team
  -> C4.1 subagents
  -> C5.1 MCP
  -> C6.1 forge
  -> C7.1 goals
  -> C8.1 benchmark
  -> C8.6 GA
~~~

The longest pole is Phase 3 platform security, followed by context/RAG quality.

## 16. Phase gates

A phase gate requires:

- every checkpoint done or explicitly waived by the owner,
- tests green on the current platform,
- a written gate report,
- PROGRESS.md updated,
- commit and push,
- owner sign-off.

No gate can be signed by the AI alone.

## 17. Owner sign-off

The owner approves:

- phase gates,
- public release,
- repo visibility,
- security defaults,
- benchmark claims,
- scope cuts.

The AI lead proposes and implements. It does not self-approve.

## 18. Checkpoint status summary

| Checkpoint | Status |
| --- | --- |
| C0.1 Environment and repo | done |
| C0.2 Codex baseline build | pending |
| C0.3 Chat Completions wire | pending |
| C0.4 NIM provider | pending |
| C0.5 MXC probe | pending |
| C0.6 Harness Lab | pending |
| C0.7 Fork gate | pending |
| Phase 1–8 | pending |
| Phase 9 UI | deferred |
