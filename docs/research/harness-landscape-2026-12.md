# Harness Landscape and Strategy — December 2026

**Version:** 0.2
**Date:** 16 December 2026
**Status:** Approved by the owner on 16 December 2026 (see §8 and §9).
**Owner:** Suyash
**Scope:** where ramharness stands, what the best harnesses do today, what the evidence says wins, and a proposed roadmap to make ramharness the best harness available.

---

## 1. Bottom line

1. "All the features" and "the best harness" are no longer the same goal. Microsoft's Freehand
   (December 2026) uses one bash tool and a ~200-word prompt and beats Claude Code, Codex and
   Gemini CLI in all 11 frontier-model settings it tested: +5.1 pp on average at about 45% lower
   cost. With weaker models the first-party harnesses win again, by 5–7 pp.
2. So the winning design is **adaptive**: a thin core that gets out of a frontier model's way,
   plus a full feature set that is loaded only when the model or the task needs it. Every
   feature is a seam, loaded on demand, off the static prompt, and turned on per model tier.
   ramharness's seam-kernel architecture is already shaped for this. Most other harnesses are not.
3. ramharness has the hardest pieces that others lack: a native Windows sandbox (MXC and
   AppContainer), a durable replayable event log, crash recovery and an audit chain. Freehand
   has no sandbox and no native Windows. Claude Code's sandbox is opt-in and does not cover
   native Windows.
4. The biggest risk is not missing features. It is that most ramharness crates are still
   **library only**. Context, scheduler, policy, checkpoints and RAG are not driven by the
   `ram-core` actor, and `ramharness exec` still runs the old Codex loop
   (docs/remediation/PRD-TRACEABILITY.md). Until the actor drives them, none of these
   features reach a user.
5. Recommended order: converge the wiring, ship two profiles (minimal and scaffolded) and
   measure them in the Harness Lab, then add the ecosystem (MCP, skills, hooks, subagents) as
   deferred seams. Last, turn the Harness Lab into a self-improving loop, which is where the
   newest top Terminal-Bench entries come from.

---

## 2. Where ramharness actually stands

Taken from PROGRESS.md, docs/remediation/CLAIMS.md and PRD-TRACEABILITY.md (31 October 2026
audit; last commit 15 December 2026 is the rename).

| Area | State |
| --- | --- |
| Event log, replay, crash recovery (50/50 chaos) | Verified end to end on Windows 11 |
| JSON-RPC control plane (5 transports) | Verified |
| File tools: read, glob, grep, edit (match ladder), transactional apply_patch | Verified in crate tests |
| MXC sandbox (Windows 11) | Wired; Linux and macOS implemented but unverified |
| Windows 10 AppContainer | Implemented, unverified (no Windows 10 host) |
| Policy, approvals, classifier, capability tokens, audit chain, encryption | Library and tests; 1 classifier test failing at audit time |
| Context engine (cache-stable segments, compaction ladder, constraint ledger, memory chain) | Library only |
| Parallel scheduler | Library only |
| Checkpoints and rewind (shadow git) | Library only |
| RAG (hybrid BM25 and vector) | Library plus `ramharness index`; not in the agent loop |
| Providers | NIM and echo only in `ram-server` |
| Subagents, MCP, skills, hooks, plugins, LSP, PTY, worktrees | Not started |
| SDKs (TS, Python) | Stubs |
| CI | Fixed in R1 commits (December); re-verify |
| UI (TUI, web, desktop, IDE) | Deferred to Phase 9 by rule |

Current checkpoint: C3.7 Managed policy v1. Open gate item: "Wiring Convergence" (Phases.md
§7), which says the `ram-core` actor must drive the scheduler, policy and checkpoints on every
surface before Phase 4.

The base engine is a 148-package Codex fork (about 2.15M Rust lines at the fork gate). It
already contains Codex's own MCP, skills, hooks, memories and subagent code. Some ecosystem
work can be lifted out of the fork rather than written from scratch, which should be checked
per feature.

---

## 3. The landscape

### 3.1 Freehand (Microsoft and universities, December 2026)

- Design: a single `bash(command, timeout_s)` tool (timeout 1 s to 24 h, detached jobs
  allowed). A ~0.35K-token static prefix that describes the runtime and prescribes no workflow.
  No edit, search, todo or subagent tools.
