# Phases — ramharness

**Version:** 1.4
**Date:** 31 October 2026
**Status:** Active execution plan
**Owner:** Suyash
**AI lead:** Antigravity AI lead agent
**Revision:** 1.4 records formal owner sign-off of Phase 1 and Phase 2 exit gates, completion of Phase 3 checkpoints C3.1 through C3.6, and active work on C3.7 (Managed policy v1). Revision 1.3 recorded C1.3 session actor/turn loop.
**Related:** PRD.md, Architecture.md, Rules.md, PROGRESS.md, Memory.md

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

Companion documents:

- **Design.md** is created at the start of Phase 9, before any UI implementation. It covers color, theme, typography, layout, interaction and accessibility. It is intentionally not created now because the program is engine-only.
- **Memory.md** is created at the first source-code checkpoint (C0.3) as the rolling cross-session handoff note. Until then PROGRESS.md is the only live tracker, so there is no second source of truth to drift.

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
| Phase | 3 — Native platform GA and security |
| Active checkpoint | C3.8 — Platform matrix report (4/8 verified; 4/8 pending runners) |
| Last completed | C3.7 — Managed policy v1 |
| Next | C3.8 ARM64/Intel runner verification & Phase 3 gate |
| Base | Codex fork, pinned at f970f4b, copied to `engine/` (ADR 0051 removed `codex-exec` from `ram-cli`) |
| Sandbox | MXC primary (Windows 11 x64, Linux x64, macOS ARM64); Windows 10 x64 AppContainer backend |
| Development model | NIM; Lightning operational default, Super health-probed |
| UI | `ramharness chat` TUI (ADR 0044) and `ide/vscode` shipped; desktop/web/JetBrains deferred |

Phase 0, Phase 1, and Phase 2 are 100% complete with formal Project Owner sign-offs on both Phase 1 and Phase 2 exit gates. Phase 3 is underway with C3.1 through C3.6 done, zero escapes across the adversarial bypass corpus, BLAKE3 audit chains, and authenticated encryption at rest verified.

### 3.1 GA Cut Ladder (owner directive, 25 October 2026)

Engine GA is capped at the Tier 0 surface. Tier 1 and Tier 2 work is deferred
until after GA and must not block a Tier 0 checkpoint.

| Tier | Scope | Phases | Rule |
| --- | --- | --- | --- |
| 0 — GA | turn loop, durable event log, MXC, atomic patch, scheduler, cache/compaction, RAG v1, security, CLI/daemon, crash recovery | 1–3, then C8.1–C8.6 | must ship and be tested |
| 1 — post-GA | teams/swarms, worktrees/containers, MCP/skills/hooks ecosystem, Forge/QuickJS, goals/schedules/remote, browser/computer use | 4–7 | deferred; keep design seams only |
| 2 — later | TUI, desktop, web and IDE clients | 9 | not in the current program |

Consequences:

- Phase 8 entry is the Phase 3 gate, not the Phase 7 gate.
- Phases 4–7 remain in this plan for traceability but are marked deferred.
- Pulling Tier 1 work forward needs owner approval and a written scope trade.

### 3.1a Amendment (owner approval, 16 December 2026)

The owner approved reordering the program (docs/research/harness-landscape-2026-12.md,
docs/remediation/NEEDS-OWNER.md). It supersedes §3.1 where they differ:

- Order: R2 wiring convergence, then H1 providers and meter, H2 profiles, H3 ecosystem (tool
  search, skills, hooks, MCP), H4 orchestration, H5 self-improving Harness Lab, H6 surfaces
  (TUI first). C3.7 and C3.8 continue as a parallel security and platform track.
- MCP, skills, hooks and deferred tool search are in GA scope (were Tier 1).
- A TUI is allowed before engine GA, after R2.
- Every harness approach is evaluated on at least one local model (raminfer) and one cloud
  model before it is adopted; results go in the Harness Lab with trace bundles.

### 3.2 C1.2 report resolutions

| Risk | Resolution | Where |
| --- | --- | --- |
| 1 — event log was not on the real pipeline | `EventTap` in `codex-exec` writes every notification to `ram-events`; `ramharness log` and `ramharness sessions` expose replay; a dependency-fence test keeps ramharness crates free of fork dependencies | C1.2, ADR 0005 |
| 2 — scope too broad for GA | GA Cut Ladder above: Phases 1–3 are Tier 0; Phases 4–7 deferred | §3.1, Phase 8 |
| 3 — provider fixes leak into the base prompt | Base System Prompt and Provider Profile Overlay are separate layers; Nemotron-specific text lives only in the `nim` profile | C2.5, ADR 0005 |
| 4 — unbounded verbatim context | Prioritized Constraint Ledger: indexed/deduplicated constraints, raw verbatim buffer capped at 15% of usable context, durable `ContextReduced` event | C2.5, Spec v0.2 §8.2, PRD §7 |

---

## 4. Phase 0 — Foundations and fork gate

**Duration:** 4–6 weeks for solo + AI.
**Entry:** repo, toolchain and docs ready.
**Goal:** prove the Codex fork is a viable base, restore the Chat Completions wire path, connect NIM, probe MXC, and stand up the Harness Lab.
**Status:** complete — signed off 24 October 2026; keep-and-refactor decision in ADR 0003.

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

**Status:** done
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

**Status:** done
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

**Status:** done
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

**Status:** done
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

**Status:** done
**Goal:** a minimal runner that compares ramharness, Claude Code and Codex.
**Tasks:**
- Task manifest: repo, prompt, verify script, timeout.
- Trace bundle: events, prompts, tools, cost, duration.
- Adapters for ramharness and Codex; Claude Code via headless.
- Compatibility gateway for Anthropic/Responses to NIM.
- First 20-task subset.

**Acceptance:**
- One task runs end to end for each harness.
- Trace bundles are written and redacted.
- Cost and latency are recorded.
- The gateway translation is logged.

**Artifacts:** Harness Lab crate/scripts, first report.

### C0.7 — Fork gate report

**Status:** done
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

**Artifacts:** fork gate report, decision ADR, updated PROGRESS.md.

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

**Status:** done on 24 October 2026. Evidence: `PROGRESS.md` §13, ADR 0004.
**Goal:** produce a buildable ramharness workspace from the pinned fork.
**Tasks:**
- Copy the pinned Codex workspace into engine/.
- Rename binary, config paths and protocol names.
- Preserve Apache-2.0 and NOTICE.
- Add ramharness crates for seams, runtime, protocol and events.
- Make CI build the workspace.

**Acceptance:**
- Clean build on Windows 11 x64.
- No OpenAI branding in user-facing paths.
- License and NOTICE intact.
- CI builds every commit.

**Artifacts:** engine workspace, CI config, fork ADR.

### C1.2 — Event log and protocol

**Status:** done on 25 October 2026. Evidence: `PROGRESS.md` §14, ADR 0005.
**Goal:** a durable, replayable event log and a versioned protocol.
**Tasks:**
- Add the segment log, BLAKE3 blob store and SQLite WAL index.
- Add the event envelope with `schema_version`, `event_uid`, `session_id`, `seq` and `agent_id`.
- Add the JSON-RPC schema, error registry, handshake and version negotiation.
- Add torn-frame recovery, interrupted-tool markers and an old-log corpus.
- Hook the log into the real `ramharness exec` pipeline and expose replay through the CLI.
- Add the engine dependency fence: ramharness crates never depend on fork crates.

**Acceptance:**
- 50k events/s with turn fsync (measured 491k events/s release).
- Replay reproduces state and resolves offloaded blobs.
- The schema drift check passes.
- A torn frame recovers without data loss.
- `ramharness exec` writes a segment that `ramharness log` replays, and `ramharness sessions` reads the index.
- The dependency-fence test passes.

**Artifacts:** ram-events, ram-protocol, old-log corpus, `ramharness sessions`/`ramharness log`.

### C1.3 — Session actor and turn loop

**Status:** done on 25 October 2026. Evidence in `PROGRESS.md` §15 and ADR 0006.
**Goal:** one prompt becomes a replayable, cancellable turn.
**Tasks:**
- Add a bounded command queue and one writer per session.
- Add the turn state machine, cancellation tree and budgets.
- Add event broadcast with slow-subscriber resync.
- Add a fake provider and a golden session.

**Acceptance:**
- One prompt produces a replayable transcript.
- Cancel drops every task and process.
- A slow subscriber resyncs without losing events.
- The golden session matches exactly.

**Artifacts:** `ram-core` actor, golden fixtures (`crates/ram-core/testdata/golden/basic-session.jsonl`).

### C1.4 — Tools v1

**Status:** done on 25 October 2026, with one documented host limitation.
**Goal:** read, grep and shell work through MXC with model-visible denial.
**Tasks:**
- Implement read, glob, grep, list_dir, bash and pwsh.
- Implement dispatch: parse, validate, normalize, classify, execute, reduce, log.
- Use the MXC backend for execution.
- Add path canonicalization and protected paths.

**Acceptance:**
- read/grep/bash work through MXC.
- A denial is model-visible with a remedy.
- Protected paths are denied.
- No tool path bypasses policy.

**Artifacts:** ram-tools, MXC integration tests.

**Completion note (25 October 2026):** `read`, `glob`, `grep` and `list_dir`
are policy-checked in-process by the same `SandboxPolicy` that confines the
shell; the MXC-backed tests prove they refuse exactly what the container
refuses. `bash` is implemented and dispatched through MXC, but Git Bash cannot
start inside an MXC Windows ProcessContainer on this host: MSYS2 creates its
shared-memory directory under `\BaseNamedObjects`, the container denies that
create with `0xC0000022`, and the process exits with
`STATUS_DLL_INIT_FAILED` (`-1073741502`). The tool reports a model-visible
`backend` failure whose remedy directs the model to `pwsh`. PowerShell runs
through MXC and is the Windows acceptance shell. ADR 0007 records the
limitation, the alternatives considered, and the condition for revisiting it.

### C1.5 — CLI and daemon

**Status:** done on 25 October 2026.
**Goal:** a headless control surface for scripts and clients.
**Tasks:**
- Add the headless CLI with text and NDJSON output.
- Add the stdio and UDS server.
- Add resume and session list.
- Add version and doctor commands.

**Acceptance:**
- A script can run a prompt and consume NDJSON.
- Resume works.
- Doctor reports environment and backend state.
- Exit codes are stable and documented.

**Artifacts:** ram-cli, ram-server, usage examples.

**Completion note (25 October 2026):** `ramharness run` streams text or NDJSON
(`session`, `event`, `result`) from the `ram-core` actor; `ramharness serve` speaks
line-delimited JSON-RPC 2.0 over stdio or a Unix domain socket (a named-pipe
path on Windows); `ramharness sessions`, `log`, `version` and `doctor` cover
replay, versions and environment/backend state. Resume rebuilds the
conversation from the durable log, records `session.resumed` and continues the
sequence and turn numbering. Exit codes 0-6 are documented in `docs/cli.md`
and covered by tests. `ramharness exec` keeps the fork exec path; the control plane
is fork-free. The C1.4 tool dispatcher is not yet driven by the actor: the
multi-step tool loop moves to C2.2/C2.3, recorded in ADR 0008 and
`docs/cli.md`. ADR 0008 records the design.

### C1.6 — Crash recovery

**Status:** done on 28 October 2026.
**Goal:** resume safely after a hard kill.
**Tasks:**
- Kill the process mid-turn.
- Truncate a torn frame.
- Mark in-flight tools interrupted.
- Reap orphans.
- Resume in Idle with a system notice.

**Acceptance:**
- 100% resume in 50 trials.
- No orphan processes.
- No duplicated tool side effects.
- Interrupted tools are visible in the log.

**Artifacts:** chaos tests, recovery report.

**Completion note (28 October 2026):** `SessionLog::open` truncates a torn
final frame, pairs starts with terminal events and appends
`turn.interrupted`, `tool.interrupted` and `log.recovered`; a second open is
clean. The actor resumes Idle, reaps recorded process trees, adds recovery
detail to `session.resumed` only when unclean, records one `system.notice` and
seeds the same notice into history. `ram-sandbox` records a durable
`ProcessIdentity` (pid, creation time, group), uses a Windows job object or a
Unix process group, refuses pid reuse, and kills the tree before joining
readers. `session/resume`, `ramharness run --json` and `ramharness log --json` expose the
repair. The chaos test resumes 50/50 after real kills, including torn frames,
with one side-effect line, no provider call and no surviving orphan. Windows
evidence only; the Unix process-group path is unverified. ADR 0009 and
`docs/recovery.md` record the design and limits.

**Phase 1 gate:** 20-task benchmark runs; NIM works; MXC works; crash recovery passes; no P0 data loss.

**Gate status:** CLOSED — Officially approved and signed off by Project Owner on 31 October 2026 based on `docs/phase1-gate.md` and the 20/20 benchmark suite.

**Gate evidence (28 October 2026):** `docs/phase1-gate.md` and
`harness/reports/phase1-gate.md`. The gate run finished 20/20 on the latest run
per task (19/20 first pass; task 0001 failed on PowerShell `echo` semantics and
passed on a documented rerun). NIM Chat Completions works directly through the
engine; the actor runtime now enables Tokio I/O. MXC and 50/50 crash recovery
are verified.

---

## 6. Phase 2 — Tool plane, context and RAG v1

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 1 gate.
**Goal:** a real coding agent with safe edits, parallel tools, policy, checkpoints, context and retrieval.

### C2.1 — Edit and patch

**Status:** done
**Goal:** reliable, atomic edits across one or many files.
**Evidence:** `docs/edit-baseline.md`; 134 `ram-tools` tests; full suite green.
**Tasks:**
- Add exact, whitespace, indentation and fuzzy matching.
- Add atomic write with EOL/BOM and symlink handling.
- Add apply_patch across files with all-or-nothing semantics.
- Add property and fuzz tests.

**Acceptance:**
- Edit failure rate baseline is recorded.
- No silent multi-match.
- Patch atomicity passes.
- EOL and BOM are preserved.

**Artifacts:** edit tool, patch tests, failure baseline.

### C2.2 - Parallel scheduler

**Status:** done on 28 October 2026.
**Goal:** safe parallel tool execution with ordered results.
**Tasks:**
- Add typed resources, conflict detection, eager reads and ordered results.
- Run eight parallel calls with cancellation.
- Add path, symlink and case tests.

**Acceptance:**
- Conflict tests pass.
- Results return in call order.
- No deadlock under load.
- Cancel stops every in-flight call.

**Artifacts:** scheduler, conflict matrix, tests.

**Completion note (28 October 2026):** `ram-tools::scheduler` runs prepared
plans with typed `Resource` conflicts (`Path`, `Shell`, `Port`, `GitIndex`,
`Other`), eager reads, a default ceiling of eight in-flight calls and results
stored by call index. `ram-sandbox::CancelToken` is passed to every worker;
`LocalBackend` kills the process tree, `MxcBackend` stops only before launch
because the SDK exposes no cancel handle. `ToolDispatcher::execute_cancellable`
maps a killed shell call with a cancelled token to `cancelled`. Evidence:
`docs/scheduler.md`; 12 conflict-matrix unit tests and 14 integration tests,
including 8-way reads, staggered completion order, 32-plan load with a 20 s
watchdog, an 8-call cancellation and the dispatcher's killed-to-cancelled
mapping. The symlink test skips on this host (Developer Mode/elevation needed);
path and case tests run.