- Context: the history lives in `transcript.json` in the provider's native format. **The model
  edits its own transcript** to prune, condense or reorganize it, and malformed edits are
  reverted. There is no output truncation and no automatic compaction by default, only a
  last-resort summary when the history would overflow the window.
- Meter: after each turn, a one-line footer with turn, context size, tokens (cached share),
  cost and elapsed time. It "tells the model where it stands but never what to do."
- Surfaces: TUI, web, desktop (beta), ACP server. MIT licence. No sandbox, no approvals, no
  native Windows.
- Results, Freehand vs first-party: Terminal-Bench 4 with Opus 5.5, 61.9% vs 54.9% (Claude
  Code), $3.38 vs $4.91. OSWorld 2.1 with GPT-6-astra, 76.2% vs 68.3% (Codex), $4.51 vs
  $15.33. Across 10 settings: Freehand 63.2%, Pi 59.3%, first-party 58.4%, DeepSeek Harness
  57.4%, OpenCode 56.8%.
- Where it loses: GPT-6 Sol 29.2% vs Codex 34.9%; Sonnet 5.5 34.9% vs Claude Code 41.6%;
  DeepSeek V4.1 Flash 23.8% vs 28.9%.
- Mechanisms cited: fixed presets backfire (a 30-second timeout turned one wait into 334
  polling calls). Heavy prompts caused false refusals. The model writes task-specific scripts
  instead of chaining tool calls.
- Caveats: small task sets (63–70 on some benchmarks), 2–5 rounds, results from the authors'
  own setup.

### 3.2 First-party harnesses

| | Claude Code | Codex CLI | Gemini CLI → Antigravity CLI |
| --- | --- | --- | --- |
| Static prefix / default tools | ~8.5K / 22 (43 in total, deferred via ToolSearch) | ~15.1K / 23 | ~9.5K / 16 |
| Compaction | Auto, near window − 33K; now triggers around 400K; output clearing; restores files | Server-side compact at ~90%; agent-maintained memories | Compress at 50%, keep last 30%; human-gated memory inbox |
| Safety | Rules → LLM classifier (auto mode) → user; opt-in sandbox; no native Windows sandbox | Starlark execpolicy, hooks, Guardian LLM reviewer (fails closed), native sandboxes | Approval modes; cross-platform sandbox |
| Extension | Hooks, skills (incl. background), plugins and marketplace, MCP, slash commands, output styles | 10 hook events, skills, MCP, TOML roles | 11 hook events, MCP, skills, A2A |
| Orchestration | Recursive subagents, forks that share prompt cache, background tasks, worktrees, plan mode with Explore/Plan agents, teams | Thread tree, CSV fan-out, `/fork` into worktree, agents dashboard, cloud tasks (`exec --cloud`) | Agent registry, A2A remote agents |
| Surfaces | CLI, VS Code, JetBrains, desktop, web, Agent SDK, remote control, scheduled cloud tasks, computer use (beta), Chrome | Full-screen TUI, voice, cloud, IDE | Closed-source Antigravity CLI from mid-2026 |

### 3.3 Open harnesses

| | Shape | Notable |
| --- | --- | --- |
| OpenCode | TS, ~5.2K prefix, 17 tools | LSP diagnostics fed back to the model; ~20 plugin hooks; per-model toolsets (Codex patch DSL for GPT); shadow-git checkpoints; no OS sandbox. Up to ~40x more tokens per solved task than Goose at equal pass rate, from idle turns and context growth |
| Pi | ~790-line core, 4 default tools | Session-tree JSONL; extension host with ~33 typed events; rejects MCP; no sandbox by design; second only to Freehand in its study |
| OpenHands | Event-sourced | Parallel tool batches behind resource locks; 5 stuck detectors; ensemble security analyzers; Docker or remote workspaces |
| Hermes | 69 tools | Lineage compaction (rotates to a child session); frozen, size-capped MEMORY.md and USER.md; hardline command floor that survives yolo; self-authoring skills with trust tiers |
| Goose | Lean | Lowest tokens per solved task in the scaffold study; stops rather than commit a wrong answer |
| Aider | Single agent | Per-model edit formats; tree-sitter repo map |
| Cursor CLI, Factory Droid, Amp | Commercial | Cloud VM background agents, 8-way parallelism (Cursor); enterprise droids and model breadth (Droid) |
| DeepSeek Harness | "Everything is a plugin" | Already the architectural model for ramharness seams (Research & Decisions §3) |