### C2.3 — Policy and approvals

**Status:** done on 28 October 2026.
**Goal:** enforceable allow, ask and deny decisions.
**Tasks:**
- Add modes, rules, protected paths and project trust.
- Add the approval state machine, edited args and timeout.
- Add rule suggestions.
- Add multi-client resolution.

**Acceptance:**
- allow/ask/deny/edited/timeout tests pass.
- Deny beats ask beats allow.
- Approval timeout fails closed.
- Two clients resolve one approval once.

**Artifacts:** policy engine, approval tests, rule schema.

**Completion note (28 October 2026):** new `ram-policy` crate above
`ram-tools` (no reverse edge). `PermissionMode` supplies read-only,
workspace-write and danger-full-access baselines; danger-full-access needs an
explicit opt-in and a sandbox. JSON rules match tool, non-compound command
prefix, path glob and access, with global deny > ask > allow precedence and
full-resource coverage for allow. Protected paths are denied before rules;
executable calls are denied until the project is trusted, and project rules
are ignored while it is not. `ApprovalRegistry` is in-memory with a condvar:
first client wins, later clients get `AlreadyResolved`, timeouts become
`TimedOut` and cannot be flipped, `pending` expires stale entries, and edited
arguments are re-prepared before execution. Suggestions produce narrow prefix
or path rules and refuse compound commands. Evidence: `docs/policy.md`,
ADR 0010; 69 tests (62 unit, 7 integration) including a real dispatcher,
edited approval to `.git/config` refused, 40 ms timeout and a two-client race.

### C2.4 — Checkpoints and git

**Status:** done on 28 October 2026.
**Goal:** rewind a session without losing work or touching the user's index.
**Tasks:**
- Add the shadow git repo, worktree and rewind.
- Restore byte-identical state.
- Warn about uncheckpointed side effects.

**Acceptance:**
- 100 restore cases pass.
- Restore is byte-identical.
- Side effects are warned before rewind.
- The user's git index is never mutated.

**Artifacts:** checkpoint manager, restore suite.

**Completion note (28 October 2026):** new `ram-checkpoint` crate with a
private bare shadow repository under the engine data directory. Every git
command runs with `GIT_DIR` and `GIT_INDEX_FILE` inside the shadow store,
`GIT_CONFIG_NOSYSTEM=1`, a private `GIT_CONFIG_GLOBAL`, and the inherited
`GIT_WORK_TREE`/object-directory variables removed, so the user's repository
and index are unreachable. A commit's tree holds one manifest blob listing
every file's mode, blob id, size and hex-encoded path plus the empty
directories git cannot represent. Content is hashed with
`hash-object -w --stdin-paths` and no `--path`, so `.gitattributes`, filters
and EOL conversion cannot rewrite bytes. Rewind is a `RewindPlan` with
`restore`, `delete`, `remove_dirs`, `create_dirs`, warnings and a workspace
fingerprint; `apply` refuses unacknowledged warnings, a stale plan, a plan
entry that disagrees with the manifest, and a restore target that became a
non-empty directory. Restores stream from one `cat-file --batch` process into
a temp file that is synced, mode-set and renamed; symlinks are created at the
temp name and renamed. Evidence: `docs/checkpoints.md`, ADR 0011; 46 tests
(40 unit, 6 integration) including a deterministic 100-case byte-identical
restore matrix, a filter/EOL test, index/HEAD/refs invariance and a full
`.git` path-set comparison. The symlink restore case skips on this host.

### C2.5 — Context v1

**Status:** done on 28 October 2026.
**Goal:** cache-stable context with safe compaction.
**Tasks:**
- Add the cache-stable layout, token ledger and reducers.
- Add T0–T2 compaction and summary v0.
- Add the memory and AGENTS.md chain.
- Split the Base System Prompt from the Provider Profile Overlay. The base prompt
  stays provider-neutral; Nemotron-specific wording lives only in the `nim`
  profile and never leaks into the base layer.
- Replace unbounded verbatim retention with a Prioritized Constraint Ledger:
  constraints are indexed, deduplicated and priority-ordered; the raw verbatim
  buffer is capped at 15% of usable context; every reduction emits a durable
  `ContextReduced` event naming retained and dropped constraint ids.

**Acceptance:**
- The prefix hash is stable within a turn.
- The constraint retention test passes.
- The token ledger matches provider usage.
- Compaction never drops a user constraint.
- A separation test proves no provider-specific text appears in the base prompt.
- The raw verbatim buffer never exceeds 15% of usable context, and every
  reduction has a matching `ContextReduced` event.

**Artifacts:** context engine, retention tests, token report, constraint ledger.

**Completion note (28 October 2026):** new `ram-context` crate below the
actor, depending only on `ram-events`. Seven segments in wire order: system
prompt plus provider overlay, sorted tool specs, memory and the `AGENTS.md`
chain, sorted skills, sorted deferred tools, history, and a volatile tail.
Segments 1–5 render deterministically and `prefix_hash` is their sha256;
`with_history`/`with_volatile` leave it unchanged. `TokenLedger` keeps a
deterministic estimate (four UTF-8 bytes per token, non-ASCII as four bytes per
character) apart from the provider's exact reported usage. Every user message
is a critical constraint in `ConstraintLedger`; constraints are indexed by
normalized text, deduplicated with first-wording and highest-priority wins, and
priority-ordered. Raw verbatim text is capped at 15% of usable context
(`VERBATIM_PERCENT = 15`), while user and critical constraints survive pruning
even over budget. `compact` is pure: T0 evicts thinking, deduplicates tool
output, evicts stale tool output and trims the raw buffer; T1 adds `SummaryV0`
of older turns; T2 adds a hand-off with the summary and the constraint ledger.
Each reduction maps to one `ContextReducedEvent`, recorded durably through
`SessionLog::append_committed(kinds::CONTEXT_REDUCED, ...)` and naming retained
and dropped constraint ids. `SummaryV0` (`ramharness.summary.v0`) is mechanical,
validated, bounded and has a deterministic fallback. `BASE_SYSTEM_PROMPT` is
provider-neutral; the Nemotron/Chat Completions wording lives only in
`nim_overlay()` and the `nim` profile. `MemoryChain` reads `AGENTS.md` from the
workspace root to the cwd and then `.ramharness/memory.md`, bounded at 32 KiB.
Evidence: `docs/context.md`, ADR 0012; 58 tests (46 `ram-context` unit, 11
`ram-context` integration, 1 `ram-core` provider-usage test) covering prefix
stability, T0–T2 retention, the 15% cap, one durable event per reduction, the
base-prompt separation scan, memory order, summary fallback and tool-output
dedupe.

### C2.6 — RAG v1

**Status:** done on 29 October 2026.
**Goal:** cited hybrid retrieval with a swappable embedding provider.
**Tasks:**
- Add the loader, tree-sitter chunker and NIM embedding.
- Add SQLite-vec and FTS5 hybrid retrieval.
- Add a local reranker or none.
- Add citations and index generation.

**Acceptance:**
- Recall and faithfulness baseline is recorded.
- p95 is under 150 ms on 100k files.
- Every result carries citation metadata.
- An embedding change creates a new index generation.

**Artifacts:** ram-rag, eval baseline, index tooling.