### 3.4 Self-improving harnesses (the current top of Terminal-Bench)

- **Agentic Harness Engineering (AHE)**, built on the NexAU framework: a meta-agent reads
  traces and evolves the harness. On Terminal-Bench 2 with GPT-5.4, pass@1 rose from 69.7% to
  77.0% over ten iterations, above hand-written Codex (71.9%). The gain came from tools,
  middleware and long-term memory, **not the prompt**. The top snapshot entry, NexAU-AHE with
  GPT-5.5 at 84.7%, is of this kind.
- **Meta-Harness** (Stanford, KRAFTON, MIT): an agent proposes new harness code from a
  filesystem of prior candidates, traces and scores. Its discovered harnesses beat hand-built
  ones on TerminalBench-2.

ramharness already has the ingredients: an append-only trace for every run, a Harness Lab with
adapters for three harnesses, and seams that make a harness variant a config, not a fork.

---

## 4. What the evidence says

1. **Cost spread is far larger than score spread.** Harness choice moved tokens per solved task
   about 40x while pass rate moved 0–8 pp (scaffold effect study). Another report: 5.7 pp for
   65x more input tokens. Cost per solved task and idle turns must be first-class metrics.
2. **Less preset is better for frontier models, more scaffold is better for weak ones**
   (Freehand). No one has located the crossover. That is an open research gap ramharness can
   measure directly, since it runs both NIM-class and frontier models, and local models
   through raminfer.
3. **Deferred loading is universal.** Tools, skills and MCP schemas stay out of the static
   prompt until discovered (Claude Code ToolSearch, Codex BM25 tool search).
4. **Skills overtook MCP** (9 of 11 vs 8 of 11 systems). Hooks: 9 of 11. Both are table stakes.
5. **No surveyed system uses vector RAG over code.** All use ripgrep, tree-sitter, globs and
   Markdown context files. ramharness's RAG v1 should be a tool the model may call, not
   something injected every turn, until the Lab shows it helps.
6. **Memory is the new frontier**, after compaction. Four governance models exist:
   agent-maintained, human-gated, model-direct-but-bounded, and pre-turn recall.
7. **Edit strategy matters**: exact unique-match first, then a fallback cascade, and per-model
   formats. ramharness's `edit` match ladder and `apply_patch` already fit this.
8. **Only Codex and Gemini CLI ship serious native sandboxes.** A sandbox that is on by default
   and does not cost a frontier model its freedom is still a real differentiator. This is
   ramharness's moat.

---

## 5. What "best harness" should mean for ramharness

Six claims, each measurable in the Harness Lab:

1. **Highest pass rate at equal model** for frontier models (minimal profile) and for weak or
   local models (scaffolded profile).
2. **Lowest cost per solved task**, reported for every run.
3. **Safe by default with no cost to freedom**: the sandbox is the boundary, so the model can
   be given Freehand-level freedom inside it. No other harness combines these two.
4. **Native on Windows, macOS and Linux**, Windows first.
5. **Fully reproducible**: every model-visible byte comes from the log, and every run can be
   replayed, forked and diffed.
6. **Self-improving**: the harness evolves from its own traces under a fixed evaluation.

### 5.1 Architecture: one core, profiles on top

```
                ┌──────────────────────────────────────────────┐
  profiles ───▶ │ minimal │ standard │ scaffolded │ evolved-N  │  (data only, schema-checked)
                └──────────────────────────────────────────────┘
  deferred  ──▶ skills · MCP · subagents · LSP · RAG · browser · web · memory · plan/todo
  seams         (discoverable by tool search; never in the static prefix unless the profile says so)
                ┌──────────────────────────────────────────────┐
  core      ──▶ │ ram-core actor · event log · context · meter │
                │ scheduler · policy · sandbox · checkpoints   │
                └──────────────────────────────────────────────┘
```

- **minimal** (Freehand-class): shell tool with a model-chosen timeout and detached jobs,
  a ~300-token prompt, a meter footer, and **model-editable context**. Fit to ramharness's
  "model-visible iff logged" rule: the model's transcript edits become logged
  `context.edited` events, so replay still holds. The sandbox stays on.
- **standard**: the minimal profile plus file tools (edit, apply_patch, read, grep), tool
  search over deferred seams, skills, hooks and automatic compaction.