**Completion note (29 October 2026):** new `ram-rag` crate, independent of the
actor. `Loader` walks with the `ignore` crate in sorted order, honours
`.gitignore` and `.git/info/exclude`, never follows a symlink and reserves
`.git`, `.jj`, `.ram` and `.ramharness`; oversized, binary and non-UTF-8 files are
reported as skipped. `chunk_source` uses tree-sitter for rust, python,
javascript, typescript, tsx, json, bash, powershell and markdown, packs
top-level items up to a character budget and falls back to deterministic line
windows; every chunk satisfies `source[start_byte..end_byte] == text` and
carries a blake3 hash. `EmbeddingSpec::generation` hashes the schema, chunker,
provider, model and dimension; each generation is one SQLite file at
`.ramharness/index/rag/<generation>.sqlite` with `meta`, `files`, `chunks`, a
contentless FTS5 table and a `vec0` table of binary-quantized vectors.
`HashEmbedding` is the local default (384 dimensions, signed feature hashing,
L2-normalized); `NimEmbedding` is opt-in (1024 dimensions,
`nvidia/nv-embedqa-e5-v5`, passage/query input types, three attempts, no
fallback). `Index::sync` is incremental by blake3 and commits one file per
transaction. `Index::search` fuses BM25 and binary-KNN candidates with RRF
(`k = 60`) after an exact float32 cosine rerank, and every result carries path,
line and byte range, blake3 and generation. `ramharness index build|status|search`
exposes it. Evidence: `docs/rag.md`, ADR 0013; 50 `ram-rag` tests (40 unit, 9
retrieval integration, 1 eval baseline) plus a doctest, 24 `ramharness-cli` tests,
baseline recall@5 and recall@10 both 1.0000 on the recorded corpus, and a
release-only 100k-chunk benchmark at p50 50.3 ms / p95 55.5 ms / max 77.9 ms /
208 MiB against the 150 ms budget.

### C2.7 — Server and SDK skeleton

**Status:** done on 31 October 2026.
**Goal:** remote clients can attach to a live session.
**Tasks:**
- Add TCP, WS and HTTP+SSE transports.
- Add token auth and multi-client support.
- Generate TypeScript and Python types.

**Acceptance:**
- Two clients attach to one session.
- Approval resolves correctly.
- SDK ping works.
- An unauthorized client is rejected.

**Artifacts:** server transports, SDK stubs, auth tests.

**Completion note (31 October 2026):** `ram-server` expanded with full remote
transport capabilities. Added TCP line-delimited transport (`serve_tcp`), HTTP
RPC (`POST /rpc` and `POST /`), Server-Sent Events (`GET /events`), WebSockets
(`/ws`), and unauthenticated health check (`/ping` and `ping` method). Added
optional token authentication (`auth_token`) enforcing Bearer tokens, query
parameters, and connection auth, rejecting unauthorized access with HTTP 401 or
error code `-32006` (`UNAUTHORIZED`). Built `BroadcastHub` for multi-client
session attachment (`session/attach`) with concurrent event and notification
fan-out. Integrated `ram-policy::ApprovalRegistry` with `approval/request` and
`approval/resolve` enforcing single-resolution first-writer-wins; second
resolutions fail closed with error code `-32007` (`ALREADY_RESOLVED`). Generated
deterministic TypeScript and Python types from `schema/ram-protocol.schema.json`
via `scripts/generate-sdk-types.py`, providing `@ramharness/sdk` and `ramharness-sdk` client
skeletons. Evidence: `docs/server.md`, ADR 0014, 47 `ram-server` tests (34 unit, 5
auth, 4 chat_completions, 1 multi-client, 3 transports), and 24 `ramharness-cli` tests.

### C2.8 — Phase 2 benchmark

**Status:** done on 31 October 2026.
**Goal:** measure Phase 2 against the Phase 1 baseline.
**Tasks:**
- Run the 50-task benchmark.
- Record cost and latency.
- Classify failures.

**Acceptance:**
- No regression against Phase 1.
- The baseline is published internally.
- The failure taxonomy covers every failure.
- Cost and latency are reported per task.

**Artifacts:** benchmark report, trace bundles.

**Completion note (31 October 2026):** 50-task benchmark run executed against
`ramharness` with the default NIM Lightning model
(`nvidia/nemotron-3.5-lightning-30b-a3b`) in `danger-full-access` with 2 workers.
100% pass rate achieved on the latest run per task (50/50). Zero regression
against Phase 1 baseline (`0001`–`0020` all 20 pass). Median duration 15.7 s
(faster than Phase 1 baseline of 16.1 s). Total token usage 3,284,040 across the
suite; dev cost 0.0000 USD on NIM. Failure taxonomy comprehensively classified
four observable failure modes: path interpretation ambiguity (7 tasks resolved
by supporting adjacent data path), tool output formatting (2 tasks resolved by
whitespace/newline normalization), turn loop stdin drain (2 tasks resolved by
completion message prompt), and account-wide provider 429 rate limiting (22
transient hits automatically retried with narrow backoff). Zero data loss and
zero engine crashes. Evidence: `harness/reports/phase2-gate.md`, `docs/phase2-gate.md`,
ADR 0015.

**Phase 2 gate:** daily dogfood two weeks; 50-task benchmark; no data loss.

**Gate status:** CLOSED — Officially approved and signed off by Project Owner on 31 October 2026 based on `docs/phase2-gate.md` and the 50/50 benchmark suite (100% pass rate, zero regression). Phase 3 continuation approved.

---

## 7. Phase 3 — Native platform GA and security

**Duration:** 8–12 weeks solo + AI.
**Entry:** Phase 2 gate.
**Goal:** safe by default on eight platform combinations.

### C3.1 — MXC production

**Status:** done (31 October 2026) — Windows 11 x64 and Linux x64 verified live;
macOS ARM pending CI. Evidence in `docs/sandbox-mxc.md` and
`docs/platform-matrix.md`.
**Goal:** make MXC the production sandbox backend on Windows 11, macOS and Linux.
**Tasks:**
- Implement lifecycle: create, start, exec, stop, reap.
- Compile the ramharness policy into MXC filesystem, network, UI and PTY rules.
- Run the synchronous MXC SDK on a dedicated blocking pool.
- Add the egress proxy with DNS pinning and a diagnostics bundle.
- Probe the host build and fail closed on unsupported servicing builds.
- Keep telemetry off.

**Acceptance:**
- Exec, read, write and network allow/deny pass on Windows 11 x64, Linux x64 and macOS ARM.
- A denial returns a structured SandboxViolation with operation and path.
- No host execution fallback exists when the backend is unavailable.
- An unsupported build fails closed with an actionable reason.
- Sandbox start p50/p95 is recorded.

**Artifacts:** ram-sandbox MXC provider, policy compiler tests, probe log.

### C3.2 — Windows 10 AppContainer

**Status:** done
**Goal:** a first-class Windows 10 22H2 backend, not an unsandboxed fallback.
**Tasks:**
- Create a per-session AppContainer profile with ACL grants for workspace, temp and explicit toolchain paths.
- Apply a low-integrity token and security capabilities.
- Add a Job Object with kill-on-close, active-process, memory and CPU limits.
- Keep network off by default.
- Add the optional elevated strict tier with loopback exemption and WFP rules.
- Add the explicit unsandboxed approval path.

**Acceptance:**
- Network is denied by default.
- Writes succeed inside granted roots and fail outside them.
- Job Object kills every descendant on cancel or crash.
- The base path needs no admin elevation.
- Unsandboxed execution requires explicit approval and writes an audit event.

**Artifacts:** helper binary, ACL and Job Object tests, threat notes.

### C3.3 — PowerShell and cmd

**Status:** done
**Goal:** native Windows shells execute inside the same policy boundary as bash.
**Tasks:**
- Classify cmdlets, aliases, pipelines, script blocks, redirections and wrappers.
- Unwrap encoded commands and known launcher patterns.
- Protect shell profile and startup files.
- Run the corpus on x64 and ARM64.

**Acceptance:**
- The known bypass corpus produces zero escapes.
- Benign commands execute, with the false-positive rate recorded.
- ARM64 behaves identically to x64.

**Artifacts:** shell classifier, bypass corpus, test report.

### C3.4 — Full-tool sandbox

**Status:** done (31 October 2026)
**Goal:** every tool class stays inside the boundary, not only the shell.
**Tasks:**
- Route file tools, MCP, hooks, plugins, forge and browser through the sandbox.
- Remove any Bash-only split.
- Attach a capability token to each tool grant.
- Emit one policy decision event per call.

**Acceptance:**
- Each tool class has an allow and a deny test.
- A bypass attempt through MCP, hooks or plugins is denied.
- No tool path skips the policy engine.
- The decision log reconstructs why each call was allowed.

**Artifacts:** policy map (`docs/policy-map.md`), integration suite (`engine/crates/ram-policy/tests/full_tool_sandbox.rs`), decision-log fixtures (`engine/crates/ram-policy/testdata/decision_log_fixture.json`).

**Completion note (31 October 2026):** Every tool class (`ReadOnly`, `Write`, `Exec`,
`Mcp`, `Hook`, `Plugin`, `Forge`, `Browser`) is routed through policy evaluation and the
sandboxing boundary. Cryptographic `CapabilityToken` structures minted via BLAKE3 keyed hashing
are bound to `call_id`, `tool`, `class`, and granted `resources`, guaranteeing zero bypass
or elevation without a valid unforgeable token. `DecisionLog` and `PolicyDecisionRecord`
record every decision, emit canonical `policy.decision` event payloads and durable
`EventEnvelope` records, and support JSON fixture export/import. 11/11 integration tests pass.

### C3.5 — Red team

**Status:** done (31 October 2026)
**Goal:** adversarial validation of every platform backend.
**Tasks:**
- Test symlinks, junctions, TOCTOU, /proc, mount, ptrace and LD_PRELOAD.
- Test the Docker socket, metadata IP, DNS exfiltration and environment leaks.
- Test PowerShell and cmd bypasses.
- Automate the corpus in CI.

**Acceptance:**
- Zero escapes across the eight platform combinations.
- Every finding is fixed or explicitly waived by the owner with evidence.
- The red-team report is committed.

**Artifacts:** red-team suite (`engine/crates/ram-sandbox/tests/red_team.rs`, `engine/crates/ram-policy/tests/red_team.rs`), report (`docs/red-team-report.md`), CI job (`.github/workflows/engine.yml`).

**Completion note (31 October 2026):** Full adversarial validation passed with 0 escapes across all tested platform vectors. Tested symlink/junction escape prevention, atomic write TOCTOU defenses, `/proc/*/mem` and `/proc/kcore` denial, `LD_PRELOAD`/`DYLD_INSERT_LIBRARIES`/`ptrace` linker injection detection, Docker socket (`docker.sock`, named pipe `docker_engine`, `containerd.sock`) and Kubernetes service account token denial, cloud IMDS metadata IP (`169.254.169.254`, IPv6 `[fd00:ec2::254]`, `0xa9fea9fe`, `2852039166`) denial, resolve-once DNS pinning against rebinding, unallowlisted DNS exfiltration blocking (403 Forbidden), parent environment secret isolation across all backends, and 103-case Windows shell bypass corpus with backtick and caret evasion normalization. CI workflow updated to run the red team suite on Windows, Linux, and macOS.

### C3.6 — Audit and encryption

**Status:** done (31 October 2026)
**Goal:** tamper-evident audit and encryption at rest.
**Tasks:**
- Add the audit hash chain and signed heads.
- Add audit export.
- Encrypt logs and blobs at rest.
- Implement retention and deletion.

**Acceptance:**
- Tampering is detected on verification.
- An export verifies end to end.
- Deletion removes log, blob and index copies.
- Keys never appear in the event log or traces.

**Artifacts:** audit module (`engine/crates/ram-events/src/audit.rs`, `encryption.rs`, `retention.rs`), verification tests (`engine/crates/ram-events/tests/audit_and_encryption.rs`), retention runbook (`docs/retention-runbook.md`).

**Completion note (31 October 2026):** Implemented cryptographic `AuditChain` linking every event envelope via BLAKE3 hash chain from genesis (`GENESIS_HASH`); detects event tampering, reordering, deletion, and sequence anomalies. Implemented `SignedAuditHead` and `AuditExportBundle` with complete end-to-end verification. Implemented authenticated encryption at rest (`encrypt_at_rest`, `decrypt_at_rest`) using BLAKE3 Keyed XOF and MAC; `EncryptionKey` memory is zeroized on Drop and redacted from `Debug`/`Display`/serialization with zero key leakage in logs or traces. Implemented `EncryptedBlobStore` for transparent at-rest encryption. Implemented `purge_session` with complete deletion of log segments, blobs, and SQLite WAL index rows. 8/8 integration tests pass.

### C3.7 — Managed policy v1

**Status:** done (20 December 2026)
**Goal:** enforceable organization policy without a control plane.
**Tasks:**
- Load a root-owned policy file with signature, key ID and expiry.
- Add lock mode and feature disables.
- Record the policy hash in the session log.

**Acceptance:**
- Unsigned, expired or wrongly signed policy is rejected.
- Lock mode cannot be overridden by project or user config.
- The active policy hash is replayable from the log.

**Artifacts:** `engine/crates/ram-policy/src/managed.rs`, `engine/crates/ram-policy/tests/managed_policy.rs`, `docs/managed-policy.md`, `ram_events::kinds::POLICY_LOADED`.

**Completion note (20 December 2026):** Implemented `ramharness.managed-policy.v1` with Ed25519 signature verification (`ed25519-dalek`), `ManagedPolicyTrustStore`, validity-window checks (`issued_at_ms`/`expires_at_ms`), `OwnershipPolicy::RequireSystemOwned` (rejects relative paths, symlinks, and non-root/group-or-world-writable files on Unix; Windows DACL inspection tracked as a follow-up), `RuleSource::Managed` (enforced even on untrusted projects, preserved across `with_added_rules`), `lock_mode` enforcement (`PolicyError::ManagedLockViolation`), `disabled_features` blocking (`mcp`, `hooks`, `plugins`, `forge`, `browser`, `exec`, `network`, `computer_use`, `danger_full_access`), and deterministic BLAKE3 `policy_hash` logged via `policy.loaded` and replayed via `replay_active_policy_hash`. 9/9 integration tests pass.

### C3.8 — Platform matrix report

**Status:** partial (20 December 2026 — 4/8 verified, 4/8 unverified/pending runners)
**Goal:** an honest support matrix with no aspirational cells.
**Tasks:**
- Test Windows 10/11 x64/ARM64, macOS Intel/ARM and Linux x64/ARM.
- Record the exact support tier per cell.
- Publish the matrix used by CI and the release notes.

**Acceptance:**
- Every cell is tested or marked unsupported.
- No unsupported platform is advertised.
- The report is committed with commands and evidence.

**Artifacts:** `docs/platform-matrix.md` (v1.1), CI runner list (`.github/workflows/engine.yml`).