- **scaffolded** (weak or local models): planning and todo tools, explicit workflow
  reminders, stuck and loop detection, verify-before-stop, per-model edit format,
  aggressive output truncation.
- **evolved-N**: profiles the self-improvement loop produces, promoted only after they beat
  the current one on the held-out suite.

The router picks a profile per model, from Lab results rather than vendor names.

### 5.2 raminfer as the local provider

raminfer already serves OpenAI (chat and Responses), Anthropic Messages and Ollama APIs on
`127.0.0.1:8080`. ramharness can treat it as a first-class local provider with the scaffolded
profile. Two joint opportunities to measure: a cache-stable prompt layout that maximizes
raminfer's prefix reuse, and harness-side token budgets sized to local decode speed.
raminfer is a separate project and currently being worked on in another session, so this
document proposes no change to it.

---

## 6. Feature matrix and proposal

Status: V verified, L library only, N not started, F available in the Codex fork, not yet
lifted out. Tier is the proposal.

| Capability | CC | Codex | Freehand | OpenCode | ramharness | Proposed tier |
| --- | --- | --- | --- | --- | --- | --- |
| Native Windows sandbox | no | yes | no | no | V (Win 11) | 0 |
| Durable replay, fork, rewind | partial | partial | undo | shadow git | V log, L rewind | 0 |
| Crash-safe resume | yes | yes | yes | yes | V | 0 |
| Multi-provider (OpenAI, Anthropic, Google, compatible, local) | Anthropic-first | yes | yes | yes | NIM only | **0** |
| Context engine in the loop | yes | yes | self-managed | yes | L | **0** |
| Model-editable context | no | no | yes | no | N | **0 (minimal profile)** |
| Meter footer and cost ledger | partial | /usage | yes | partial | L ledger | **0** |
| Parallel tool scheduler | yes | yes | no | yes | L | 0 |
| Policy, approvals, LLM classifier | yes | yes | no | partial | L | 0 |
| Checkpoints and rewind | yes | partial | undo | yes | L | 0 |
| Deferred tool search | yes | yes | n/a | no | N | **0** |
| Skills | yes | yes | no | yes | N (F) | **0** (was Tier 1) |
| Hooks | yes | yes | no | yes | N (F) | **0** (was Tier 1) |
| MCP client | yes | yes | no | yes | N (F) | **0** (was Tier 1) |
| Subagents, forks, background tasks | yes | yes | no | yes | N (F) | 1 |
| Worktrees | yes | yes | no | no | N | 1 |
| LSP diagnostics | plugin | no | no | yes | N | 1 |
| Memory (agent-maintained, bounded) | yes | yes | no | no | L chain | 1 |
| PTY, interactive terminal | yes | yes | detached jobs | yes | N | 1 |
| ACP server | yes | no | yes | yes | N | 1 |
| SDKs (TS, Python) | Agent SDK | yes | no | yes | stubs | 1 |
| Self-improving harness loop | no | no | no | no | Lab only | **1 (differentiator)** |
| Code review, security review workflows | yes | yes | no | no | N | 2 |
| Plugins and marketplace (signed) | yes | no | no | npm | N | 2 |
| Browser, computer use | beta | cloud | via bash | no | N | 2 |
| Scheduled and cloud tasks | yes | yes | no | no | N | 2 |
| TUI | yes | yes | yes | yes | deferred | **1 (proposed: earlier than Phase 9)** |
| Web, desktop, IDE | yes | yes | yes | yes | deferred | 2 |
| Voice | no | yes | no | no | N | 3 |

---

## 7. Proposed roadmap

Each step is a checkpoint with Lab evidence, under the existing Rules.md protocol.

**R2 — Converge (blocks everything).** Make the `ram-core` actor the only loop: drive
`ram-tools::scheduler`, `ram-policy`, `ram-checkpoint` and `ram-context` from it. Keep
`ramharness exec` as a compatibility alias onto the same actor. Exit: the Phase 2 Lab suite
passes on `ramharness run`, not the legacy path.

**H1 — Providers and meter.** OpenAI (Responses and Chat), Anthropic Messages, Google, generic
OpenAI-compatible, and raminfer and Ollama as local. Cost ledger per turn and per run.
Meter footer. Exit: same 20 Lab tasks run on at least 3 providers, with cost per solved task.

**H2 — Profiles.** `minimal`, `standard` and `scaffolded` as data, plus model-editable
context as logged events. Exit: a Lab report on at least two frontier and two weak or local
models that locates the crossover for this harness. This is publishable on its own.