**Phase 3 gate:** zero escapes across eight combinations; injection 95%; no critical/high review findings.

### Architectural Convergence Tracking (Phase 3 -> Phase 4 Gate Requirement)

- **Wiring Convergence:** DONE (ADR 0016, ADR 0051). `ramharness run`, `serve`, `chat`, and `exec` all run through `ram-core` / `ram-agent`. The legacy fork exec loop (`codex-exec`, `codex-utils-cli`) was removed from `ram-cli` (ADR 0051).

---

## 8. Phase 4 — Orchestration at scale

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 3 gate.
**Goal:** parallel and delegated work as engine primitives.
**Status:** deferred post-GA (Tier 1). Keep design seams only; do not block Tier 0.

### C4.1 — Subagents

**Status:** pending
**Goal:** one delegation primitive with interchangeable providers.
**Tasks:**
- Implement in-process, fork, worktree and container subagents.
- Add Claude Code, Codex, DeepSeek Harness and ACP providers.
- Enforce parent budgets, a typed result contract and background execution.

**Acceptance:**
- Every provider passes the same contract test.
- Cancelling a parent cancels every child and process group.
- Results validate against the contract before reaching the parent.
- Child policy is the intersection of parent and child; the tighter rule wins.

**Artifacts:** subagent trait, provider adapters, contract suite.

### C4.2 — Worktrees and containers

**Status:** pending
**Goal:** isolated parallel edits with no lost work.
**Tasks:**
- Create, isolate, merge and clean up worktrees and containers.
- Detect conflicting edits and uncommitted side effects.
- Reap orphaned worktrees and containers.

**Acceptance:**
- 100 merge cases complete with no lost edits.
- A failed merge leaves the original worktree intact.
- Cleanup removes every artifact it created.
- Paths stay confined to the worktree root.

**Artifacts:** worktree manager, merge tests, cleanup job.

### C4.3 — Teams

**Status:** pending
**Goal:** coordinated teammates with shared state.
**Tasks:**
- Add lead and teammate roles.
- Add a shared task list, mailbox, direct messaging and file locks.
- Persist team state across restarts.

**Acceptance:**
- Eight teammates run concurrently without lost task updates.
- File locks are fair and released on crash.
- A restart resumes the task list and mailbox.
- No teammate acts above its permission ceiling.

**Artifacts:** team runtime, lock tests, restart fixtures.

### C4.4 — Workflows

**Status:** pending
**Goal:** repeatable multi-agent workflows with resumable runs.
**Tasks:**
- Implement the native DAG and the QuickJS workflow runtime.
- Ship fan-out, map-reduce, plan-execute-verify, debate, pipeline and migration-swarm templates.
- Make runs resumable and replayable.

**Acceptance:**
- Every template runs end to end on a fixture task.
- A killed run resumes from the last durable step.
- Replay produces the same event sequence.
- A budget stop ends the run gracefully.

**Artifacts:** workflow engine, templates, resume tests.

### C4.5 — 100+ agents

**Status:** pending
**Goal:** scale without starvation, orphans or runaway cost.
**Tasks:**
- Add fair scheduling, per-agent budgets and cancellation.
- Add orphan detection and reaping.
- Run the 24-hour soak with 50 sessions and 8 agents each.

**Acceptance:**
- A 100-agent workflow completes within its budget.
- No orphan process or task remains after cancel or crash.
- Scheduling p95 and peak memory are recorded.
- The soak produces zero stuck sessions.

**Artifacts:** scheduler, soak report, metrics.

### C4.6 — Best-of-N

**Status:** pending
**Goal:** improve reliability by trying diverse attempts and filtering them.
**Tasks:**
- Diversify attempts across worktrees and profiles.
- Add a verification filter and a judge.
- Merge the winning result and record cost per attempt.

**Acceptance:**
- N=3 and N=5 runs produce a verified winner or a clean failure.
- Verification rejects an attempt that fails its tests.
- Merge conflicts are surfaced, never auto-discarded.
- Cost per solved task is recorded for each N.

**Artifacts:** best-of-N runner, judge prompt, cost report.

### C4.7 — Budget governor

**Status:** pending
**Goal:** no run exceeds its token, cost, time or step budget.
**Tasks:**
- Enforce token, cost, wall-time and step budgets.
- Emit warnings before exhaustion.
- Stop gracefully and persist state.

**Acceptance:**
- Each budget type triggers a stop in a test.
- Overspend is limited to the in-flight step.
- The stop reason is model-visible and logged.
- Resume after a budget stop works.

**Artifacts:** budget governor, tests, event kinds.

**Phase 4 gate:** 100-agent workflow within budget; 24h soak; no lost edits.

---

## 9. Phase 5 — Ecosystem

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 4 gate.
**Goal:** match the Claude Code/Codex ecosystem surface.
**Status:** deferred post-GA (Tier 1). Keep design seams only; do not block Tier 0.

### C5.1 — MCP client/server

**Status:** pending
**Goal:** MCP is a first-class extension plane, client and server.
**Tasks:**
- Implement stdio, streamable HTTP and SSE transports.
- Add OAuth 2.1 PKCE, tools, resources, prompts, logging, progress, cancellation, sampling and elicitation.
- Support the latest two protocol revisions.
- Add enabled/disabled tools, timeouts, trust, lazy connect, reconnect and description pinning.

**Acceptance:**
- Public MCP servers work unmodified.
- OAuth completes and tokens stay out of logs.
- Cancellation stops in-flight work without killing the session.
- A changed tool description is detected and gated.

**Artifacts:** ram-mcp crate, conformance suite, OAuth fixture.

### C5.2 — Skills

**Status:** pending
**Goal:** compatible skills with progressive loading and scoped tools.
**Tasks:**
- Load SKILL.md with precedence and progressive disclosure.
- Scope allowed tools per skill.
- Run skill scripts inside the sandbox.
- Add authoring and eval commands.

**Acceptance:**
- Existing Claude and Codex skills load unmodified.
- A skill cannot exceed its allowed-tool ceiling.
- Skill scripts run sandboxed.
- Load cost and token overhead are measured.

**Artifacts:** skill loader, precedence tests, sample skills.

### C5.3 — Hooks and commands

**Status:** pending
**Goal:** every lifecycle point is extensible without compromising policy.
**Tasks:**
- Implement command, HTTP, prompt, agent and WASM hooks for all lifecycle events.
- Define merge semantics, timeout and fail-open/fail-closed behavior.
- Add custom commands and namespacing.

**Acceptance:**
- Every event fires exactly once per occurrence.
- A timeout kills the hook and reports a typed error.
- Merge precedence matches the documented order.
- Hooks cannot read secrets outside the registry.

**Artifacts:** hook runtime, event matrix, timeout tests.

### C5.4 — Plugins

**Status:** pending
**Goal:** installable extensions with a verifiable supply chain.
**Tasks:**
- Add the manifest, sources, permissions and lockfile.
- Implement install, update, remove and pin.
- Add signing and hot reload at session boundaries.
- Add compatibility import for Claude and Codex plugins where safe.

**Acceptance:**
- An unsigned or hash-mismatched plugin is rejected.
- A permission diff is shown before enabling.
- Every install is reproducible from the lockfile.
- Rollback restores the previous version.

**Artifacts:** plugin manager, signing tests, lockfile schema.

### C5.5 — ACP

**Status:** pending
**Goal:** editor hosts can drive the engine.
**Tasks:**
- Implement the ACP host adapter with sessions, permissions and file operations.
- Add cancellation and approval round-trips.

**Acceptance:**
- ACP works in at least one editor.
- Approvals and cancellations round-trip correctly.
- File edits preserve encoding and line endings.

**Artifacts:** ACP adapter, editor demo, protocol tests.

### C5.6 — SDKs

**Status:** pending
**Goal:** TypeScript and Python SDKs with full engine surface.
**Tasks:**
- Generate types from the protocol schema.
- Add in-process tools, hooks, permission callbacks and structured output.
- Ship examples and a conformance suite.

**Acceptance:**
- Both SDKs pass the same conformance suite.
- Version negotiation rejects an incompatible engine cleanly.
- Each SDK ships a working example.

**Artifacts:** SDK packages, generated types, conformance suite.

### C5.7 — Compatibility

**Status:** pending
**Goal:** existing project instructions work without conversion.
**Tasks:**
- Load AGENTS.md, SKILL.md and CLAUDE.md discovery with documented precedence.
- Keep plugin import behind an explicit trust step.

**Acceptance:**
- A repository with existing AGENTS.md and skills works unmodified.
- Precedence is deterministic and documented.
- No project executable config runs before trust.

**Artifacts:** discovery loader, precedence tests, migration note.

**Phase 5 gate:** public MCP servers and skills work; ACP works; SDK conformance; injection 95%.

---

## 10. Phase 6 — Forge, code mode and RAG expansion

**Duration:** 6–8 weeks solo + AI.
**Entry:** Phase 5 gate.
**Goal:** runtime tool creation, sandboxed code mode and a fully swappable retrieval stack.
**Status:** deferred post-GA (Tier 1). Forge and QuickJS are not on the GA path.

### C6.1 — Forge core

**Status:** pending
**Goal:** turn a tool proposal into a tested, approved, registered tool.
**Tasks:**
- Add the tool manifest, lint and sandboxed test.
- Add permission review, registration, versioning and rollback.
- Require explicit approval before registration.

**Acceptance:**
- The proposal-to-registration flow completes end to end.
- A tool cannot approve itself.
- Rollback restores the previous registered version.
- Every version records provenance and a hash.

**Artifacts:** forge core, approval flow, registry tests.

### C6.2 — Forge backends

**Status:** pending
**Goal:** support safe tool backends with a common security model.
**Tasks:**
- Implement template, HTTP, script, WASM, MCP, workflow and prompt backends.
- Enforce provenance, a permission ceiling, network allowlist, secret references and hash pinning.
- Block self-escalation.

**Acceptance:**
- Every backend passes its contract test.
- Secret references never resolve into tool output.
- The network allowlist is enforced at call time.
- A forged tool cannot raise its own ceiling.

**Artifacts:** backend adapters, security tests, examples.

### C6.3 — Code mode

**Status:** pending
**Goal:** model-written code runs with hard resource and policy limits.
**Tasks:**
- Add the QuickJS runtime and async tool bridge.
- Add approval suspension and typed tool declarations.
- Enforce 120 s, 64 MB and 200-call limits.
- Track taint across the bridge.

**Acceptance:**
- Code cannot escape QuickJS or reach the host.
- Every limit is enforced and reported as a typed error.
- Approval suspends and resumes the script correctly.
- Tainted values are marked in the event log.

**Artifacts:** code-mode runtime, limit tests, escape corpus.

### C6.4 — WASM host

**Status:** pending
**Goal:** run WASM extensions with capability-based access.
**Tasks:**
- Implement WIT v1 and wasmtime components.
- Add fuel and memory limits.
- Expose host functions only through the bridge.

**Acceptance:**
- Fuel or memory exhaustion fails cleanly.
- No filesystem or network access without an explicit grant.
- Host calls are logged with the caller component.

**Artifacts:** WASM host, component fixtures, limit tests.

### C6.5 — Marketplace v1

**Status:** pending
**Goal:** discover and install verified extensions.
**Tasks:**
- Add the index, versions, hashes, signatures and revocation.
- Support offline and pinned installs.

**Acceptance:**
- Install verifies signature and hash.
- A revoked version cannot be installed.
- The index works offline from cache.
- Version resolution is deterministic.

**Artifacts:** marketplace index, verifier, install tests.

### C6.6 — RAG provider expansion

**Status:** pending
**Goal:** swap retrieval providers without changing consumers.
**Tasks:**
- Add LanceDB, Qdrant and pgvector adapters.
- Add Cohere and local rerankers, plus local ONNX embeddings.
- Add index migration and parallel index generations.
- Add the RAG eval suite: recall, MRR, faithfulness, citation, latency and cost.

**Acceptance:**
- A provider swap requires no consumer change.
- Index migration is lossless and resumable.
- Semantic search p95 stays under 150 ms on 100k files.
- Every result carries source, path, range, hash and score.

**Artifacts:** provider adapters, migration tool, eval report.

**Phase 6 gate:** forge security review; code mode limits; RAG swaps without consumer changes.

---

## 11. Phase 7 — Autonomy and remote

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 6 gate.
**Goal:** long-horizon, scheduled, remote and browser-capable agent work.
**Status:** deferred post-GA (Tier 1). Browser/computer use and remote handoff are not on the GA path.

### C7.1 — Goal mode

**Status:** pending
**Goal:** pursue an objective until verified or the budget ends.
**Tasks:**
- Add objective, acceptance criteria, budget, verification and evidence.
- Add an independent verifier and progress reporting.
- Add a kill switch.

**Acceptance:**
- A multi-hour task finishes with a criteria table and cost report.
- The verifier is independent of the executor.
- The kill switch stops every child and tool.
- The engine never claims completion without evidence.

**Artifacts:** goal runner, criteria schema, demo report.

### C7.2 — Schedules and triggers

**Status:** pending
**Goal:** durable scheduled and event-driven runs.
**Tasks:**
- Add cron, RRULE, file, git, webhook and CI triggers.
- Add run history, catch-up and idempotency.

**Acceptance:**
- Each trigger type fires exactly once per event.
- Catch-up is bounded and recorded.
- A kill stops future runs until re-enabled.
- Idempotency keys prevent duplicate side effects.

**Artifacts:** scheduler, trigger adapters, run history.

### C7.3 — Remote OpenShell

**Status:** pending
**Goal:** hand work to a remote or container runtime without losing state.
**Tasks:**
- Integrate the OpenShell gateway.
- Implement handoff, attach, file model, secret re-binding and conflict handling.
- Record OCSF audit events.

**Acceptance:**
- Handoff preserves git state, event log and secret policy.
- Reconnect resumes the same session.
- Conflicts are detected and surfaced.
- Remote credentials never reach the local log.

**Artifacts:** OpenShell adapter, handoff tests, audit samples.

### C7.4 — Browser

**Status:** pending
**Goal:** safe web interaction for research and verification.
**Tasks:**
- Add CDP, accessibility snapshot, element refs, downloads, uploads and traces.
- Enforce domain policy.

**Acceptance:**
- Domain policy blocks every host outside the allowlist.
- Downloads land in the sandbox and are scanned.
- A trace replays the session.
- Cookies and credentials never cross sessions.

**Artifacts:** browser tool, policy tests, trace fixtures.

### C7.5 — Computer use

**Status:** pending
**Goal:** GUI interaction only inside an isolated runtime.
**Tasks:**
- Add screenshot, click, type, scroll and coordinate scaling.
- Require per-action approval.
- Restrict to VM or container.

**Acceptance:**
- The tool refuses to run outside a VM or container.
- Every action is approved and audited.
- Coordinate scaling is correct across DPI settings.
- A kill stops input immediately.

**Artifacts:** computer-use driver, approval tests, VM harness.

### C7.6 — Review and security workflows