**H3 — Ecosystem as deferred seams.** Tool search, skills (Claude Code and Codex compatible
SKILL.md discovery), hooks (Claude Code compatible event vocabulary), MCP client
(stdio and streamable HTTP, OAuth). Lift from the fork where possible. Every MCP server and
hook runs inside the sandbox policy, which Claude Code does not do.

**H4 — Orchestration.** Subagents with filtered history forks, depth and concurrency caps,
background tasks, worktrees, cancellation through the existing tree, and budget governor.

**H5 — Lab to self-improvement.** Scale the Harness Lab to Terminal-Bench 2 and SWE-bench
Verified harness adapters. Add an AHE-style evolve loop that proposes profile and middleware
changes from traces, with a held-out suite and a promotion rule.

**H6 — Surfaces.** TUI first, then ACP (which gives editor integration with little UI work),
then SDK packages. Web and desktop later.

**Parallel track — security and platform.** Finish C3.7 and C3.8, Windows 10 and
non-Windows verification, external review before any "zero escapes" claim.

---

## 8. Decisions needed from the owner

1. **Reorder the GA Cut Ladder.** Move MCP, skills, hooks and tool search from Tier 1 into
   GA, and pull providers (H1) and profiles (H2) ahead of C3.7 and C3.8. Rules require a
   written scope trade for this; this document is the proposal.
2. **Lift the UI ban for a TUI.** AGENTS.md says no UI until engine GA. Every competitor
   ships one, and a harness without one is hard to adopt. Option: allow a thin TUI or ACP
   after R2.
3. **Freehand's minimal profile with the sandbox on.** Confirm that the minimal profile keeps
   the sandbox and approvals that apply outside the workspace.
4. **Benchmark budget.** Frontier-model runs (NEEDS-OWNER item 2) are required to claim
   "best" against Freehand, Claude Code and Codex.
5. **raminfer integration.** Confirm raminfer as the default local provider, coordinated
   with whoever works on raminfer.

Owner decision, 16 December 2026: all five approved. Recorded in
docs/remediation/NEEDS-OWNER.md and Phases.md §3.1a.

---

## 9. Owner vision (16 December 2026)

Two layers, judged separately:

1. **Core harness**: best in performance and quality on local and cloud models. Takes the
   best ideas from the industry (Freehand's "decide the least", self-evolving harness loops)
   only after they win in ramharness's own tests.
2. **Feature layer**: what makes it useful every day for power users and normal users. Parity
   with Claude Code and Claude Cowork is the floor: context management with several
   techniques, skills management, MCP management, and the rest of the catalog in §10.

Rules that apply to both: local and cloud models with manual and automatic routing; raminfer
is the default local engine; every approach is tested on a local and a cloud model; nothing
is claimed without verification; storage on the device stays lean.

---

## 10. Feature layer catalog (parity target)

Claude Code items below are taken from the running Claude Code product this document was
written in (December 2026); Cowork items come from third-party guides and are unverified.

| Group | Features |
| --- | --- |
| Sessions | resume, continue, fork, rename, list, export; rewind code and conversation to any checkpoint; remote control from another device; cloud sessions |
| Context | AGENTS.md / CLAUDE.md hierarchy with imports; agent-maintained memory files with an index; auto compaction and `/compact` with instructions; `/clear`; a context usage view; tool-output clearing; deferred tool loading by search; prompt caching; `@file` mentions; pasted images; large-window models |
| Context techniques (ramharness adds) | model-editable context (Freehand); constraint ledger; lineage compaction (Hermes); subagent context isolation; RAG as an optional tool; raminfer slot snapshots for forks |
| Modes | permission modes (ask, accept edits, plan, auto with classifier, bypass); plan mode; effort levels; fast mode; model switch mid-session; output styles |
| Tools | read, write, edit, multi-edit, apply_patch, glob, grep, bash, PowerShell, cmd, background tasks and output monitoring, web fetch, web search, notebook edit, todo/task list, ask-user question, LSP diagnostics, subagent, skill, worktree enter/exit, scheduled tasks, notifications |
| Skills | user, project and plugin scopes; SKILL.md with metadata loaded eagerly and bodies on demand; auto-invocation by description; slash invocation; install, list, enable, disable, update; Claude Code and Codex skill folder compatibility |
| MCP | stdio, streamable HTTP and SSE; OAuth; user, project and local scopes; resources, prompts, sampling; a management command (list, add, remove, auth, enable, disable, status); deferred schemas; every server inside the sandbox policy |
| Hooks | pre/post tool, prompt submit, session start/end, stop, subagent stop, pre-compact, notification; command and HTTP hooks; Claude Code event vocabulary |
| Plugins | bundles of skills, commands, agents, hooks and MCP servers; marketplaces; signing |
| Agents | built-in Explore and Plan agents; custom agents from Markdown; parallel and background agents; forks that share the prompt cache; teams with messaging; worktree isolation; depth and budget caps |
| Review and git | code review and security review commands with REVIEW.md rules; commit and PR creation; GitHub integration |
| Cowork-style work | work in an approved local folder; create and edit documents, spreadsheets, decks and PDFs; browser use; computer use; projects with their own files, instructions and memory; scheduled and recurring tasks; connectors |
| Surfaces | TUI; headless mode with JSON streaming; SDKs; ACP and IDE integration; web and desktop later; voice input (raminfer speech to text) |
| Governance and cost | settings layers (user, project, local, managed); allow/ask/deny rules; sandbox; managed policy; cost and usage views; status line; keybindings and themes |

---

## 11. Routing

- **Manual**: a model per session, per profile, per subagent, and a switch command mid-session.
- **Rules**: local-only (privacy) mode; task kind; context size versus the model's window;
  cost caps; offline fallback to raminfer.
- **Signals**: raminfer load, free slots and tokens/s (from `/v1/models` and timings now,
  `/metrics` when it ships); cloud provider health and rate limits; token logprobs.
- **Cascade**: try local first for tasks the router predicts it can solve, then escalate to
  cloud on a failed check (tests fail, verifier rejects, stuck detector fires), with the
  context carried over.
- **Learned router**: trained on Harness Lab traces (task features to which model and profile
  solved it at the lowest cost), promoted only when it beats the rules on a held-out suite.

---

## 12. Test protocol (applies to every approach)

1. A fixed task suite in the Harness Lab, run on at least one local model (raminfer,
   Qwen3.5-4B now; 9B and 35B-A3B as stronger tiers) and one cloud model.
2. Each arm runs at least 3 rounds. Report pass rate, cost per solved task, tokens per solved
   task, idle (no-action) turns, wall time and the failure category, with trace bundles.
3. An approach is adopted for a profile only if it does not lower pass rate on either model
   class, or it is gated to the class where it wins.
4. Comparisons against Claude Code, Codex, OpenCode, Pi and Freehand run on the same tasks and
   models through the existing Lab adapters.

---

## 13. Sources

- Freehand paper: https://huggingface.co/papers/2612.02442 and https://arxiv.org/html/2612.02442
- Freehand code: https://github.com/microsoft/FreeHand
- Coverage: https://thenewstack.io/microsoft-freehand-agent-harness/ ,
  https://www.developer-tech.com/news/microsoft-freehand-ai-agent-harness/
- Harness Engineering, source study of eleven systems: https://arxiv.org/abs/2609.00006
- The Scaffold Effect in Coding Agents: https://arxiv.org/abs/2607.22585
- Leaderboard audit (Terminal-Bench, SWE-bench): https://arxiv.org/html/2612.00693
- Agentic Harness Engineering: https://arxiv.org/html/2604.25850v2 ,
  https://github.com/china-qijizhifeng/agentic-harness-engineering
- Meta-Harness: https://arxiv.org/abs/2603.28052
- Harness benchmarks summary: https://keyholesoftware.com/ai-harness-benchmarks-task-success-cost-speed-and-reliability-by-agent-harness/
- Claude Code changelog: https://code.claude.com/docs/en/changelog
- Codex changelog: https://learn.chatgpt.com/docs/changelog
- OpenCode: https://opencode.ai/changelog
- Harness comparisons: https://upstash.com/kb/opencode-vs-pi-vs-gemini-cli-vs-crewai-vs-goose-9-agent-harnesses-compared ,
  https://techstackups.com/comparisons/coding-agent-harness-comparison-2026/

Caveats: Freehand, AHE and Meta-Harness numbers come from the authors' own setups. Several
figures above were read from summaries of long papers, not verbatim. Third-party changelog
summaries for Claude Code and Codex differ on version numbers. Re-verify a figure before it
goes into a public claim.