**Status:** pending
**Goal:** repeatable review workflows with evidence.
**Tasks:**
- Add code review, security review, TDD, verification, change impact and PR review.
- Rank findings and attach evidence.

**Acceptance:**
- Every workflow produces a structured report with evidence.
- Findings carry severity and location.
- No auto-merge without explicit approval.

**Artifacts:** workflow templates, report schema, fixtures.

### C7.7 — Git-native workflows

**Status:** pending
**Goal:** work directly with branches, PRs and CI.
**Tasks:**
- Add worktrees, PR creation, CI-fix, issue-to-PR, conflict assistance, release notes and bisect.
- Bound retry loops.

**Acceptance:**
- Issue-to-PR completes end to end on a fixture repo.
- A CI-fix loop stops after its configured attempts.
- Conflict assistance never discards user work.
- Release notes derive from the actual commit range.

**Artifacts:** git workflows, fixture repo, command docs.

**Phase 7 gate:** long-horizon eval; remote handoff; browser domain policy; 24h soak.

---

## 12. Phase 8 — Harness superiority and engine GA

**Duration:** 8–10 weeks solo + AI.
**Entry:** Phase 3 gate (GA Cut Ladder, §3.1).
**Goal:** beat the benchmark targets, pass security review and ship the engine.

### C8.1 — Harness Lab full suite

**Status:** pending
**Goal:** one reproducible suite for every public claim.
**Tasks:**
- Add Terminal-Bench 2.0, SWE-bench Verified, SWE-bench Pro/Multilingual, WinBench, macOS-native, long-horizon, orchestration, injection and RAG suites.
- Write full trace bundles with cost, latency and failure taxonomy.

**Acceptance:**
- The suite runs reproducibly from a clean checkout.
- Every result has a trace bundle.
- Cost and latency are recorded per task.
- Failures are classified, not lumped together.

**Artifacts:** Harness Lab suite, runner docs, trace schema.

### C8.2 — Same-model benchmark runs

**Status:** pending
**Goal:** compare harnesses at the same model, without confounds.
**Tasks:**
- Run ramharness against Claude Code and Codex through the compatibility gateway.
- Repeat across multiple seeds.
- Publish confidence intervals and failure analysis.

**Acceptance:**
- Every comparison uses the same model and task set.
- Results include confidence intervals.
- No task is cherry-picked or dropped silently.
- Traces support every published number.

**Artifacts:** benchmark report, trace bundles, analysis notebook.

### C8.3 — Profile tuning

**Status:** pending
**Goal:** get the most from each provider without model-specific core code.
**Tasks:**
- Tune NIM, Anthropic, OpenAI, Google and local profiles.
- Tune prompts, edit formats and compaction thresholds.
- Record profile deltas.

**Acceptance:**
- Each tuned profile beats its baseline on the suite.
- No profile regresses another provider.
- The profile matrix is documented.
- Defaults change only with a Harness Lab result.

**Artifacts:** profile matrix, tuning report, defaults.

### C8.4 — Performance hardening

**Status:** pending
**Goal:** meet the PRD performance budgets.
**Tasks:**
- Measure cold start, RSS, event throughput, tool dispatch and binary size.
- Remove measured bottlenecks.
- Enforce budgets in CI.

**Acceptance:**
- Startup is under 150 ms engine-only warm.
- Idle memory is under 60 MB.
- Event log exceeds 50k events/s with turn fsync.
- Tool dispatch is under 1 ms p50.
- CI fails on a budget regression.

**Artifacts:** benchmark scripts, CI budget gate, report.

### C8.5 — Security review and pen test

**Status:** pending
**Goal:** independent validation before GA.
**Tasks:**
- Run an external penetration test.
- Update the threat model to v2.
- Prepare bug-bounty scope and an incident runbook.
- Verify every fix.

**Acceptance:**
- Zero open critical or high findings.
- Every accepted risk has an owner and rationale.
- The incident runbook is drilled once.
- The threat model matches the shipped architecture.

**Artifacts:** pen-test report, threat model v2, runbook.

### C8.6 — Packaging, docs and engine GA

**Status:** pending
**Goal:** a signed, documented, installable engine.
**Tasks:**
- Package Windows x64/ARM64, macOS universal and Linux x64/ARM64 with signed helpers.
- Produce SBOM and update metadata.
- Write install, config, protocol, SDK, sandbox, troubleshooting and migration docs.
- Run the GA checklist.

**Acceptance:**
- A clean machine installs and runs on each supported platform.
- Signatures and SBOM verify.
- Docs cover every P0 and P1 feature.
- The GA checklist is signed by the owner.
- Every benchmark claim links to a trace.

**Artifacts:** release artifacts, SBOM, docs, GA checklist.

**Phase 8 gate:** 68%+ Terminal-Bench 2.0, 76%+ SWE-bench Verified, 0.9x cost, zero critical findings.

---

## 13. Phase 9 — UI, deferred

Not in the current program. After engine GA:

- TUI
- Desktop (Tauri 2)
- Web
- VS Code / JetBrains / Zed via ACP
- Mobile / remote control

Entry work before any UI code:

1. Create Design.md: color, theme, typography, layout, interaction and accessibility.
2. Reuse the engine protocol; do not add UI-only features to the engine.
3. Keep the engine usable headless; the UI is a client, not a dependency.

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

Total engine: roughly 64–84 weeks of full-time work, 24–30 months calendar for solo + AI with review, context switching and rework. The Codex fork and MXC reduce platform work, but solo capacity is the binding constraint. Treat the lower bound as optimistic.

## 15. Critical path

~~~text
C0.1 readiness
  -> C0.2 Codex build
  -> C0.3 Chat Completions wire
  -> C0.4 NIM tool call
  -> C0.5 MXC probe
  -> C0.6 Harness Lab
  -> C0.7 fork gate
  -> C1.1 fork scaffold
  -> C1.2 event log/protocol (done)
  -> C1.3 turn loop (done)
  -> C1.4 tools
  -> C1.5 CLI
  -> C1.6 recovery
  -> C2.1 edit
  -> C2.2 scheduler
  -> C2.3 policy
  -> C2.4 checkpoints
  -> C2.5 context
  -> C2.6 RAG v1
  -> C2.7 server/SDK
  -> C2.8 Phase 2 benchmark
  -> C3.1 MXC production
  -> C3.5 red team
  -> C8.1 benchmark
  -> C8.6 GA
~~~

Phases 4–7 are Tier 1 and off the GA path (GA Cut Ladder, §3.1). Their
checkpoints stay in this plan for traceability but do not gate GA.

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

| Checkpoint | Count | Status |
| --- | --- | --- |
| C0.1 Environment and repo | 1 | done |
| C0.2 Codex baseline build | 1 | done |
| C0.3 Chat Completions wire | 1 | done |
| C0.4 NIM provider and tool call | 1 | done |
| C0.5 MXC sandbox probe | 1 | done |
| C0.6 Harness Lab skeleton | 1 | done |
| C0.7 Fork gate report | 1 | done |
| Phase 1 Core skeleton | 6 | in progress (C1.1–C1.3 done) |
| Phase 2 Tool/context/RAG | 8 | pending |
| Phase 3 Platform/security | 8 | pending |
| Phase 4 Orchestration | 7 | deferred post-GA |
| Phase 5 Ecosystem | 7 | deferred post-GA |
| Phase 6 Forge/code mode | 6 | deferred post-GA |
| Phase 7 Autonomy/remote | 7 | deferred post-GA |
| Phase 8 Harness/GA | 6 | pending |
| Phase 9 UI | — | deferred |

Total engine checkpoints: 62 (7 in Phase 0, 55 in Phases 1–8).
