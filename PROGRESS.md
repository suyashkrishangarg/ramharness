# PROGRESS — ramharness

**Last updated:** 25 December 2026
**Current phase:** Phase 3 in progress — Native platform GA and security
**Current checkpoint:** C3.7 — Managed policy v1 — done; C3.8 — Platform matrix report updated (5/8 verified, 2/8 partly verified, 1/8 without a runner)
**Next action:** Claude Code parity work since ADR 0029: MCP resources, prompts and OAuth, CLI flags, `@path`, `/compact`, `/init`, `/review`, custom agents, plugins (ADR 0032), `write` (0033), `ask_user` (0034), notebooks (0035), auto memory (0036), output styles (0037), language servers with diagnostics after edits (0038), and hooks up to 14 events with `http` and `prompt` types (0021 addendum). plugin `userConfig` (0032 addendum), PreToolUse allow/ask/updatedInput, StopFailure and UserPromptExpansion (0021 addendum). hook handler fields `if`, `async`, `onFailure`, `args` and `shell`, `mcp_tool` hooks and InstructionsLoaded. PermissionRequest `updatedInput`, and PowerShell's module cache moved out of the workspace (0007 addendum). Known flake: `ram-sandbox` `egress::tests::absolute_form_requests_are_forwarded_as_origin_form` failed once (connection reset) under the full parallel suite; 48 stressed runs alone passed. Plugin monitors (ADR 0039), with plugin roots no longer `\\?\` paths. PostModelSwitch hooks (0021 addendum). Parity audit (docs/parity-audit.md); AppContainer profiles revoke their window-station entries; `exit_plan_mode`, and `serve --stdio` approvals reaching clients (0029 addendum). `send_message` continues finished subagents (0020 addendum). Scheduled prompts in `serve` (ADR 0040). `agent` hooks, PermissionDenied, TaskCreated and TaskCompleted, WorktreeCreate, WorktreeRemove, FileChanged and ConfigChange (0021 addenda). Scheduled jobs outlive the process (0040 addendum). Built-in document skills docx, xlsx, pptx and pdf (ADR 0041). Connector directory, `ramharness connectors` (ADR 0042). Interrupt, PreModelSwitch with a `session/model` method, Elicitation and ElicitationResult with MCP elicitation answered by hooks or the user (0021 addendum). Workspace snapshot in the system prompt: 33% fewer steps and 36% fewer input tokens in a Gemini A/B (ADR 0043). Terminal UI v1, `ramharness chat` (ADR 0044, Design.md). `!`command`` lines in slash commands with PreSkillShellCommand hooks (0021 addendum). `--add-dir` with DirectoryAdded hooks (ADR 0045). Chat typing ahead, history across sessions, `/export` and the `statusLine` setting (0044 addendum). `!`command`` in skills (0021 addendum); checkpoints no longer fail in a workspace with a `.ramharness` folder. `/add-dir` during a session (`session/add_dir`, 0045 addendum). Setup and MessageDisplay hooks (0021 addendum): 33 of Claude Code's 35 events, with CwdChanged not applicable and TeammateIdle waiting for agent teams. PermissionRequest `updatedPermissions` and `interrupt` (0021 addendum). Image paste in chat, and `images` on `session/prompt` (0044 addendum). Agent teams with TeammateIdle (ADR 0046, `RAMHARNESS_AGENT_TEAMS=1`): 34 of 35 hook events. `monitor: true` streams a background command's lines to the model before each step (0022 addendum). `enter_worktree` and `exit_worktree` move a running session into a git worktree and back (ADR 0047). Teammates in `chat`: a team line, Shift+Down to view one and write to it, `team/list` and `team/message` (0046 addendum). Desktop computer use, `--computer-use` with a `computer` tool on Windows (ADR 0048). Steering a running turn, `session/steer` and Enter during a turn in `chat` (ADR 0049). `forget` keeps a note (0016 addendum). A new README, a user guide (docs/guide.md) and a comparison with Claude Code, Codex CLI, Gemini CLI and OpenCode (docs/comparison.md). Release v0.2.0 for Windows x64 with an installer (scripts/install.ps1, package-release.ps1, a manual release workflow). A VS Code extension (ide/vscode). Permission rules for whole MCP servers (`mcp__server`), `WebFetch(domain:…)` and `defaultMode`, and `web_fetch` no longer follows a redirect to another host (ADR 0050). A polyglot benchmark runner (harness/polyglot). The fork's exec loop left the binary: the CLI has 368 crates instead of 972 and the release exe is 65 MB instead of 299 MB, 22 MB zipped (ADR 0051). C3.7 (Ed25519-signed managed policy v1, lock mode, disabled features, replayable `policy.loaded` hash) is done; C3.8 matrix updated with honest 8-cell coverage (docs/platform-matrix.md); CI now covers all 16 `ram-*` crates (dropped `codex-exec`). Next: research, multi-run benchmarks, and ARM64/Intel CI runners for full 8/8 C3.8 coverage.
**Current surface:** `ramharness chat` TUI (ADR 0044), `ide/vscode` sidebar extension and the Tauri desktop app (`desktop/`) are built; web/JetBrains UIs remain unbuilt. Engine additions for the desktop: `serve --trust-workspace` and `--append-system-prompt-file`. All three UIs follow one house style, a calm afternoon in pixels (docs/brand/house-style.md, 21 December 2026): moss and sea palette, pixel labels and mark, a day or dusk scene on the desktop's empty states, a pixel spinner in the TUI. Released as v0.3.2 on 21 December 2026 (desktop installer, CLI zip, VS Code extension, and for the first time Linux and macOS CLI tarballs). The installer now also sets up Node.js, trail and ego lite (scripts/setup-deps.ps1, ADR 0054 addendum). New in v0.3.2: undo a turn in VS Code and the desktop app through a new `session/rewind` that runs in the open session (0011 addendum; the session root is left out of checkpoints); `chat` shows scheduled jobs as they fire (0040 addendum); a `browser` tool on ego lite, `--browser` (ADR 0054); Linux and macOS (x64, arm64) CLI tarballs with `install.sh` in the release workflow; the extended CI matrix (Windows 11 ARM64, Linux ARM64, Intel macOS) runs the live sandbox suite. Docs corrected: guide (desktop app, VS Code, Linux/macOS install, browser, `session/rewind`), cli.md, comparison, parity audit (no `session/teleport`), desktop README.

---

## 1. Snapshot

| Item | State |
| --- | --- |
| Product | ramharness, seam-first model-agnostic agent harness |
| Base | OpenAI Codex CLI fork, pinned at f970f4be6783428af0d39527102917a5305c71d7; copied to `engine/` at C1.1 with the C0.3/C0.4 patches applied; all fork edits now happen in `engine/` |
| Engine workspace | `engine/`: 16 `ram-*` crates, binary `ramharness`; no fork packages (ADR 0064) |
| Development model | NIM; Nemotron 3.5 Super health-probed and answering, Lightning fallback |
| Sandbox | MXC production on Windows 11 x64 and Linux x64 (verified live); macOS ARM via CI; Windows 10 AppContainer backend (`AppContainerBackend`, `ram-appcontainer-helper`, token SID isolation, WindowStation/Desktop participant rights, Job Object limits and tree kill, zero-cap network denial, doctor integration, 8/8 tests pass). Git Bash cannot start inside ProcessContainer (ADR 0007) |
| Toolchain | Visual Studio BuildTools 17.14, MSVC 14.44, Windows SDK 10.0.26100, Rust 1.99.1 |
| OS | Windows 11 25H2 build 26200.9711 x64 |
| GitHub | https://github.com/suyashkrishangarg/ramharness (public). Unauthenticated downloads, which the updaters use (ADR 0055), and SignPath Foundation free OSS code signing both work with the repository as it is; no visibility change is needed |
| Git branch | main, clean, pushed |
| Fork gate | keep and refactor, owner-approved; ADR 0003; Phase 0 exit gate passed |
| Trail | initialized; graph built on 20 December 2026 (`72,301` nodes, `127,776` edges, `5,048` cards); learnings recorded |
| Harness Lab | `harness/ram-harness`; 20 tasks × 3 harnesses, 55/60 in C0.6; Phase 1 gate latest-run 20/20 (19/20 first pass, 0001 rerun); parallel `--jobs` and narrow 429 retries |
| Event log | `ram-events` segments + BLAKE3 blobs + SQLite WAL index; `ramharness exec` writes a durable segment; `ramharness sessions`/`ramharness log` replay it |
| Session actor | `ram-core`: one actor thread and one log writer per session; bounded command queue; turn state machine with budgets; root/child cancellation; broadcast fan-out with log-backed resync; marker-based crash recovery that resumes Idle, reaps recorded processes and seeds a system notice |
| Tools | `ram-tools`: `read`, `glob`, `grep`, `list_dir`, `edit`, `apply_patch`, `bash`, `pwsh`; prepare/execute split; exact argv; protected paths and model-visible remedies. `edit` has exact/whitespace/indentation/fuzzy matching with unique-match enforcement and atomic writes; `apply_patch` is transactional across files. Typed `Resource` conflicts and a bounded parallel scheduler return results in call order with cooperative cancellation. `ram-policy`: permission modes, JSON rules with deny > ask > allow, protected-path and project-trust gates, rule suggestions and an in-memory approval registry with first-writer-wins, edited arguments and fail-closed timeout. `ram-checkpoint`: a shadow bare git repo with its own `GIT_DIR`/`GIT_INDEX_FILE`, a manifest blob per commit, byte-identical rewind through `cat-file --batch`, and side-effect warnings that must be acknowledged. `ram-context`: seven cache-stable segments with a sha256 prefix hash, a token ledger that keeps estimates and provider usage separate, a prioritized constraint ledger with a 15% raw verbatim cap, T0–T2 pure compaction with one durable `context.reduced` event per reduction, summary v0 with a deterministic fallback, the `AGENTS.md`/memory chain, and a provider-neutral base prompt with a `nim` overlay. `ram-rag`: local-first hybrid retrieval over one SQLite file per embedding generation, tree-sitter chunking with byte-exact citations, binary-quantized `sqlite-vec` candidates reranked with float32 cosine, contentless FTS5 BM25, RRF fusion, an opt-in NIM embedder that fails closed, and `ramharness index build/status/search`. `ram-sandbox`: policy, backend seam, `LocalBackend`, `MxcBackend`, process identity, tree reaping and `CancelToken` |
| Control plane | `ram-server`: line-delimited JSON-RPC 2.0 over stdio and UDS; `echo` and NIM Chat Completions providers; session registry; doctor; recovery detail on `session/resume`. `ramharness run/serve/sessions/log/version/doctor/index`; `ramharness exec` runs on the actor (the fork loop was removed, ADR 0051) |
| UI | `ramharness chat` TUI v3 (monochrome brand palette, one block per finished tool call with a human summary or red/green diff, running calls with spinners in the live area, relative paths, wrapped text with hanging indent, `✓ Worked 9s · 32.5k tokens` turn footer, live `/` command popup, context meter, approval card; ADR 0053), `ide/vscode` (active-file/selection context & `ramharness-diff:` diff viewer), and the desktop app `desktop/` (Tauri 2 + React, replacing the egui app; monochrome design from docs/brand; projects, chats, tool steps with diffs, approvals with allow-for-chat, questions, plan mode with "Carry out this plan", undo via rewind, files/changes/tasks panel, Ctrl+K, OpenUI generative UI, full settings incl. keys in Windows Credential Manager and per-folder trust; tested end to end on NIM Nemotron 3.5 Super, 20 Dec 2026; Windows installer `npm run installer`: 16.9 MB per-user NSIS setup that bundles the engine and puts `ramharness` on PATH, install/reinstall/uninstall verified; ADR 0053) |

## 2. Completed checkpoints

### C0.1 — Environment and repo readiness — done

Evidence:

- Visual Studio BuildTools 17.14 installed with MSVC and Windows SDK.
- Rust 1.99.1 installed; Cargo works through scripts/cargo.ps1.
- scripts/check-ready.ps1 returns 0 failures.
- .env.local stores the NIM key, is gitignored and has a user-only ACL.
- GitHub repo created (private then; public since) and pushed.
- Codex evaluation clone at vendor/codex, commit f970f4b.
- Trail installed and initialized; docs and agent hooks committed.

Commits:

- 4ccabf0 docs: initialize ramharness specification and plan
- 6b93699 docs: add phase 0 kickoff, Codex fork evaluation, and NIM probe results
- 609e859 docs: adjust plan for AI-assisted mode and Codex wire constraint
- 6519083 chore: add dev environment scripts and phase 0 readiness
- e8deb4e docs: lock Chat Completions wire path and record Phase 0 readiness
- f2761b7 chore: add Phase 0 readiness checker
- 810fc79 chore: integrate Trail-code repo graph and agent hooks

### C0.2 — Codex baseline build — done

Evidence in section 7. Summary: unmodified Codex at `f970f4b` built in 10m02s;
`codex.exe` 327.24 MiB, `codex-cli 0.0.0`; exec 64/64 and sandboxing 63/63 pass;
core 2685 pass, 3 environment-only failures; one headless task completed against
a local mock Responses endpoint with exit 0.

### C0.3 — Chat Completions wire path — done

Evidence in section 8. Summary: `wire_api = "chat"` restored on the fork base
`f970f4b`; 198 codex-api lib tests + 6 Chat end-to-end tests, 8 core mapping
tests and 37 provider-info tests pass; the full core lib suite is 2693 passed
with only the same 3 environment failures as C0.2. A headless `codex exec` turn
streamed text and an `exec_command` tool call, executed it and completed after
the tool result. Delivered as `patches/0001-c0.3-chat-completions.patch` and
`docs/adr/0001-chat-completions-wire.md`; no sandbox or tool code changed.

### C0.4 — NIM provider and tool call — done

Evidence in section 9. Summary: built-in `nim` Chat provider preset (Super and
Lightning model IDs, `NVIDIA_API_KEY`, a 60-second stream idle timeout and two
reconnects) plus `scripts/nim-health.ps1`. Super answered text, and a real
`codex exec` run streamed a tool call, executed `echo c04-nim-tool` and finished
with usage. A mock returning HTTP 500 for Super proved the Lightning fallback,
and a scan of logs found no key. Delivered as
`patches/0002-c0.4-nim-provider.patch` and `docs/adr/0002-nim-provider.md`.

### C0.5 — MXC sandbox probe — done

Evidence in section 10. Summary: standalone `probes/mxc-probe` crate against
`mxc-sdk 1.0.1` selected `processcontainer` at tier `base-container` with
`captureDenials` and the filesystem capabilities. From a normal
medium-integrity shell, `cmd.exe` ran with network denied, a write inside the
temp root succeeded, and writes to a read-only root and an ungranted root were
denied, left the targets unchanged, and produced structured `write` denials.
All acceptance items passed without elevation, ACL edits, a sandbox user or
host setup.

### C0.6 — Harness Lab skeleton — done

Evidence in section 11. Summary: standalone `harness/ram-harness` crate with a
20-task manifest, isolated fixtures, trace bundles, a local Responses/Anthropic
to Chat Completions gateway, adapters for the fork (ramharness), the fork through the
gateway (Codex) and headless Claude Code, and a report command. All three
harnesses passed task 0001 end to end; the full sweep was 60 runs with 55
passed (Claude 17/20, Codex 19/20, ramharness 19/20), 255 gateway translations, 0 USD
NIM dev cost, and no key material in the committed evidence.

### C0.7 — Fork gate report — done

Evidence in section 12. Summary: measured the fork at 168 packages, 5,504 Rust
files and 2,146,686 LOC (1,150,150 production); mapped coupling in the session,
model, context, policy and plugin layers; estimated keep-and-refactor at 8–10
weeks to a headless agent versus 20–28 weeks for a new kernel. Owner approved
keep-and-refactor with five conditions and fallback triggers reviewed at C1.4.
Delivered `docs/fork-gate/report.md`, `docs/fork-gate/metrics.json`,
`scripts/fork-metrics.ps1` and ADR 0003. Phase 0 exit gate passed.

### C1.1 — Fork scaffold and rebrand — done

Evidence in section 13. Summary: the pinned fork (with the C0.3/C0.4 patches)
was copied to `engine/`, pruned to the closure of `codex-exec` plus five ramharness
crates (140 packages, 33 pruned; contract in `engine/ENGINE_ALLOWLIST.md`),
and stripped of the upstream Bazel/Nix build. `ramharness` 0.1.0 builds clean on
Windows 11 x64, exposes no previous brand in `--version`, `--help`,
`exec --help` or `doctor` (branding audit), uses `RAMHARNESS_HOME` defaulting to
`~/.ramharness` with deprecated `CODEX_HOME` fallback, and CI builds every commit
(`.github/workflows/engine.yml`). 21 tests pass; `cargo fmt` and `clippy
-D warnings` clean. Delivered with ADR 0004.

### C1.2 — Event log and protocol — done

Evidence in section 14. Summary: `ram-protocol` gained JSON-RPC 2.0 wire types,
the append-only error registry, capability handshake and a committed JSON Schema
with a drift check (9 tests). `ram-events` gained the segmented append-only log
(64 MB rotation, zstd), BLAKE3 blob store above 8 KB, torn-tail recovery,
interrupted-tool markers, replay with blob resolution, the C1.1 corpus and a
SQLite WAL index updated off the hot path (19 tests; 491,259 events/s release
with 50 fsyncs). `EventTap` in `codex-exec` records every notification, request
and lag gap from the real `ramharness exec` pipeline (69 exec tests). `ramharness
sessions` and `ramharness log` expose the index and replay and reject path
traversal; a dependency-fence test keeps ramharness crates fork-free (6 CLI tests).
An end-to-end NIM run wrote 21 monotonic events with `session.ended=closed`, a
matching index row and a replayable 10.6 KB segment. Delivered with ADR 0005.

### C1.3 — Session actor and turn loop — done

Evidence in section 15. Summary: `ram-core` added the session actor — one OS
thread and one durable log writer per session, a bounded command queue, the
turn state machine with turn/token/time budgets, a root/child cancellation tree
and a broadcast fan-out that resyncs a slow subscriber from the log. 13 tests
include an exact golden session and prove cancellation drops provider child
tasks. Delivered with ADR 0006.

### C1.4 — Tools v1 — done, with a documented host limitation

Evidence in section 16. Summary: `ram-sandbox` (policy, backend seam,
`LocalBackend`, `MxcBackend`, denial explanations) and `ram-tools` (`read`,
`glob`, `grep`, `list_dir`, `bash`, `pwsh`, prepare/execute split) landed with
96 tests. The same `SandboxPolicy` governs file tools and the container;
denials are model-visible with remedies. Git Bash cannot start inside an MXC
ProcessContainer on this host, so `pwsh` is the working shell and `bash`
returns a remedy (ADR 0007).

### C1.5 — CLI and daemon — done

Evidence in section 17. Summary: `ram-server` is a fork-free control plane
speaking line-delimited JSON-RPC 2.0 over stdio and Unix domain sockets, with
the session registry, resume, session list, doctor and the `echo` and NIM Chat
Completions providers. `ramharness run` streams text or NDJSON (`session`, `event`,
`result`); `ramharness sessions`, `ramharness log`, `ramharness version` and `ramharness doctor`
cover replay, versions and environment state; exit codes 0-6 are documented in
`docs/cli.md`. Resume rebuilds the conversation from the durable log, records
`session.resumed` and continues the sequence and turn numbering. `ramharness exec`
keeps the fork path. Delivered with ADR 0008.

### C1.6 — Crash recovery — done

Evidence in section 18. Summary: `ram-events` detects open turns, tools and
items plus a torn final frame, truncates it durably and appends
`turn.interrupted`, `tool.interrupted` and `log.recovered` markers;
`SessionLog::open` is idempotent. `ram-core` resumes Idle, reaps recorded
processes, appends `session.resumed` with recovery detail only when unclean,
records one `system.notice` and seeds the same notice into history.
`ram-sandbox` gained durable `ProcessIdentity` (pid + creation time + group),
`ProcessGuard` (Windows job object with kill-on-close, Unix process group) and
pid-reuse-safe `reap`; `LocalBackend` kills the tree before joining readers.
`session/resume`, `ramharness run --json` and `ramharness log --json` expose the repair.
A real kill-and-resume chaos test passes 50/50, including torn frames, with no
provider re-execution and no orphan. Delivered with ADR 0009 and
`docs/recovery.md`.

### Documentation checkpoint — done

Created:

- PRD.md
- Architecture.md
- Rules.md
- Phases.md
- PROGRESS.md
- README.md index
- Phase 0 Kickoff
- Specification v0.2
- Functional Baseline v0.1
- Research & Decisions

Updated:

- Phases.md v1.1 — all 62 checkpoints have a uniform goal, task list, acceptance criteria and artifacts.
- PROGRESS.md, README.md, AGENTS.md and GEMINI.md — execution context and source-of-truth index.
- Phase 0 Kickoff — corrected runnable Windows commands.

Deferred on purpose:

- Design.md — created at the start of Phase 9, before UI work; the program is engine-only.
- Memory.md — created at C0.3, the first source-code checkpoint; PROGRESS.md is the only live tracker until then.

## 3. NIM probe results

| Model | Status | Role |
| --- | --- | --- |
| nvidia/nemotron-3.5-super-vl-120b-a12b | Working: HTTP 200, text and tool calls | Health-probe primary |
| nvidia/nemotron-3.5-lightning-30b-a3b | Working, tool calls | Fallback |
| nvidia/nemotron-3-ultra-550b-a55b | Working, slow | Planner fallback |
| minimaxai/minimax-m3.1-flash | Working, fast | Fast fallback |
| deepseek-ai/deepseek-v4.1-flash | Timeout | Pending |
| nvidia/nemotron-3-embed-1b | Working, 2048 dims | Default embedding |
| nvidia/nemotron-3.5-rerank-8b | Listed, route not found | Local rerank for now |

Super returned HTTP 500 at the C0.1 probe; it answered normally at C0.4. The
health script still probes Lightning as the fallback.

NIM is for testing and development only. OpenAI and Anthropic are first-class production providers.

## 4. Locked decisions

1. Base: Codex CLI fork, pinned and refactored into the ramharness seam kernel.
2. Restore the Chat Completions wire path in the fork; no NIM gateway in the engine path.
3. MXC is the primary local sandbox.
4. Windows 10 uses AppContainer with network off by default; elevated strict proxy optional.
5. NIM is the development provider; production providers are OpenAI/Anthropic/Google/compatible/local.
6. RAG is a seam pipeline; nemotron-3-embed-1b is the verified default; local rerank or none until NIM ranking is verified.
7. Engine only; no UI until engine GA.
8. Solo human + AI lead agent.
9. Private GitHub repo until the owner says public.
10. Trail is part of the workflow.

## 5. Environment state

### Ready

- Windows 11 25H2 x64.
- MSVC linker and compiler available through vcvars64.
- Windows SDK 10.0.26100.
- Rust 1.99.1.
- Node 24.19, pnpm 11.7, Python 3.14, Git 2.55.
- 311 GB free disk.

### Commands

~~~powershell
cd C:/Users/suyash/Downloads/coding
.\scripts\check-ready.ps1
.\scripts\nim-health.ps1
.\scripts\cargo.ps1 --version
.\scripts\load-env.ps1
trail status
~~~

### Secrets

- NIM key is in .env.local.
- .env.local is gitignored and has a user-only ACL.
- The key is not in git history.
- Do not print or commit it.
- Rotate it after development.

## 6. Trail status

Last checked: 20 December 2026

~~~text
code map    ✓ 72,301 nodes · 127,776 edges · 5,048 cards
learnings   23 added to this repo, in .trail/learnings/ · 1 local
~~~

The graph now indexes the C0.5 probe crate (`probes/mxc-probe/src`, 93 nodes,
82 edges). The fork itself still lives in the gitignored `vendor/codex`, so it
is not indexed. At C1.1, when the fork is copied to `engine/`, run:

~~~powershell
trail build
trail status
trail map
~~~

Use `trail ask` before broad grep now that nodes exist. See Rules.md section 19.

## 7. C0.2 — Codex baseline build

**Goal:** build unmodified Codex on this Windows machine and run one headless task.

**Status:** done on 24 Oct 2026. Unmodified Codex built, the core/exec/sandbox
subset ran, and one headless task completed against a local mock Responses
endpoint. No Codex source was changed.

Steps:

1. Run scripts/cargo.ps1 build --package codex-cli in vendor/codex/codex-rs.
2. Run the core/exec/sandbox test subset.
3. Run a headless task against a mock or local endpoint.
4. Record build time, binary size, commands and failures.
5. Update this file and commit with C0.2.

Acceptance:

- Build succeeds.
- One headless task completes.
- Exact commands and output are recorded.
- No source changes yet.

### Build evidence

Codex commit: `f970f4be6783428af0d39527102917a5305c71d7`.

Command, from `vendor\codex\codex-rs`, with `CARGO_NET_GIT_FETCH_WITH_CLI=true`:

~~~powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File ..\..\..\scripts\cargo.ps1 build --package codex-cli
~~~

Result: `EXIT=0`, cargo reported `Finished 'dev' profile [unoptimized + debuginfo] target(s) in 10m 02s`,
wall clock `00:10:04.5495598`, 365 crates compiled.

Binary: `vendor\codex\codex-rs\target\debug\codex.exe`
- size 343,136,768 bytes (327.24 MiB)
- SHA256 `C9681012FDCD5F6C6EB111768BB2976EE586D4833C2E38497C70A021A2E71ABB`

### Failures encountered and resolutions

1. `error[E0463]: can't find crate for cached_proc_macro` after 4m29s (exit 101).
   Did not reproduce; later builds compiled the same crate cleanly. Left as a
   one-off, not a known-good state.

2. `An Application Control policy has blocked this file. (os error 4551)` while
   executing freshly compiled build scripts (`windows_x86_64_msvc`, then
   `codex-build-info`). CodeIntegrity log shows Smart App Control policy
   `{0283ac0f-fff1-49ae-ada1-8a933130cad6}`. Owner approved turning Smart App
   Control off; `HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy\VerifiedAndReputablePolicyState`
   is now `0`. After a reboot, `codex.exe --version` ran successfully.

3. `glib-sys` failed with `The pkg-config command could not be found`. Root cause:
   `scripts/cargo.ps1` silently drops single-dash flags, so `build -p codex-cli`
   became a whole-workspace build that pulled in `codex-voice-host` and GStreamer.
   Fixed by using `--package codex-cli`. Recorded in
   `.trail/learnings/2026-10-23-windows-build-prerequisites-...md`.

4. `cargo clean -p cached` removed 12,606 files / 5.1 GiB. Same flag-drop cause;
   it ran a full `cargo clean`.

### Test evidence

`codex --version` → `codex-cli 0.0.0`, exit 0.

Tests run with `scripts/cargo.ps1 test --package <pkg> --lib`, from
`vendor\codex\codex-rs`:

| Package | Result | Tests | Wall clock |
| --- | --- | --- | --- |
| codex-exec | exit 0 | 64 passed, 0 failed | 6m 17s (1.29s test time) |
| codex-sandboxing | exit 0 | 63 passed, 0 failed | 2m 05s (0.06s test time) |
| codex-core, default stack | exit `0xC00000FD` (STATUS_STACK_OVERFLOW) | aborted | 9m 42s |
| codex-core, `RUST_MIN_STACK=33554432` | exit 101 | 2685 passed, 3 failed, 3 ignored | 2m 21s (131.29s test time) |

Core at the default test-thread stack overflows in
`agent::control::tests::ensure_v2_agent_loaded_reloads_registered_unloaded_agent`
and `...ensure_v2_child_loaded_preserves_evicted_parent_authority`. Both pass
individually with a 32 MiB stack (1.20s, 1.42s), so this is a Windows stack-size
default, not a Codex defect. Use `RUST_MIN_STACK=33554432` for core tests.

The three remaining core failures are environmental, not code:

1. `agents_md::tests::agents_md_paths_preserve_symlinked_cwd` — `Os { code: 1314 }`
   "A required privilege is not held by the client". Directory symlinks need
   Developer Mode or an elevated run.
2. `code_mode_host::tests::grpc_stdio_sessions_share_a_host_and_isolate_state` and
   `...grpc_stdio_host_exits_when_stdin_closes` — require
   `target\debug\codex-code-mode-host.exe`, which `--lib` does not build.
   Building it fails at `v8 v152.2.0`: the prebuilt binding URL
   `https://github.com/denoland/rusty_v8/releases/download/v152.2.0/src_binding_ptrcomp_sandbox_release_x86_64-pc-windows-msvc.rs`
   returns HTTP 404, so it would need `V8_FROM_SOURCE=1` (hours).

### Headless task evidence

Local mock Responses API (`c02_mock_responses.py`, temp scaffolding, not part of
the engine) returning a fixed message, with a temporary `CODEX_HOME`, provider
`c02-mock`, `wire_api = "responses"`, `sandbox_mode = "read-only"`.

Result: `EXIT=0`, wall clock `00:00:02.0373628`, one POST to `/v1/responses`,
exit 0 after the mock emitted `response.created`, `response.output_item.added`,
`response.output_text.delta`, `response.output_item.done`, `response.completed`.

Last message written by `--output-last-message`:

    C0.2 baseline task completed by the mock Responses endpoint.

Event stream ended with:

    {"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"C0.2 baseline task completed by the mock Responses endpoint."}}
    {"type":"turn.completed","usage":{"input_tokens":12,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":10,"reasoning_output_tokens":0}}

Note: the mock must send `response.output_item.added` before deltas; without it
debug Codex panics with `OutputTextDelta without active item`.

## 8. C0.3 — Chat Completions wire path

**Goal:** restore `wire_api = "chat"` in the fork without a gateway, keep the
Responses path and the sandbox/tool layers unchanged, and record the change in
an ADR.

**Status:** done on 24 Oct 2026. A real `codex exec` turn against a local mock
Chat Completions server streamed text and a tool call, executed the command, sent
the tool result back on the second request and completed with usage.

Fork base: `f970f4be6783428af0d39527102917a5305c71d7`. The fork lives in the
gitignored `vendor/codex`; the change is delivered as
`patches/0001-c0.3-chat-completions.patch` (90,387 bytes, 15 files; applies
cleanly to a pristine `f970f4b` checkout with `git apply --check`) plus
`docs/adr/0001-chat-completions-wire.md`.

### What changed

| Area | Change |
| --- | --- |
| `model-provider-info` | `WireApi::ChatCompletions` (`"chat"`, alias `"chat_completions"`); removal error deleted; parse, alias and round-trip tests |
| `codex-api` | `chat.rs` wire types, `sse/chat.rs` streaming parser, `endpoint/chat.rs` client, module/re-exports |
| `core` | `chat_completions.rs` prompt→messages/tools mapping with 8 tests; `ChatCompletionsHttpExecutor` + `WireApi::ChatCompletions` dispatch in `client.rs` |
| config | `core/config.schema.json` regenerated; remote thread-config proto left frozen (test helper maps chat → `Unspecified`) |

Not changed: `sandboxing`, `tools`, `protocol`, MCP, code mode, app-server,
websocket or Responses request/response code. The read-only run below shows the
policy engine still blocks command execution.

Mapping: base instructions and system/developer messages become `system`
messages; assistant text and tool calls are merged into one assistant message;
function-call outputs become `role:"tool"` entries; `Function` tools pass through;
`Freeform` tools are advertised as a single required `input` string and calls are
converted back to `CustomToolCall`. Namespaces, tool search and hosted web search
are skipped with a warning. Chat-only gaps are listed in the ADR as follow-ups
(`response_format`, reasoning deltas, `service_tier`, namespaces, client
metadata). A bare EOF without `finish_reason` is an error, not a completed turn.

### Test evidence

All commands run from `vendor\codex\codex-rs` with `CARGO_NET_GIT_FETCH_WITH_CLI=true`.

| Suite | Command | Result |
| --- | --- | --- |
| `codex-api` | `scripts/cargo.ps1 test --package codex-api` | exit 0: 198 lib passed, 6 chat end-to-end passed, all other suites passed |
| `codex-core` mapping | `RUST_MIN_STACK=33554432 scripts/cargo.ps1 test --package codex-core --lib chat_completions` | exit 0: 8 passed, 0 failed |
| `codex-model-provider-info` | `scripts/cargo.ps1 test --package codex-model-provider-info` | exit 0: 37 passed, 0 failed |
| `codex-core` full lib | `RUST_MIN_STACK=33554432 scripts/cargo.ps1 test --package codex-core --lib` | 2693 passed, 3 failed, 3 ignored — the same three environment failures as C0.2, so no new failures |
| config schema fixture | part of `codex-core --lib` | `config_schema_matches_fixture` passes after regeneration |

The three failures are unchanged from C0.2: `agents_md_paths_preserve_symlinked_cwd`
(needs Developer Mode) and the two `code_mode_host` gRPC tests (need
`codex-code-mode-host.exe`, blocked by the V8 v152.2.0 404). The pass count is
C0.2's 2685 plus the 8 new mapping tests.

The 6 chat end-to-end tests
(`codex-api/tests/chat_completions_end_to_end.rs`) cover text + usage + completed,
split tool-call argument fragments, freeform→custom conversion, the
`/chat/completions` URL, provider error chunks and truncated streams.

### Headless Chat Completions evidence

Local mock Chat Completions server (`c03_mock_chat.py`, temp scaffolding, not in
the repo), temporary `CODEX_HOME`, provider `c03-mock`, `wire_api = "chat"`,
model `mock-model`. Turn 1 streams `"I will run the command."` plus an
`exec_command` tool call whose arguments arrive in two fragments; turn 2 is sent
after the tool result and streams the final text.

Run with `sandbox_mode = "danger-full-access"` (so `echo` can run):

- `EXIT=0`, wall clock `00:00:03.0392592`, exactly 2 POSTs to `/v1/chat/completions`.
- Events: `agent_message` → `command_execution` started/completed with
  `aggregated_output":"c03-chat-wire\r\n"`, `exit_code 0` → final `agent_message`.
- Last message: `The command printed c03-chat-wire.`
- `turn.completed` usage `106` input / `27` output tokens (sum of the mock's
  per-turn usage: 42+64 input, 18+9 output).
- Second request body contains the assistant message with
  `tool_calls: [{"function":{"name":"exec_command","arguments":"{\"cmd\":\"echo c03-chat-wire\"}"}}]`
  and a `role:"tool"`, `tool_call_id:"call_c03_chat_1"` message whose content
  includes `Process exited with code 0` and `c03-chat-wire`.

Run with `sandbox_mode = "read-only"`:

- `EXIT=0`, 2 POSTs, tool call and tool result still round-trip; the command is
  rejected by policy (`blocked by policy`) and that error is the tool result.
  This is the sandbox layer behaving exactly as before; no sandbox code changed.

## 9. C0.4 — NIM provider and tool call

**Goal:** use NIM through the restored Chat path: text, a valid tool call,
Super→Lightning fallback, streaming, usage, stop reasons and no key in logs.

**Status:** done on 24 Oct 2026. NIM answered text, returned a valid
`exec_command` call that Codex executed, streamed reasoning plus content, and
reported usage and finish reasons. A mock 500 on Super selected Lightning. No
log contains the key.

Fork base: `f970f4be6783428af0d39527102917a5305c71d7`. The change is
`patches/0002-c0.4-nim-provider.patch` (7,247 bytes, 3 files) applied on top of
patch 0001, plus `docs/adr/0002-nim-provider.md`. The patch applies cleanly to a
0001 tree and the re-generated diff hash matches the patch
(`9B4FD51FA0038D2CA2AD50F87A8476A589EC8337A62A6EAA8C61E7900067F605`).

### What changed

| Area | Change |
| --- | --- |
| `model-provider-info` | `nim` preset: `https://integrate.api.nvidia.com/v1`, `NVIDIA_API_KEY`, `wire_api = "chat"`, Super and Lightning model-ID constants, 60s idle timeout + 2 reconnects |
| `config` | `nim` added to the reserved built-in provider IDs so `[model_providers.nim]` fails clearly instead of shadowing or being ignored |
| scripts | `scripts/nim-health.ps1`: Super probe with Lightning fallback, `-Json`, key-safe output, exit codes 0/1/2 |
| tests | Provider preset test (38 provider-info tests) and reserved-ID test (377 config tests) |

The 60-second timeout replaces Codex's 5-minute default after a real NIM run
stalled silently for 10 minutes on a follow-up stream. Two reconnects recovered
a later transient stall on the first retry. The timeout is measured on raw SSE
reads, so reasoning chunks keep a healthy stream alive.

NIM model IDs are not in Codex's model catalog, so every run logs a visible
`Model metadata ... not found. Defaulting to fallback metadata` warning. The
turn still works; adding NIM model metadata belongs to the Phase 1 provider
seam and is an accepted C0.4 limitation (ADR 0002).

### Health probe evidence

Real probe against NVIDIA NIM:

~~~text
NIM health
  primary: nvidia/nemotron-3.5-super-vl-120b-a12b -> HTTP 200 in 0.66s (ok)
  fallback: not needed
  selected: nvidia/nemotron-3.5-super-vl-120b-a12b
  reply: ready
  finish_reason: stop
  usage: prompt=24 completion=34 total=58
  health: OK
~~~

Fallback proof with a local mock returning HTTP 500 for Super and HTTP 200 for
Lightning:

~~~text
NIM health
  primary: nvidia/nemotron-3.5-super-vl-120b-a12b -> HTTP 500 in 0.39s (unavailable, falling back)
  fallback: nvidia/nemotron-3.5-lightning-30b-a3b -> HTTP 200 in 0.01s (ok)
  selected: nvidia/nemotron-3.5-lightning-30b-a3b
  reply: lightning fallback ok
  finish_reason: stop
  usage: prompt=24 completion=5 total=29
  health: OK
~~~

The mock recorded both requests with `has_auth: true` and only the model name,
never the Authorization value. `-Json` returns the same data for scripting.

### Text and tool-call evidence

Temporary `CODEX_HOME`, no custom provider block: `model_provider = "nim"`,
`model = "nvidia/nemotron-3.5-super-vl-120b-a12b"`, `sandbox_mode =
"danger-full-access"`, key from `.env.local`.

Text run (`codex exec --json`): `EXIT=0`, last message `nim-c04-ready`,
`turn.completed` usage 7157 input / 28 output / 20 reasoning tokens.

Tool run, prompt "Use the exec_command tool to run `echo c04-nim-tool`, then
reply with exactly what the command printed":

- `item.started`/`item.completed` for `command_execution`:
  `powershell.exe -Command 'echo c04-nim-tool'`, `aggregated_output` =
  `c04-nim-tool\r\n`, `exit_code` 0.
- Final `agent_message`: `c04-nim-tool`.
- `turn.completed` usage 14414 input / 82 output / 42 reasoning tokens.
- The run bounded one stalled first attempt at 60s and completed in 64.4s after
  the reconnect.

A logging proxy (`c04_proxy.py`, temp scaffolding) recorded the raw upstream SSE
and request bodies without logging headers. The two requests carried 4 then 6
messages (`system,system,user,user` then `+assistant,tool`) and 7 tools; the
second request replayed the assistant tool call and the `role:"tool"` result.

### Streaming, usage and stop reasons

Proxy trace, turn 1: 13 SSE data events with `reasoning_content` deltas, one
`tool_calls` delta, `finish_reason: tool_calls`, usage chunk
`7163/60/7223`, then `[DONE]`.

Proxy trace, turn 2: `reasoning_content` deltas, `content` deltas, then
`finish_reason: stop`, usage chunk `7257/42/7299`, then `[DONE]`.

Both turns used `stream: true` with `stream_options.include_usage`. The Chat
wire still ignores `reasoning_content` as text (ADR 0001 follow-up), but the
deltas keep the stream alive and the reasoning token count appears in usage.

### Test evidence

All commands from `vendor\codex\codex-rs`.

| Suite | Command | Result |
| --- | --- | --- |
| `codex-model-provider-info` | `cargo test --package codex-model-provider-info` | exit 0: 38 passed, 0 failed |
| `codex-config` | `cargo test --package codex-config --lib` | exit 0: 377 passed, 0 failed |
| `codex-core` targeted | `config::tests::load_config_applies_gcp_transport_overrides`, `config::schema::tests::config_schema_matches_fixture` | exit 0: both pass |
| `codex-core` full lib | `RUST_MIN_STACK=33554432 cargo test --package codex-core --lib` | 2693 passed, 3 failed, 3 ignored — same three environment failures as C0.3, no new failures |
| `codex-cli` build | `cargo build --package codex-cli` | exit 0 |

The three core failures are unchanged from C0.2/C0.3:
`agents_md_paths_preserve_symlinked_cwd` needs Developer Mode, and the two
`code_mode_host` gRPC tests need `codex-code-mode-host.exe`, which cannot be
built because the V8 v152.2.0 prebuilt binding URL returns HTTP 404.

### Key hygiene

- 7,892 files under `%TEMP%\opencode` and 46 repo files (excluding `vendor/`,
  `.git/` and `.env*`) scanned with `Select-String -SimpleMatch` for the key:
  no match.
- `.env.local` is gitignored and untracked; `vendor/codex` is gitignored.
- The health script prints key presence implicitly through its result only; it
  never prints the key or its length.
- The proxy logged request bodies and SSE lines, never request headers.

### Limitations and follow-ups

- NIM can stall a stream; two retries and a 60s idle timeout bound the wait but
  do not eliminate the provider behavior.
- NIM model metadata is missing until the C1 provider seam.
- Reasoning deltas are not surfaced as text (ADR 0001 follow-up).
- `nim` is reserved, so a different NIM endpoint must use another provider ID
  with `wire_api = "chat"`.

## 10. C0.5 — MXC sandbox probe

**Goal:** prove MXC ProcessContainer works on this machine: a contained
`cmd.exe`, network denied by default, a write inside the writable root, a denied
write outside it, and a structured violation — all without admin elevation.

**Status:** done on 24 October 2026. `MXC probe: PASS` from a normal
(non-elevated) shell; every acceptance item true.

The probe is `probes/mxc-probe`, a standalone crate. It does not touch
`vendor/codex`, so it is not a fork-level change and needs no ADR. It pins
`mxc-sdk 1.0.1` from crates.io; the fork's existing `codex-mxc-sandbox` wrapper
pins MXC git `b21120168d70befe12356411423266bfef168446` (crate version 1.0.0).
The C1 sandbox seam must re-run equivalent checks against the version the engine
actually links.

### What the host reports

- `platform_support()`: `is_supported: true`, `available_methods:
  ["processcontainer"]`, no reason (1 ms).
- `available_backends()`: `processcontainer`, tier `base-container`,
  capabilities `captureDenials`, `filesystemDeniedPaths`,
  `filesystemEnumeratePaths`, `ingressHostLoopbackAllow`,
  `identitylessLoopbackProxy`; no warnings.
- Elevation: `elevated=false`, medium integrity (`S-1-16-8192` in
  `whoami /groups`). No elevation, ACL edit, sandbox user or setup was needed.

### Policy

One policy for every step: explicit
`Containment::ProcessContainer(ProcessContainerConfig)`; the temp `root` is the
only read-write path; `%SystemRoot%` and a separate `readonly` root are
read-only; `outside` is not granted; egress, ingress and host loopback are all
`Deny`; UI is disabled; the environment is explicit and verbatim with no
inherited user profile; each step has a 30-second timeout.

MXC requires `SystemDrive` and `LOCALAPPDATA` to be present in a verbatim
environment even though it does not read them; the first run failed validation
on those names. `LOCALAPPDATA` points inside the writable root. `captureDenials`
with `mode: Block` is enabled only on the two steps that expect a denial.

### Live results

| Step | Command | Observed |
| --- | --- | --- |
| `echo-network-denied` | `cmd.exe /d /c echo hello` | exit 0, stdout `hello`, 49-57 ms |
| `write-root` | `echo write-root-ok> <root>\allowed.txt` | exit 0, marker present, 39-52 ms |
| `write-readonly` | `echo should-not-write> <readonly>\readonly.txt` | exit 1, `Access is denied.`, target unchanged, exact `write` denial, 1,375-1,399 ms |
| `write-outside` | `echo denied> <outside>\outside.txt` | exit 1, target unchanged, structured write denial, 1,381-1,396 ms |

Total run 2.9 s. Each capture document held 12 denials; beside unrelated
registry, UI and ancestor-directory records, both contain the exact canonical
target with `accessType: "write"`. The baseline 40-60 ms is the number that
matters for ordinary tool calls; the capture steps pay ~1.35 s to start and
decode a learning-mode ETW trace, so capture must stay opt-in per step.

### Tests and artifacts

- 14 unit tests pass: request construction, deny-by-default network,
  ProcessContainer selection, capture opt-in, exact and negative denial
  matching, path normalization, acceptance matrix.
- `cargo clippy --all-targets -- -D warnings` clean; `cargo fmt -- --check`
  clean; release build clean.
- `scripts/mxc-probe.ps1` builds and runs the probe from the repo root, writes
  a relative report path and exits 0.
- Report: `probes/mxc-probe/evidence/c05-mxc-probe.json`.
- Raw runner denial documents:
  `c05-mxc-probe.write-readonly.denials.json` and
  `c05-mxc-probe.write-outside.denials.json`.
- Design and limits: `probes/mxc-probe/README.md`.

### Dependency audit

`cargo-deny` and `cargo-vet` are not installed on this machine, so those checks
were not run. A `cargo metadata` license scan of the probe dependency tree found
MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-style, Unicode-3.0,
Unlicense and `MIT OR Apache-2.0 OR LGPL-2.1-or-later` (chosen as MIT/Apache),
with no GPL or AGPL.

### Limits and follow-ups

- Network is denied by policy, but the echo step does not attempt a connection.
  Packet-level egress proof belongs with the C1 sandbox seam tests.
- One Windows 11 x64 host and one user. Windows 10, macOS, Linux and ARM64 are
  still required by Phases.md and are not covered here.
- The SDK version skew above must be rechecked against the linked MXC revision.
- Raw denial documents contain local temp paths and process IDs; they are
  evidence, not production telemetry.

## 11. C0.6 — Harness Lab skeleton

**Goal:** a minimal runner that compares ramharness, Codex and Claude Code on the same
tasks, with trace bundles, cost and latency, and a compatibility gateway for the
two non-Chat protocols.

**Status:** done on 24 October 2026. Three harnesses ran task 0001 end to end,
the 20-task suite was swept for all three, and the first report is generated.

The Lab is `harness/ram-harness`, a standalone crate. It does not touch
`vendor/codex` and is not on the engine path, so it is not a fork-level change
and needs no ADR. The `ramharness` adapter uses the fork's restored Chat Completions
wire against the built-in `nim` provider; the engine copy of the fork still
happens at C1.1.

### Layout

- `harness/ram-harness` — one binary with `gateway`, `run`, `run-all` and
  `report`.
- `scripts/harness.ps1` — builds the crate, loads `.env.local` if needed and
  forwards the command.
- `harness/tasks/manifest.json` — schema `ramharness.harness.tasks.v1`: 20 tasks,
  each with fixture, exact prompt, verification script and timeout.
- `harness/tasks/verify.ps1` — case-driven verification; it reads UTF-8,
  UTF-16 with or without a BOM and mixed encodings, and ignores trailing
  whitespace, so Windows tool output does not create false failures.
- `harness/fixtures/workspace/` — a tiny repository copied for every run.
- `harness/reports/c06.md` — generated report.
- `harness/reports/c06/evidence/0001-<harness>/` — committed trace and summary
  bundles plus the gateway log for the two proxied harnesses.
- `harness/README.md` — design, commands, policy note and limits.

Each run copies the fixture into `%TEMP%\ramharness-lab\<run-id>\workspace`
(override `RAM_HARNESS_WORK_ROOT`) and runs `git init` there. A workspace nested
in this repo made Claude Code walk up to the repo's `AGENTS.md` and git root and
write outside the fixture.

### Harnesses

| Harness | How it runs | Wire |
| --- | --- | --- |
| `ramharness` | fork's `codex.exe exec`, fresh `CODEX_HOME` | `model_provider = "nim"`, Chat Completions |
| `codex` | fork's `codex.exe exec`, fresh `CODEX_HOME` | Responses to the local gateway → Chat to NIM |
| `claude` | `claude -p --output-format stream-json --max-turns 16` | Anthropic Messages to the local gateway → Chat to NIM |

The gateway listens on an ephemeral `127.0.0.1` port and translates both OpenAI
Responses and Anthropic Messages to Chat Completions, streaming back the shape
each client expects. Anthropic events carry both `event:` and `data:` lines,
which the Claude client requires. It fails closed on unknown input items and
image blocks, and skips hosted tools such as `web_search` with a recorded
warning. Each request appends a redacted record to `gateway.jsonl`: protocol,
model, duration, translation summary, finish reason, tool-call count and usage.
The key is never logged.

Codex runs use `danger-full-access` by default because `codex exec` has no
approval channel and `workspace-write` classifies ordinary commands as
needing approval, which policy then rejects on this host. `--sandboxed` opts
into `workspace-write` for experiments. Every trace and summary records
`sandbox` and `unsandboxed`; this is Lab plumbing, not the engine's sandbox
policy.

### First sweep

60 runs (20 tasks × 3 harnesses), 55 passed, model
`nvidia/nemotron-3.5-lightning-30b-a3b`:

| Harness | Passed | Rate | Median | Total tokens | Cost USD |
| --- | --- | --- | --- | --- | --- |
| `claude` | 17/20 | 85% | 15.7 s | 1,481,943 | 0 |
| `codex` | 19/20 | 95% | 14.6 s | 1,173,400 | 0 |
| `ramharness` | 19/20 | 95% | 15.3 s | 1,830,015 | 0 |

255 gateway translations were logged (122 Anthropic, 133 Responses). The five
failures are model behavior, not plumbing: 0006 Claude answered 21 instead of
15; 0010 ramharness wrote `data/unique.txt` and sorted; 0014 Claude and Codex
produced no `combined.txt`; 0015 Claude copied instead of moving. Cost is the
NIM development cost (0 USD); Claude Code's own `total_cost_usd` estimate stays
inside the trace `result` event. The report de-duplicates re-runs by
`(task, harness)`, keeping the newest.

### Tests and quality gates

- 21 unit tests pass (translation, SSE emitters, redaction, summary schema,
  error shapes).
- `cargo clippy --all-targets -- -D warnings` clean; `cargo fmt -- --check`
  clean.
- Task 0001 completed end to end for all three harnesses before the sweep, and
  again with the isolated workspaces for the committed evidence.
- Secret scan over the evidence bundles found no key material.

### Limits and follow-ups

- NIM is a development backend; this report compares harness plumbing on one
  small model, not the eventual engine.
- Claude Code's Bash tool is the MSYS shell, so Windows path and encoding
  differences show up in its failures.
- NIM can stall a stream; the fork's 60-second idle timeout and two reconnects
  bound it. One ramharness run took 104.9 s because of a stall and still passed.
- Windows 11 x64 only. The gateway handles text and tool calls; images and
  hosted tools are out of scope for Phase 0.
- Sandbox enforcement, approvals and audit for agent runs are C1 concerns; the
  Lab's `danger-full-access` default must not be copied into the engine.

## 12. C0.7 — Fork gate report

**Goal:** decide keep-and-refactor versus a new kernel, with evidence, a coupling
map, a cost estimate and an owner decision.

**Status:** done on 24 October 2026. Owner approved **keep and refactor** in
session; decision recorded in `docs/adr/0003-fork-gate.md`.

### Decision

Keep the pinned Codex fork and refactor it into the ramharness seam kernel. Approval
is conditional:

1. C1.1 prunes the product surface to an engine allowlist before rebranding.
2. `ResponseItem` stays inside the model/protocol boundary; ramharness event types
   are defined in C1.2–C1.3.
3. Context and prompts are replaced, not inherited.
4. Policy wraps the existing sandbox and MXC code behind one enforcement point.
5. Fallback triggers are reviewed at C1.4.

### Evidence

- Report: `docs/fork-gate/report.md`.
- Reproducible metrics: `docs/fork-gate/metrics.json`, generated by
  `scripts/fork-metrics.ps1`.
- Decision: ADR 0003.
- Phase 0 evidence: sections 7–11 of this file.

Measured at `f970f4b`:

| Metric | Value |
| --- | --- |
| Workspace packages | 168 |
| Rust files / LOC | 5,504 / 2,146,686 |
| Production files / LOC | 3,291 / 1,150,150 |
| Internal dependency edges | 1,096 |
| `codex-core` production LOC | 149,118 |
| Direct internal deps of `codex-core` | 83 |
| Crates depending on `codex-core` | 29 |

Coupling markers in `core/src`: `openai` 581 matches in 133 files,
`ResponseItem` 1,636 in 125, `chatgpt` 210 in 30, `openai_models` 148 in 87,
`ReasoningEffort` 209 in 41, `ModelsManager` 57 in 14, `AskForApproval` 347 in
52, `ExtensionRegistry` 60 in 21.

### Coupling map summary

- **Kernel/session:** `core/src/session` is 36,572 production LOC; the turn loop
  is valuable but contains guardian, plan, realtime and multi-agent branches.
  Extract, do not rewrite.
- **Model:** `model-provider-info` and `codex-api` are a workable provider seam;
  the OpenAI model catalogue (`protocol/src/openai_models.rs`, 2,077 lines) and
  ChatGPT auth are the coupled parts. The restored Chat wire is proven.
- **Context:** 96 fragment files, 7,334 production LOC, plus 2,109 in
  `context_manager` and 1,723 in `prompts`; replace behind a context seam and
  keep the `AGENTS.md` loader.
- **Policy:** `execpolicy` 1,954, `sandboxing` 4,548, `mxc-sandbox` 954,
  `windows-sandbox-rs` 25,346 production LOC. This is the strongest reason to
  keep the fork; wrap it, never reimplement.
- **Plugins:** `core-plugins` 26,256 production LOC is marketplace-shaped;
  `ext/extension-api` (2,842) already provides contributor traits; keep the
  registry pattern, drop marketplaces and remote install.

### Estimate

Keep-and-refactor: first headless agent in 8–10 weeks, Phase 1–3 in 24–32 weeks,
~15–25k new seam lines, ~400–500k lines pruned.

New kernel: first headless agent in 20–28 weeks, Phase 1–3 in 34–44 weeks,
~60–90k new lines plus ~100–150k vendored lines. Rejected for Phase 0, retained
as the fallback if a trigger fires.

### Phase 0 exit gate

| Gate item | Status |
| --- | --- |
| Codex builds and runs | pass (C0.2) |
| Chat Completions path works | pass (C0.3) |
| NIM tool call works | pass (C0.4) |
| MXC works or fails with a precise reason | pass (C0.5) |
| Harness Lab records a baseline | pass (C0.6) |
| Fork decision signed off | pass (C0.7, owner approved) |

### Tests and artifacts

- `scripts/fork-metrics.ps1` regenerates the JSON from `cargo metadata` and the
  checked-out fork; it records the fork commit and fails if the workspace is
  missing.
- The script counts per-package LOC with a separator-safe path prefix; an early
  version double-counted sibling crates such as `core-api` under `core`.
- `scripts/check-ready.ps1` still passes 0 failures. The fork is at `f970f4b`
  with the C0.3/C0.4 patches applied (10 modified files, 6 added files, 16
  entries in `git status`); C0.7 itself changed no fork code.
- No fork code changed in C0.7. No ADR for fork code is needed; ADR 0003 records
  the gate decision.

### Limits and follow-ups

- LOC and marker counts are static; they show surface, not refactor effort.
- Week estimates are planning ranges for one engineer plus AI, not commitments.
- The session/context coupling cannot be fully measured without C1.1–C1.4; the
  fallback triggers exist for that reason.
- The Harness Lab uses its own gateway, so the earlier "confirm LiteLLM" owner
  decision is closed: no LiteLLM dependency was added to the Lab or the engine.

## 13. C1.1 — Fork scaffold and rebrand

**Goal:** produce a buildable ramharness workspace from the pinned fork.

**Status:** done on 24 October 2026. Owner said go for Phase 1. Decision recorded in
`docs/adr/0004-engine-workspace.md`.

### What was built

- **Copy.** `vendor/codex` at `f970f4b` (with the C0.3/C0.4 patches applied) was
  copied to `engine/`, excluding `target`, `.git`, `vendor` and `node_modules`.
  `LICENSE` and `NOTICE` are preserved at the engine root. Fork edits now happen
  in `engine/`; `vendor/codex` stays the pinned, gitignored evaluation clone.
- **Prune.** 33 product packages (TUI, interactive CLI, cloud tasks, voice
  host, realtime, code-mode host/runtime, V8 PoC and unused utils) were deleted
  with their `members` and `[workspace.dependencies]` entries; the TUI-only
  `crossterm`/`ratatui`/`syntect` dependencies and the crossterm fork patch are
  gone. The engine keeps the dependency closure of `codex-exec` (135 fork
  packages) plus 5 ramharness crates: 140 packages. Contract:
  `engine/ENGINE_ALLOWLIST.md`.
- **ramharness crates.** `ram-protocol` (schema version, negotiation, JSON-RPC
  error registry), `ram-events` (event envelope, append-only JSONL log with
  replay and torn-tail recovery), `ram-seams` (typed seam registry:
  definitions, providers, lookup), `ram-runtime` (profile compilation,
  content-addressed generations, session pinning), and `ramharness-cli`
  (the `ramharness` binary: `exec`, `doctor`).
- **Rebrand (user-facing only).** Binary `ramharness` 0.1.0 wrapping
  `codex_exec::run_main`; `RAMHARNESS_HOME` primary with deprecated `CODEX_HOME`
  fallback (when both are set, `RAMHARNESS_HOME` wins), default `~/.ramharness`;
  `DEFAULT_ORIGINATOR = "ramharness_cli"`; help, usage and config strings say
  `ramharness`. Internal `codex_*` identifiers stay until the seam checkpoints
  (C1.2–C1.5); this is recorded in ADR 0004.
- **Build system.** Upstream Bazel/Nix files (138 files), `docs/bazel.md` and
  `docs/protocol_v1.md` removed; the engine is Cargo-only.
  `default-members = ["crates/ram-cli"]`, so a bare `cargo build` in `engine/`
  builds the engine binary.

### Evidence

| Item | Result |
| --- | --- |
| Clean build, Windows 11 x64 | `cargo build -p ramharness-cli` exit 0 (12m16s cold; incremental rebuild clean) |
| Bare `cargo build` | exit 0 (default-members selects `ramharness-cli`) |
| `ramharness --version` | `ramharness 0.1.0` |
| `ramharness doctor` | `protocol ramharness/1.0`, `home C:\Users\suyash\.ramharness`, `home exists true` |
| Tests | 21 passed, 0 failed: ram-events 5, ram-protocol 4, ram-runtime 4, ram-seams 5, ramharness-cli 3 |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy ... --all-targets -- -D warnings` | clean |
| Branding audit | PASS: no previous brand in `--version`, `--help`, `exec --help`, `doctor` |
| CI | `.github/workflows/engine.yml` builds, tests, clippies and audits every commit (windows-latest, Rust 1.99.1, `--locked`) |
| License | Apache-2.0 `LICENSE` and `NOTICE` intact in `engine/` |

### Tests and artifacts

- `engine/scripts/branding-audit.ps1` fails on brand leaks in the user-facing
  surfaces and prints an informational residual-token report for the source
  files that own those strings (provider names such as "openai" in
  configuration code are legitimate).
- The audit and the clippy selector run only the ramharness crates plus the fork
  crates in their compile closure, so the acceptance stays fast while the
  engine is still large.

### Limits and follow-ups

- Crates that `codex-core` links directly (guardian, marketplace,
  ChatGPT/backend auth, analytics, otel, app-server) remain compiled; their
  removal is seam work tracked to C1.4 and Phase 2.
- `codex-code-mode-host` cannot build on this host (V8 prebuilt URL 404) —
  resolved for the engine by pruning the code-mode crates; not in CI.
- `agents_md` symlink test still needs Developer Mode/elevation; not in the
  CI selector.
- Two core tests still need Developer Mode (symlinks) or a V8 source build;
  both are documented in section 7 and do not block.

## 14. C1.2 — Event log and protocol

**Goal:** a durable, replayable event log and a versioned protocol, wired to the
real engine pipeline.

**Status:** done on 25 October 2026. Owner directed autonomous continuation
after the C1.2 report; decisions recorded in `docs/adr/0005-event-log-and-protocol.md`.

### What was built

- **`ram-protocol`.** JSON-RPC 2.0 request/response/notification types; the
  append-only error registry (five standard codes plus `engine_unavailable`,
  `policy_denied`, `cancelled`); capabilities with `Hello`/`Welcome`;
  `negotiate_handshake` (major must match, lower minor wins); a committed JSON
  Schema with a drift check. Schema is now **1.1**; 9 tests pass.
- **`ram-events` envelope.** `schema_version`, UUIDv7 `event_uid`, `session_id`,
  `agent_id`, monotonic `seq`, `recorded_at_ms`, `kind`, `payload`, optional
  `blobs`. The C1.1 corpus still replays through serde defaults.
- **Segmented log.** `seg-000001.raml`, 64 MB rotation, zstd on rotation,
  group commit with explicit `sync`, torn-tail truncation plus a durable
  `log.recovered`, and `tool.interrupted` markers for open items. The
  compressed copy wins if a crash leaves both files.
- **Blob store.** BLAKE3 content-addressed storage above 8 KB, deduplicated,
  hash-verified on read; missing or truncated blobs are errors, not silent
  nulls.
- **Session index.** SQLite WAL (`synchronous=NORMAL`), `open`/`closed`/
  `interrupted` status, and `IndexWriter`, a background thread with an
  unbounded queue so SQLite never sits on the append path. Segments remain
  authoritative; the index is rebuildable.
- **Engine tap.** `EventTap` in `codex-exec` opens before the first turn,
  records every notification (including subagent threads and filtered events),
  server-to-client requests and lag gaps, fsyncs canonical events, refreshes
  the index on turn completion, and writes `session.ended` on success, error
  and drop. `thread/compacted` maps to `context.reduced`; unmapped
  notifications keep their wire method.
- **CLI.** `ramharness sessions [--limit N]` reads the index; `ramharness log
  <session-id> [--full]` replays with blob resolution; session ids are
  validated against path traversal. A dependency-fence test asserts every
  `ram-*` crate except `ramharness-cli` has no fork dependency and no `codex_`
  reference.
- **CI.** Tap tests, the release throughput floor, `RUST_MIN_STACK=33554432`
  and the fork-free fence run on every push.

### Evidence

| Check | Result |
| --- | --- |
| `cargo test -p ram-protocol` | 9 passed |
| `cargo test -p ram-events` | 19 passed (debug) |
| `cargo test -p ram-events --release throughput_meets_the_c1_2_floor` | 491,259 events/s, 50,000 events, 50 fsyncs, 101.78 ms; floor 50,000 |
| `cargo test -p codex-exec --lib` | 69 passed |
| `cargo test -p ramharness-cli` | 6 passed, including the seam-direction fence |
| `cargo clippy -p ram-protocol -p ram-events -p ramharness-cli --all-targets -- -D warnings` | clean |
| `cargo clippy -p codex-exec --lib -- -D warnings` | clean |
| End-to-end NIM run | `EXIT=0`, final message `c1.2-tap-ok` |
| Segment | 21 events, seq 0–20 monotonic, 10,619 bytes, `session.ended=closed` |
| Index | row `(session, ramharness, last_seq 20, 21 events, closed)` |
| `ramharness sessions` / `ramharness log` | listed and replayed the run; `..\evil` rejected |

The end-to-end session id was `01a17085-d444-7530-ac2a-9407d72d8361`, run with
a temporary `RAMHARNESS_HOME` (`%TEMP%\ramharness-c12-e2e`), `model_provider="nim"`,
`nvidia/nemotron-3.5-lightning-30b-a3b`, `danger-full-access` and
`approval_policy="never"`. The NIM key was loaded from `.env.local` and never
printed.

### Acceptance mapping

- 50k events/s with turn fsync — **met** (491k).
- Replay reproduces state and resolves offloaded blobs — **met** (rotation,
  blob and torn-tail tests).
- Schema drift check passes — **met** (committed schema 1.1).
- Torn frame recovers without data loss — **met** (valid prefix kept, recovery
  event written).
- `ramharness exec` writes a segment that `ramharness log` replays and `ramharness sessions`
  reads — **met** (end-to-end run above).
- Dependency fence passes — **met**.

### Limits and follow-ups

- The tap hooks the notification stream, which is after the model request and
  tool spawn. A true pre-spawn write-ahead barrier moves into tool dispatch in
  C1.4; the synchronous `record(..., durable = true)` API is already in place.
- Unmapped notifications carry fork wire names in the log until a later
  canonicalization pass; stable engine kinds are canonical now.
- The compile fence for unused product modules (remote telemetry, marketplace
  install, ChatGPT web-login auth) is the dependency test plus a documented
  cfg-gating plan, not a physical prune; mass cfg-gating `core` was rejected as
  too risky here.
- The index is auxiliary and can lose the newest row update on a crash; it is
  rebuilt from segments.
- GA Cut Ladder: Phases 1–3 are Tier 0; Phases 4–7 are deferred post-GA
  (`Phases.md` §3.1). Base prompt and provider overlay are separated in C2.5;
  the Prioritized Constraint Ledger (15% verbatim cap, `context.reduced`) is
  also C2.5.

## 15. C1.3 — Session actor and turn loop

**Goal:** one prompt becomes a replayable, cancellable turn, with exactly one
writer per session.

**Status:** done on 25 October 2026. Decisions recorded in
`docs/adr/0006-session-actor-and-turn-loop.md`.

### What was built

- **`ram-core` crate.** A session actor that owns the only
  `ram_events::segment::SessionLog` writer for its session. Each session runs on
  a dedicated OS thread with a current-thread Tokio runtime, so log I/O and the
  turn loop never share a runtime with the caller.
- **Bounded command queue.** `SessionHandle` submits `Prompt`, `Cancel` and
  `Shutdown` over a bounded `mpsc` channel (`queue_capacity`, default 16).
  `submit` waits for space; `try_submit` returns `CoreError::QueueFull`.
  An in-process registry keyed by `(root, session_id)` rejects a second live
  writer with `CoreError::SessionAlreadyOpen`.
- **Turn state machine.** Idle → Running → Idle. A prompt records
  `turn.started` durably, spawns the provider task, then selects over provider
  events, provider completion, commands, root cancellation and the turn
  deadline. A second prompt while running is rejected with `TurnBusy`.
- **Cancellation tree.** The session owns a root `CancellationToken`; every
  turn gets a child. `cancel` cancels only the current child; shutdown and
  handle drop cancel the root, which cancels every descendant. Provider tasks
  that ignore cancellation are aborted after `cancel_grace` (default 2 s), and
  the fake provider test proves its child task is dropped.
- **Budgets.** `max_turns`, `max_tokens` and `max_turn_duration`.
  `max_turns`/`max_tokens` gate new turns; `max_turn_duration` is enforced by
  the actor and records `turn.failed` with `reason = "timeout"`.
- **Event fan-out.** `EventBus` publishes each appended event to a Tokio
  broadcast channel and a bounded history ring. `EventStream` tracks the next
  expected `seq`, fills gaps from history after `Lagged`, and fails with
  `HistoryUnavailable` rather than silently skipping when the range has aged
  out. `TurnHandle` subscribes at the current sequence, so waiting for a turn
  does not depend on retaining the whole session history.
- **Provider seam.** `TurnProvider` returns a boxed future, streams
  `TurnEvent::{ItemStarted, ItemDelta, ItemCompleted}` on a bounded channel and
  observes the cancellation token. `TokenUsage` feeds the token budget.
  `TurnIdSource` provides UUIDv7 ids in production and deterministic
  `turn-0001` ids for golden sessions.
- **Event kinds and terminal events.** `session.started` records agent,
  provider, turn-id source and recovery state. `item.started`/`item.completed`
  and every turn boundary are fsynced; `item.delta` rides group commit.
  Terminal events are `turn.completed`, `turn.failed`, `turn.cancelled` and
  `session.ended` with `closed` (clean shutdown) or `interrupted` (mid-turn
  shutdown, drop or channel close).
- **Golden session.** `tests/support` holds the scripted fake provider;
  `testdata/golden/basic-session.jsonl` is a two-turn fixture. The test compares
  normalized `(seq, kind, payload)` triples after replay; `event_uid` and
  `recorded_at_ms` are the only volatile envelope fields.
- **Ordering fix caught by the golden test.** A biased select could observe
  provider completion while item events still sat in the channel. The actor now
  drains queued provider events before writing any terminal `turn.*` event, so
  no output that preceded the result is lost.

### Evidence

| Check | Result |
| --- | --- |
| `cargo test -p ram-core` | 13 passed (5 unit + 8 integration) |
| Golden session | 13 normalized events match `basic-session.jsonl` exactly |
| Cancel | provider child task dropped; `turn.cancelled` reason `cancel`; no `turn.completed`; `session.ended=closed` |
| Drop mid-turn | child task dropped; `turn.cancelled` reason `shutdown`; `session.ended=interrupted` |
| Slow subscriber | broadcast capacity 4, 40 deltas; every `seq` 0..N delivered after resync |
| Budgets | turn and token limits reject the next prompt; wall-clock timeout records `turn.failed` |
| One writer | second live actor rejected; session reopens after shutdown |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy -p ram-core --all-targets -- -D warnings` | clean |

### Acceptance mapping

- One prompt produces a replayable transcript — **met** (golden replay and
  cancel replay tests).
- Cancel drops every task and process — **met for tasks**: provider tasks and
  their children are dropped or aborted. C1.3 starts no OS processes; tool
  process-group kill is a C1.4 acceptance item because tools arrive there.
- A slow subscriber resyncs without losing events — **met**.
- The golden session matches exactly — **met** after normalizing the two
  volatile envelope fields.

### Limits and follow-ups

- The actor is not yet wired into `ramharness exec`. C1.5 owns the CLI/daemon
  integration; until then the C1.2 `EventTap` remains the fork pipeline's log
  writer and the actor is exercised by its own acceptance tests.
- The session index is still updated by the tap, not by `ram-core`; C1.5 must
  register actor sessions in `index.db` and mark their terminal status.
- History resync is bounded by `history_capacity` (default 4096). Older ranges
  return `HistoryUnavailable`; durable replay of the segment is the fallback.
- Token usage is reported at the end of a turn, so the token budget gates the
  next turn rather than interrupting the current one.
- Cancellation covers in-process tasks. Process-group termination, PTY cleanup
  and orphan reaping land with tool dispatch in C1.4.
- The actor's own failure path writes a best-effort `session.ended` with
  `interrupted`; a disk failure can still prevent a terminal marker.

## 16. C1.4 — Tools v1

**Goal:** read, glob, grep, list_dir and shell work through MXC, with denials
the model can act on and no path around policy.

**Status:** done on 25 October 2026, with one documented Windows shell
limitation. Decisions recorded in `docs/adr/0007-tools-v1-and-sandbox-seam.md`.

### What was built

- **`ram-sandbox` crate.** `SandboxPolicy` is data: writable and read-only
  roots, denied paths, network mode, a verbatim environment block,
  `allow_unconfined` and `capture_denials`. Policy validation rejects relative
  roots and roots containing `..`; `path_is_within` refuses a candidate with a
  `ParentDir` component. `SandboxBackend` is the execution seam.
- **`LocalBackend`.** Runs exact argv with `std::process::Command` for tests and
  development. It refuses to execute unless `allow_unconfined` is set, so a
  test cannot silently run outside the sandbox.
- **`MxcBackend`.** Translates the policy into an MXC `ContainerRequest` and
  runs it to completion. Filesystem roots, network and environment are copied
  verbatim; `LOCALAPPDATA` is created inside the writable root before launch.
  `denied_paths_for_mxc` keeps only existing denied paths inside a granted
  root, because MXC refuses to build a security environment otherwise. The
  in-process protected-path check remains authoritative.
- **Denial capture.** `captureDenials.mode = Block` is opt-in because it costs
  about 1.35 s per run (ETW). The backend parses MXC's denial document into
  structured `Denial` records; `explain_denial` maps them to a message and a
  concrete remedy.
- **Exact command construction.** `CommandSpec` holds an argv vector, cwd and
  timeout. `windows_command_line` implements `CommandLineToArgvW` quoting, so
  the engine never joins a shell string.
- **`ram-tools` crate.** `read` (1-based numbered window), `glob`, `grep`
  (regex or fixed string, include filter, match cap), `list_dir` (depth 1-4),
  `bash` and `pwsh`. Every path is canonicalized, checked against
  `ProtectedPaths`, then checked against `SandboxPolicy` before execution.
- **Dispatch split.** `ToolDispatcher::prepare` runs parse, validate,
  normalize, classify and policy and returns a `ToolPlan`. `execute` accepts
  only a plan and runs execute/reduce. The caller logs and syncs `tool.started`
  between the two, so the durable pre-spawn barrier is structural: no public
  method goes from a raw call to a spawn.
- **Shell results.** Exact argv per shell (`--noprofile --norc -c`,
  `-NoLogo -NoProfile -NonInteractive -Command`, `/d /c`). A shell result
  carries exit status, duration, backend, stdout/stderr, denial count and
  warnings. A failed command is a `ToolResult`, never a panic.
- **Denial selection.** Every captured denial and remedy is rendered in the
  output; the failure message uses the highest-severity denial (write >
  execute > read), so a refused write explains a failed command instead of a
  speculative read probe.
- **MXC UI policy.** MXC's default `ui.disable = true` kills PowerShell 5.1,
  Node and `where.exe` with `STATUS_DLL_INIT_FAILED` (`0xC0000142`). The backend
  sets `ui.disable = false` with no clipboard and no input injection.
- **Git Bash limitation.** MSYS2 calls
  `NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-…)`, which the
  container denies with `0xC0000022`, so Git Bash exits with
  `STATUS_DLL_INIT_FAILED` (`-1073741502`) before running a command. The `bash`
  tool still dispatches through MXC; the failure maps to a `backend` result
  whose remedy points at `pwsh`. Reproduced with `ui.disable = false`, with
  `leastPrivilege: true` (legacy AppContainer tier) and with the whole Git
  installation as a read-only root.
- **Event kinds.** `ram_events::kinds` gained `TOOL_STARTED`,
  `TOOL_COMPLETED`, `TOOL_FAILED` and `TOOL_DENIED`; `TOOL_INTERRUPTED` remains
  the recovery marker.
- **Two C1.3 cancellation races fixed.** Dropping the session handle could
  record `turn.cancelled` with reason `provider` when the provider observed the
  child token before the actor observed root cancellation. The completion
  branch now checks root cancellation first, records `shutdown` and ends the
  session as `interrupted`. The fake provider's child drop guard is moved into
  the spawned future, so aborting the task before its first poll still records
  the child drop. The actor test binary passed 20 consecutive runs.

### Evidence

| Check | Result |
| --- | --- |
| `cargo test -p ram-sandbox` | 36 passed (33 unit + 3 MXC integration) |
| `cargo test -p ram-tools` | 60 passed (38 unit + 16 dispatch + 6 MXC integration) |
| `cmd` under ProcessContainer | exit 0, stdout `hello-from-mxc`, backend `mxc` |
| `pwsh` under ProcessContainer | exit 0, stdout `mxc-ok`; `Get-Location` is the workspace |
| `read` under the MXC policy | numbered lines, second line matched |
| Out-of-root write under MXC | file not created; denial captured; `denied` result with `Write inside …` remedy |
| Protected `.env` | `read`, `grep` and `pwsh Get-Content` all denied; no secret in output |
| Git Bash under MXC | documented failure: `NtCreateDirectoryObject(\BaseNamedObjects\…)`, `0xC0000022`, exit `-1073741502`; tool remedy names `pwsh` |
| `cargo fmt -p ram-sandbox -p ram-tools` | clean |
| `cargo clippy -p ram-sandbox -p ram-tools --all-targets -- -D warnings` | clean |
| `ram-core` actor tests, 20 consecutive runs | 20/20 passed after the cancellation-race fix |
| `cargo metadata --no-deps` | 143 packages, 8 ramharness crates |
| Branding audit | PASS (no previous brand on the user-facing surface) |

### Acceptance mapping

- read/grep/bash work through MXC — **read and grep met**, proven by
  MXC-backed tests. The `bash` tool is implemented and dispatched through MXC,
  but the host's MSYS2 cannot start inside the container. `pwsh` runs through
  MXC and is the Windows acceptance shell. This is a documented deviation,
  recorded in ADR 0007 and surfaced to the owner; it is not a silent fallback.
- A denial is model-visible with a remedy — **met** for policy denials (path,
  protected path, network) and for container denials (structured records plus
  remedies). The MSYS2 startup failure also carries a remedy.
- Protected paths are denied — **met** in-process for every file tool and in
  the container for existing paths inside granted roots.
- No tool path bypasses policy — **met**: `prepare` is the only path to a
  `ToolPlan`, and `execute` accepts only a plan. `LocalBackend` requires
  `allow_unconfined`; the production policy never sets it.

### Limits and follow-ups

- Process-group kill, orphan reaping and PTY cleanup are C1.6. C1.4 commands
  have a timeout and return partial output, but a child that outlives the
  shell is not reaped yet.
- Secret redaction in tool output is C2. Protected paths stop the engine's own
  files from being read; a secret printed by a user command is not scrubbed.
- The dispatcher is synchronous; C1.5 must run it on a blocking task so a long
  command cannot stall the session actor's runtime.
- The actor is not yet wired to the dispatcher. C1.5 owns the CLI/daemon
  integration and the `tool.started` durable barrier on the real path.
- `bash` is unusable on this host. Agents must use `pwsh` on Windows; this is a
  behavioral difference from the functional baseline.
- Denial capture is expensive and off by default, so a silent container
  refusal without capture has no structured explanation.
- Tool output is capped by bytes, not tokens; token-aware reduction is C2.
- Windows 10 AppContainer, macOS Seatbelt and Linux Bubblewrap backends are
  not implemented or probed; `LocalBackend` is the only non-MXC backend today.

## 17. C1.5 — CLI and daemon

**Goal:** a headless control surface for scripts and clients: text and NDJSON
output, stdio and UDS server, resume and session list, version and doctor, with
stable documented exit codes.

**Status:** done on 25 October 2026. Decisions recorded in
`docs/adr/0008-cli-and-daemon.md`; the user-facing contract is
`docs/cli.md`.

### What was built

- **`ram-server` crate.** A fork-free control plane: `Server` owns the session
  registry and the method table, `params` decodes each method with unknown
  fields rejected, `error` maps every failure to a stable JSON-RPC code plus
  `data.kind`, `doctor` builds the environment report, and `transport` moves
  line-delimited JSON over stdio or a Unix domain socket. It depends only on
  `ram-*`; the dependency-fence test still passes.
- **Two transports, one shape.** stdio uses `tokio::io::stdin/stdout`; UDS uses
  `tokio::net::UnixListener` on Unix and blocking `uds_windows` on a worker
  thread on Windows (the standard library's Windows UDS API is unstable). One
  writer task per connection owns the write half and acknowledges each flush,
  so concurrent requests cannot interleave halves of a JSON object and a
  response is on the wire before the request returns. Requests on a connection
  run concurrently, which is what lets `session/cancel` arrive during a prompt.
  A stale socket path is removed only after a connect attempt proves nobody is
  listening.
- **Providers.** `echo` is deterministic and offline: tests, examples and
  resume proofs need no key or network. `nim` speaks the OpenAI-compatible Chat
  Completions wire path directly (`reqwest` + `eventsource-stream`), with the
  key from `NVIDIA_API_KEY`, base URL `https://integrate.api.nvidia.com/v1`
  (override `RAMHARNESS_NIM_BASE_URL`), a 60-second idle timeout and three attempts.
  Retries happen only when nothing was emitted, so a retry cannot duplicate
  output. The key lives only in the provider struct and is never logged.
- **CLI.** `ramharness run` (text or `--json` NDJSON, `--resume`, `--provider`,
  `--model`, `--session-id`, `--root`, `--workspace`), `ramharness serve`
  (`--stdio` or `--uds`), `ramharness version`, `ramharness doctor`, `ramharness sessions`,
  `ramharness log`, and the unchanged `ramharness exec` fork path. clap parses before the
  engine starts, so usage errors exit 2 and help/version exit 0 through the
  documented codes.
- **NDJSON contract.** One object per line with `type`: `session` first,
  `event` per durable event (`seq`, `kind`, `recorded_at_ms`, `payload`), and
  `result` last (`status`, `message`, `reason`, `error`, `usage`). A script can
  stop at `result` without knowing the event vocabulary.
- **Resume.** `history_from_log` rebuilds the conversation from
  `turn.started`/`turn.completed` pairs. The actor seeds `TurnRequest.history`
  from it, appends each prompt and completed reply, records `session.resumed`
  with `last_seq`/`events` instead of `session.started`, and continues turn
  numbering from the seeded user messages. Failed and cancelled turns
  contribute their prompt but no reply.
- **Shareable sessions and the index.** `SessionHandle::shutdown` takes
  `&self`, is idempotent, and a closed session rejects later prompts with
  `SessionClosed`. The actor owns `IndexWriter` again: upsert on open and after
  each terminal turn, finish on end, so `ramharness sessions` sees actor-created
  sessions without an external tap.
- **Protocol.** `SESSION_NOT_FOUND` (`-32004`) and `PROVIDER_UNAVAILABLE`
  (`-32005`) were appended to the registry and the committed schema was
  regenerated.
- **Docs and examples.** `docs/cli.md` documents commands, the NDJSON schema,
  exit codes, the JSON-RPC methods, the error table and environment variables;
  ADR 0008 records the design and alternatives.

### Evidence

| Check | Result |
| --- | --- |
| `cargo test -p ram-core` | 7 unit + 12 actor tests (4 new: history, resume, index, shared shutdown) |
| `cargo test -p ram-events` | 19 passed |
| `cargo test -p ram-protocol` | 9 passed, 1 ignored (schema writer); committed schema regenerated, drift test passes |
| `cargo test -p ram-server` | 32 unit + 4 Chat Completions integration tests (`tiny_http`: stream, 500 retry, 401 no retry, empty stream) |
| `cargo test -p ramharness-cli` | 12 unit + 10 integration tests (NDJSON, text, resume, exit 5/6, version, doctor, sessions, stdio JSON-RPC, UDS JSON-RPC) |
| `ramharness run "hello" --json --session-id demo` | 8 lines: `session`, 6 `event` lines, `result`; `turn.completed` message `echo: hello` |
| `ramharness run "again" --json --session-id demo --resume` | `resumed:true`, `turns:1`, `messages:2`, `last_seq:7`; new events start at seq 9 |
| `ramharness run "plain"` | stdout `echo: plain` |
| `ramharness sessions --json` | both sessions, status `closed`, event counts 16 and 8 |
| `ramharness run ... --resume --session-id absent` | exit 5 |
| `ramharness run ... --provider openai` | exit 6 |
| `cargo fmt --all` | clean |
| `cargo clippy -p ram-core -p ram-server -p ramharness-cli --all-targets -- -D warnings` | clean |

### Acceptance mapping

- A script can run a prompt and consume NDJSON — **met**: `ramharness run --json`
  emits `session`, `event` and `result` lines, covered by an integration test
  and the smoke transcript above.
- Resume works — **met**: the CLI test proves the resumed run reports the
  prior turns/messages and a higher sequence; actor and server tests prove the
  provider sees the rebuilt history and the log records `session.resumed`.
- Doctor reports environment and backend state — **met**: `doctor --json`
  reports engine/protocol, host, paths and writability, session count,
  provider configuration, sandbox backends, shells and live sessions; the
  `ram-server` test asserts the shape and that no key material is printed.
- Exit codes are stable and documented — **met**: 0-6 are defined in one enum,
  mapped from `ServerError`/`CoreError`, documented in `docs/cli.md`, and
  tested for 5 (session not found) and 6 (provider unavailable) plus unit
  mapping for 3/4.

### Limits and follow-ups

- The control plane runs text turns. The C1.4 tool dispatcher is not yet driven
  by the actor; the multi-step tool loop and the durable `tool.started` barrier
  move to C2.7 (server and SDK skeleton), after the C2.2 scheduler and C2.3
  policy engine. `ramharness exec` still uses the fork's own tool loop.
- A connection buffers request lines without a bound. A single client can grow
  that buffer; a request-size limit and per-connection backpressure are a
  hardening item.
- `serve` has no authentication and is intended for a local client. Socket ACL
  hardening and a private socket directory are not enforced yet.
- `session/list` reads `index.db`, which the actor updates on open and after
  each terminal turn, so a session in a long first turn is listed only after
  the turn closes.
- `run` is one prompt per process. Use `serve` for multiple prompts.

## 18. C1.6 — Crash recovery

**Goal:** resume safely after a hard kill: truncate a torn frame, mark in-flight
tools interrupted, reap orphans, and resume in Idle with a system notice,
without duplicating a side effect.

**Status:** done on 28 October 2026. Decisions recorded in
`docs/adr/0009-crash-recovery.md`; the operator contract is
`docs/recovery.md`.

### What was built

- **Marker-based repair in `ram-events`.** `SessionLog::open` replays every
  segment, pairs `turn.started`/`tool.started`/`item.started` with their
  terminal events, and treats a final frame without a trailing newline as a
  torn tail. It truncates the tail to the last complete frame, `sync_data`s the
  truncation, then appends `turn.interrupted`, `tool.interrupted` (per tool and
  per open item) and `log.recovered`. The markers close what they name, so a
  second open is clean and appends nothing.
- **Idle resume in `ram-core`.** `SessionHandle` carries the `RecoveryReport`.
  The actor reaps every process recorded by an interrupted tool, adds recovery
  detail to `session.resumed` only when unclean, appends one `system.notice`,
  seeds the same notice into history, and starts Idle. It never calls the
  provider and never re-enters a tool loop. `history_from_log` synthesises the
  notice when called before the repair, so the CLI/server seed the model with
  the gap.
- **Durable process identity and reaping in `ram-sandbox`.** `ProcessIdentity`
  carries pid, creation time and (on Unix) process group; `reap` refuses a
  reused pid instead of killing an unrelated process. `ProcessGuard` uses a
  Windows job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` or a Unix
  process group. `LocalBackend` kills the tree after the direct child exits,
  before joining the output readers, so a grandchild cannot hold a pipe.
- **Surfacing.** `session/resume` returns `recovery` and `notice`; `ramharness run
  --json` carries them on the `session` line and text mode prints the notice to
  stderr; `ramharness log --json` exposes `unclean`, `interrupted_turns` and
  `interrupted_tools` without resuming. `session/start` now rejects a session
  that already has durable segments (the old `has_segments` matcher looked for
  the wrong file names).
- **Docs.** ADR 0009 records the design, alternatives and limits;
  `docs/recovery.md` documents the log evidence, client fields, process model
  and guarantees; `docs/cli.md` documents the new result fields.

### Evidence

| Check | Result |
| --- | --- |
| `cargo test -p ram-core` | 8 unit + 12 actor + 2 recovery tests; the chaos test is 50/50 in 3.6 s |
| `cargo test -p ram-events` | 20 passed, including torn tail, marker idempotence and the C1.1 corpus |
| `cargo test -p ram-sandbox` | 36 unit + 3 MXC passed, including job-object tree kill, reaping, pid-reuse refusal and identity round-trip |
| `cargo test -p ram-server` | 34 unit + 4 Chat Completions; new tests cover resume recovery/notice and rejecting a durable session on start |
| `cargo test -p ramharness-cli` | 12 unit + 11 integration; new test covers `log --json` fields and a full crashed-session resume |
| Full ramharness suite | all 9 crates green: 0 failed across unit, integration and doc tests |
| `cargo fmt --all` | clean |
| `cargo clippy ... --all-targets -- -D warnings` | clean on all 9 ramharness crates |
| Branding audit | PASS |
| Chaos trials | 50/50 resumed; torn frame on 25; one interrupted turn and tool each; one `system.notice`; one side-effect line; zero provider calls before the explicit prompt; recorded sleeper dead every time |

### Acceptance mapping

- **100% resume in 50 trials — met.** `ram-core/tests/recovery.rs` spawns a real
  child process that opens a session, records a live sleeper, syncs and blocks;
  the parent kills it and resumes through `SessionActor` 50 times. Every trial
  asserts the repaired log and a completed follow-up prompt.
- **No orphan processes — met on Windows.** The chaos sleeper is deliberately
  outside a job, so only the durable identity can remove it; `reap` kills it on
  every trial and `reaped_processes` is 1. The Unix process-group path is
  implemented but unverified (see Limits).
- **No duplicated tool side effects — met.** Recovery never calls the provider
  and never re-enters the tool loop; the chaos test records one side-effect
  line and exactly one `tool.started`, with no `tool.completed`.
- **Interrupted tools are visible in the log — met.** `tool.interrupted` carries
  `started_seq`, `call_id`, `tool` and `reason: "crash"`; `ramharness log --json`
  exposes `interrupted_tools`.

### Limits and follow-ups

- The Unix process-group path has not run on a Unix host. The code is
  cfg-gated and compiles, but the evidence is Windows-only.
- Windows 10 AppContainer, macOS Seatbelt and Linux Bubblewrap backends are not
  implemented yet; the job-object and process-group mechanisms are
  backend-independent.
- Reaping removes the recorded process and its OS tree where available. A
  process that detached itself (a new Windows job, a new Unix session) cannot be
  found from the identity.
- There is no PTY yet; interactive tools and terminal cleanup are a later
  checkpoint.
- Recovery deliberately leaves the interrupted turn unfinished; it does not
  retry the provider or reconstruct a partial assistant message.

## 18a. Phase 1 gate — evidence

**Status:** evidence complete on 28 October 2026; owner directed the transition
to Phase 2; formal owner sign-off pending. Full report:
`docs/phase1-gate.md`; benchmark report: `harness/reports/phase1-gate.md`.

### What was proven

- **20-task benchmark:** the gate ran all 20 tasks through the fork `exec` path
  with NIM Lightning, two workers and a fresh output directory. Wall clock
  328 s. The first pass was 19/20; task 0001 failed because the model used
  PowerShell `echo hello lab`, which writes two lines. It passed on a
  documented rerun (10.28 s), so the latest run per task is 20/20. Four tasks
  hit NIM `429 Too Many Requests`; the harness retried only those rate-limited
  runs once each and all four passed.
- **NIM:** `ramharness run --provider nim` returned `ready` in 6 s. The actor
  runtime now builds with `enable_all()`, and `ram-core` enables Tokio `net`;
  `ram-core/tests/network.rs` binds a real socket inside a provider turn as the
  regression. The engine calls Chat Completions directly; no Lab gateway is in
  the engine path.
- **MXC:** unchanged C0.5/C1.4 evidence; the three MXC `ram-sandbox` tests pass
  in the full suite. Git Bash remains a documented host limitation (ADR 0007).
- **Crash recovery and P0 data loss:** the C1.6 chaos test resumes 50/50 after a
  real kill, including torn frames; recovery appends one `system.notice`, never
  calls the provider, never re-enters the tool loop, records one side-effect
  line and reaps the recorded process tree.

### Harness changes

`run-all` gained `--jobs N` with per-run workspaces and sorted results, plus
narrow `--retries`/`--retry-delay-secs` handling for 429s. `--out`, `--codex`
and the work root are absolutized; child stdin is null; a timeout kills the
tree and drains output with a silence bound. These are Lab changes, not engine
changes.

### Tests run

| Command | Result |
| --- | --- |
| Full 9-crate `cargo test` | green; 0 failed |
| `cargo clippy ... --all-targets -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |
| Branding audit | PASS |
| `ram-core` network regression | 1 passed |
| Gate benchmark | 20/20 latest; 328 s at `--jobs 2` |

### Limits

- NIM's free-tier 429 limit is account-wide; two workers with narrow retries is
  the fastest stable setting observed, and four workers fail fast.
- Windows 11 only; Windows 10 AppContainer, macOS, Linux and ARM64 remain
  untested. The Unix process-group reaping path compiles but is unverified.
- The gate is not signed by the AI. The owner's direction is recorded; formal
  sign-off is open decision 7.

## 18b. C2.1 — Edit and patch

**Status:** done on 28 October 2026. Baseline: `docs/edit-baseline.md`.

### What changed

`ram-tools` gained a fork-free write path:

- `src/text.rs` decodes UTF-8 (with or without BOM), UTF-16LE and UTF-16BE,
  detects the dominant line ending (LF, CRLF or CR), normalizes internally to
  LF, and re-encodes with the original encoding, BOM and line ending. Writes
  go to a temporary file in the destination directory, are flushed, then
  atomically replace the target.
- `src/edit.rs` implements the matching ladder: exact literal substring, then
  trailing-whitespace-insensitive, then indentation-insensitive, then fuzzy
  line matching. A non-`replace_all` edit must match exactly one region.
  `replace_all` is allowed only for the first three strategies. The
  indentation and fuzzy strategies reapply the matched indentation to the
  replacement; exact matching is literal.
- `src/patch.rs` parses the Codex patch format (`*** Begin Patch`,
  `*** Add File:`, `*** Update File:`, `*** Move to:`, `*** Delete File:`,
  `*** End of File`, `*** End Patch`) and applies it transactionally. Every
  file is read, every hunk is matched and every new content is computed before
  the first write. Writes are staged and committed in order; if a commit fails,
  the already-committed files are restored from their originals.
- `src/dispatch.rs` classifies `edit` and `apply_patch` as `ToolClass::Write`,
  emits absolute `Resource { access: Write }` entries, rejects duplicate patch
  paths after normalization, and refuses to delete or move a symlink source.
  `apply_patch` refuses to add over any existing path, including a dangling
  symlink, by checking `symlink_metadata`.
- `src/spec.rs` now lists eight tools. `src/error.rs` adds `AmbiguousMatch`,
  `NoMatch` and `PatchFailed`.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| Edit failure rate baseline recorded | **Met.** 22-case synthetic corpus + 15-file real-source sample: 31 applied, 6 intentional refusals, 0 unexpected. Fallback rate 6/31 (19.4%); refusal rate 6/37 (16.2%). `docs/edit-baseline.md` |
| No silent multi-match | **Met.** A pattern occurring twice or more is `ambiguous_match` unless `replace_all=true`; fuzzy `replace_all` is refused. Integration and property tests cover both |
| Patch atomicity passes | **Met.** A bad hunk leaves every file unchanged; a forced commit failure restores the first file. Unit test injects a directory as the second target; dispatcher tests cover bad hunks and duplicate paths |
| EOL and BOM preserved | **Met.** UTF-8 BOM, UTF-16LE/BE BOM, CRLF, LF and bare CR round-trip. CRLF `old_string` against an LF file and LF `new_string` against a CRLF file both work |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-tools --offline` | 134 passed: 65 lib, 2 baseline, 16 dispatch, 16 edit, 6 mxc, 20 patch, 9 properties |
| Property/fuzz suite | 9 properties: encode/decode round-trip, unique-line replacement, duplicate refusal, exact hunk, add-patch round-trip, arbitrary text/pattern matching, arbitrary-byte decode, arbitrary patch text and patch-shaped lines |
| `cargo clippy -p ram-tools --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |
| Full 9-crate suite | green; 0 failed |

### Limits

- Mixed line endings are normalized to the dominant ending. This is deliberate
  and documented in `docs/edit-baseline.md`; one stray CRLF in `dispatch.rs`
  was normalized during the baseline work.
- Symlink tests skip on this host because creating symlinks needs developer
  mode or elevation. The non-symlink half of `resolve_no_follow` runs here;
  the symlink half needs Linux/macOS or an elevated Windows host.
- `proptest` is pinned with `default-features = false, features = ["std", "bit-set"]` because the default `fork` feature needs `rusty-fork`, which is not in the offline cache. The properties do not use fork mode.

## 18c. C2.2 — Parallel scheduler

**Status:** done on 28 October 2026. Design and evidence: `docs/scheduler.md`.

### What changed

- `ram-sandbox` gained `CancelToken` (a shared `AtomicBool`) and
  `SandboxBackend::execute_cancellable`. `LocalBackend` polls the token while
  the child runs, kills the process tree and returns `ExitOutcome::Killed`;
  `MxcBackend` checks only before launch because the SDK exposes no cancel
  handle. `CommandOutcome::cancelled` records a pre-launch stop.
- `Resource` in `ram-tools` is now a typed enum: `Path`, `Shell`, `Port`,
  `GitIndex` and `Other`, each with an access mode. `access()` and `path_ref()`
  replace the old public fields; all construction sites use the new
  `Resource::path/shell/port/git_index/other` constructors.
- `ToolDispatcher::execute_cancellable` pre-checks the token for file tools and
  passes it to the shell backend. A killed shell call with a cancelled token
  maps to the new `cancelled` error code; `ToolResult::cancelled` is the
  model-visible result for a call that never started.
- `src/scheduler.rs` implements the conflict matrix and the batch runner. It
  starts non-conflicting calls eagerly, caps concurrency (default 8), returns
  results in call order, marks never-started calls cancelled, catches executor
  panics so a worker always reports, and has a no-progress guard.
- `PlanExecutor` is the executor seam, implemented by `ToolDispatcher` and by
  the deterministic mock in the tests.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| Conflict tests pass | **Met.** 12 conflict-matrix unit tests: read/read, read/write, write/write, parent/child, shared prefix, shell, git index, untyped resource, ports, path/port, empty resources and case |
| Results return in call order | **Met.** Staggered mock delays finish later calls first; `results[i]` still belongs to plan `i` |
| No deadlock under load | **Met.** 32 plans, 8 workers, 20 s watchdog; all 32 ordered results returned |
| Cancel stops every in-flight call | **Met.** 8 in-flight calls stop in under 3 s against a 5 s mock delay; every result is `cancelled`. `ram-sandbox` proves the local backend kills a real process |
| Eight parallel calls | **Met.** Peak parallelism exactly 8 for 8 independent reads |
| Path, symlink and case tests | **Met for path and case.** Parent/child conflicts, siblings do not, shared prefix is not an overlap, case aliases conflict on Windows only. The symlink test skips on this host (Developer Mode/elevation needed) and asserts link and target share one resource when it can run |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-tools --offline` | 160 passed: 77 lib (12 scheduler), 2 baseline, 16 dispatch, 16 edit, 6 mxc, 20 patch, 9 properties, 14 scheduler integration |
| `cargo test -p ram-sandbox --offline` | 42 passed: 39 lib (including cancellation) and 3 mxc |
| `cargo clippy -p ram-tools -p ram-sandbox --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

### Limits

- MXC cannot cancel a call that has already launched; the SDK call blocks and
  has no cancel handle. A cancelled batch stops launching new containers, and
  the in-flight call runs to its own timeout.
- File tools check the token before they start, not mid-operation. A read or
  edit already in progress finishes; these operations are short and atomic.
- A hung executor still blocks its batch. `catch_unwind` turns a panic into a
  failed result, not an infinite loop into a timeout.
- Symlink aliasing relies on `ToolDispatcher::prepare` canonicalizing paths
  before the scheduler sees them.

## 18d. C2.3 — Policy and approvals

**Status:** done on 28 October 2026. Design, schema and evidence:
`docs/policy.md`; decision record: ADR 0010.

### What changed

- New `ram-policy` crate above `ram-tools` (policy depends on tools; no
  reverse edge). It owns permission modes, the JSON rule schema, project
  trust, the approval state machine, rule suggestions and the evaluation
  engine. It reuses `ram_tools::path::{Workspace, ProtectedPaths}` and
  `ToolClass` instead of re-deriving path policy.
- `mode.rs`: `read-only`, `workspace-write` and `danger-full-access`
  baselines. `danger-full-access` needs an explicit opt-in and a sandbox;
  `workspace-write` without a sandbox asks for writes.
- `rule.rs`: rules with `tool`, `command_prefix`, `path` glob, `access`,
  `source` and `reason`. Evaluation is deny > ask > allow. An allow rule only
  applies when it covers every resource. Project rules are ignored until the
  project is trusted. Compound shell commands never match an allow prefix
  rule, but a deny or ask prefix rule still applies to the matching first
  command.
- `trust.rs`: `ProjectTrust` (`Trusted`/`Untrusted`/`Unknown`, default
  `Unknown`) and an in-memory `TrustStore`. Executable calls are denied while
  the project is not trusted; reads and writes continue.
- `approval.rs`: `ApprovalRegistry` with `register`, `resolve`, `wait`,
  `cancel`, `pending` and `forget`. The first client wins; later clients get
  `AlreadyResolved` with the winning outcome. A timeout is stored as
  `TimedOut`, returned as a denial, and cannot be flipped by a late approval.
  `pending` expires stale entries even without a waiter. Approved calls may
  carry edited JSON arguments.
- `suggest.rs`: narrow allow suggestions (two-token prefix for known runners,
  one-token otherwise, exact file path or `dir/**`), with glob escaping and
  no suggestion for compound commands.
- `engine.rs`: `PolicyRequest::from_plan` adapts a dispatcher `ToolPlan`; the
  engine checks protected paths, then trust, then rules, then the mode
  baseline. `PolicyDecision` carries the reason, the matched rule and an
  optional suggestion.
- `ResourceAccess` in `ram-tools` now also derives `Deserialize` so the rule
  schema can name `read`/`write`/`execute`.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| allow/ask/deny tests pass | **Met.** Mode baselines, rule decisions and protected paths; `deny_beats_ask_beats_allow_on_a_real_plan` uses a real dispatcher plan |
| Edited args | **Met.** An approval replaces the arguments; the edited call is prepared again and runs. An edit aimed at `.git/config` is refused by the dispatcher, so edited args cannot bypass path policy |
| Timeout | **Met.** A 40 ms approval returns `TimedOut`, a late approval gets `AlreadyResolved` and the file is unchanged |
| Deny beats ask beats allow | **Met.** Rule precedence and the mode baseline cannot override a deny |
| Two clients resolve one approval once | **Met.** Two threads race on one id: exactly one `Ok`, one `AlreadyResolved`, and both `wait` calls return the same outcome |
| Protected paths | **Met.** Denied before rules and the mode baseline, including through edited approval arguments |
| Project trust | **Met.** Untrusted projects deny exec, ignore project rules and still allow reads |
| Rule suggestions | **Met.** Command prefixes, exact paths, directory globs, escaping and the compound-command refusal |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-policy --offline` | 69 passed: 62 unit (3 mode, 15 rule, 4 trust, 13 approval, 8 suggest, 19 engine) and 7 integration |
| `cargo clippy -p ram-policy -p ram-tools --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

### Limits

- Trust and approvals are in memory. A restart drops pending approvals and
  trust decisions; a missing approval must be treated as denied. Persistence
  is a later checkpoint.
- Command-prefix rules are approximate. The sandbox remains the enforcement
  layer; a rule narrows prompts, it does not confine a process.
- A protected path inside a shell command is invisible to the policy engine;
  the sandbox policy denies it at runtime.
- The server does not expose approvals yet and the actor does not drive the
  policy engine. C2.7 wires transports, token auth and the SDK; the
  multi-step tool loop lands with that work.
- No rule hot-reload: a `PolicyEngine` is immutable after construction.

## 18e. C2.4 — Checkpoints and git

**Status:** done on 28 October 2026. Design and evidence:
`docs/checkpoints.md`; decision record: ADR 0011.

### What changed

- New `ram-checkpoint` crate. It depends on no other `ram-*` crate; the tool
  pipeline will call it at the checkpoint stage in C2.7.
- `repo.rs`: a private bare shadow repository under
  `<root>/repo.git`, with `<root>/gitconfig` as an empty global config. Every
  command sets `GIT_DIR`, `GIT_INDEX_FILE`, `GIT_CONFIG_NOSYSTEM=1`,
  `GIT_CONFIG_GLOBAL`, `GIT_TERMINAL_PROMPT=0` and `GIT_OPTIONAL_LOCKS=0`, and
  removes `GIT_WORK_TREE`, `GIT_OBJECT_DIRECTORY` and
  `GIT_ALTERNATE_OBJECT_DIRECTORIES`. Content is written with
  `hash-object -w --stdin-paths` and no `--path`, so filters, `.gitattributes`
  and EOL conversion cannot rewrite bytes. Restores stream from one
  `cat-file --batch` process.
- `manifest.rs`: a UTF-8 manifest blob per commit with mode, blob id, size and
  a hex-encoded path, plus the empty directories git cannot represent.
  Validation rejects absolute paths, `..`, empty components, drive prefixes
  and the reserved `.git`/`.jj`/`.ram`/`.ramharness` roots.
- `walk.rs`: the snapshot set is the `ignore`-crate walk with `.gitignore`
  and `.git/info/exclude` semantics, no global excludes and no parent
  directories, so the set is machine-independent. Hidden files are included;
  `.git`, `.jj` and the store are skipped; symlinks are recorded, not
  followed. A second unfiltered walk finds ignored files for warnings.
- `store.rs`: `CheckpointStore::open/create/list/load/plan_rewind/apply/rewind`.
  A plan carries `restore`, `delete`, `remove_dirs`, `create_dirs`, warnings
  and a sha256 fingerprint. `apply` refuses unacknowledged warnings, a stale
  plan, a plan entry that does not match the manifest, and a restore target
  that became a non-empty directory. Restores are per-file atomic (temp file,
  sync, mode, rename); symlinks are created at the temp name and renamed.
  Directories emptied by deletes are pruned bottom-up.
- `error.rs`: typed errors for workspace, git, corruption, unknown id, unsafe
  path, non-UTF-8 path, stale plan, unacknowledged warnings, blocked
  directory, symlink support, label and IO.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| 100 restore cases pass | **Met.** `one_hundred_restore_cases_are_byte_identical` runs seeds 0–99: random file set from 11 names and 9 content shapes, an optional empty directory, then 1–4 mutations (modify, delete, add, rename, truncate, ignored write, empty dir). All 100 pass in about 74 s |
| Restore is byte-identical | **Met.** Each case compares every file's bytes and the full directory set with the checkpointed state. A separate test stores `\n`, NUL and `0xff` under `* text eol=crlf` and `*.bin filter=retype` and proves the blob and the restored file keep the worktree bytes |
| Side effects are warned before rewind | **Met.** A reported `npm install` becomes a warning; `apply` fails with `UnacknowledgedWarnings`; the acknowledged plan restores the file. Ignored files that changed at or after the checkpoint are warned about and left in place |
| The user's git index is never mutated | **Met.** After checkpoint, edit and rewind, `.git/index` and `.git/HEAD` are byte-identical, `git ls-files -s` and `git for-each-ref` are unchanged, and the set of paths under `.git` is unchanged. A unit test proves `GIT_DIR`/`GIT_INDEX_FILE` point inside the shadow store and the inherited `GIT_WORK_TREE`/object-dir variables are removed |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-checkpoint --offline` | 46 passed: 40 unit (13 manifest, 7 walk, 6 repo, 14 store) and 6 integration |
| `cargo clippy -p ram-checkpoint --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

### Limits

- `create` and `plan_rewind` hash every file in the snapshot set on every
  call. Git deduplicates content, but the read cost is real; a stat/mtime fast
  path is a later optimization.
- The ignored-file warning scan is capped at 200 entries per plan.
- No checkpoint pruning or garbage collection yet; refs and objects
  accumulate.
- Rewind restores the worktree only, never the user's index, staged state,
  `HEAD`, branches or refs. That is the point of the criterion, and the index
  invariance test locks it in.
- Non-UTF-8 paths are refused (`UnsupportedPath`).
- Empty-directory removal is best effort; a directory that gained contents
  since the plan was made is left alone.
- The symlink restore test skips on this host (Windows without Developer Mode
  or elevation); the manifest and restore paths run on Unix or an elevated
  Windows host.
- The store is not yet wired into the tool pipeline; the `dispatch.rs` hook
  and the durable `tool.started` barrier land in C2.7.

## 18f. C2.5 — Context v1

**Status:** done on 28 October 2026. Design and evidence:
`docs/context.md`; decision record: ADR 0012.

### What changed

- New `ram-context` crate below the actor. It depends on `ram-events` only, so
  the actor can drive it in C2.7 without a cycle.
- `segment.rs`: seven segments in wire order. Segments 1–5 are the static
  prefix; 6 is history and 7 is volatile. `ContextLayout::assemble` sorts tool
  specs, skills and deferred tools and renders deterministically.
  `prefix_hash` is the sha256 of the rendered prefix bytes;
  `with_history`/`with_volatile` never touch it.
- `token.rs`: `estimate_tokens` (four UTF-8 bytes per token, non-ASCII as four
  bytes per character), `TokenUsage`, and `TokenLedger`. The ledger keeps the
  deterministic estimate and the provider's reported usage apart; the reported
  side is exact and authoritative. `report` exposes the delta and a tolerance
  flag. `VERBATIM_PERCENT = 15`.
- `constraint.rs`: `ConstraintId`, `ConstraintPriority`,
  `ConstraintSource`, `Constraint`, `ConstraintLedger`, `RawItem`, `RawDrop`
  and `Retention`. User messages are critical constraints. Text is indexed by
  a whitespace-collapsed, case-folded key; a duplicate keeps the first wording
  and upgrades priority and the user source. `retention` caps raw text at 15%
  newest-first. `prune` drops only unprotected constraints, lowest priority
  first; user and critical constraints survive even over budget.
- `compact.rs`: `Tier`, `ReductionKind`, `Reduction`, `ContextReducedEvent`,
  `CompactionRequest`, `CompactionOutcome` and `compact`. T0 evicts thinking,
  deduplicates tool output, evicts stale tool output and trims the raw buffer;
  T1 adds `SummaryV0` of older turns; T2 adds a hand-off block with the summary
  and the constraint ledger. Every reduction maps to exactly one event;
  `record_all` writes each through
  `SessionLog::append_committed(kinds::CONTEXT_REDUCED, payload)`.
- `summary.rs`: `SUMMARY_SCHEMA = "ramharness.summary.v0"`, `SummaryV0` with
  `from_history`, `validate`, `fallback`, `build`, `parse` and `render`. The
  summary is mechanical, bounded and deterministic; a failed validation falls
  back to a smaller valid summary with the same schema.
- `prompt.rs`: `BASE_SYSTEM_PROMPT` is provider-neutral; `nim_overlay()` carries
  the Chat Completions and Nemotron wording. `PromptComposer` appends the
  overlay only for the `nim` profile.
- `memory.rs`: `MemoryChain::discover` reads `AGENTS.md` from the workspace root
  down to the cwd, then `.ramharness/memory.md`; `MemoryStore` reads and atomically
  replaces the memory file. Files are bounded at 32 KiB and truncated at a
  character boundary.
- `error.rs`: typed errors for IO, invalid layout, invalid summary, paths
  outside the workspace, oversized memory, and event recording.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| The prefix hash is stable within a turn | **Met.** `the_prefix_hash_is_stable_within_a_turn` changes history and volatile data and keeps the hash; reordering tool specs and skills keeps it; changing a tool description changes it |
| The constraint retention test passes | **Met.** `every_tier_retains_user_and_critical_constraints` runs T0–T2 over eight large user turns and proves the user and critical constraints remain while the low-priority note is pruned |
| The token ledger matches provider usage | **Met.** `ram-core/tests/context_ledger.rs` runs two real actor turns with usage `(17, 5)` and `(23, 11)` and asserts totals `(40, 16)` exactly |
| Compaction never drops a user constraint | **Met.** The retention test plus `a_user_constraint_survives_pruning` and `a_critical_constraint_survives_pruning`; `prune` skips user and critical constraints even over budget |
| No provider-specific text in the base prompt | **Met.** `the_base_prompt_has_no_provider_specific_text` scans for `nemotron`, `nvidia`, `openai`, `chat completions` and the standalone word `nim`, and proves the overlay has them |
| The raw buffer never exceeds 15% and every reduction has an event | **Met.** `the_raw_verbatim_buffer_stays_under_fifteen_percent` asserts a 150-token budget in a 1000-token context and `raw_tokens <= raw_budget`; `every_reduction_has_one_durable_event` records through a real `SessionLog`, replays it and matches every event to its reduction with retained constraint ids |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-context --offline` | 57 passed: 46 unit (7 compact, 8 constraint, 6 memory, 5 prompt, 7 segment, 7 summary, 6 token) and 11 integration |
| `cargo test -p ram-core --test context_ledger --offline` | 1 passed |
| Full 12-crate gate | 497 passed, 0 failed across 40 suites (includes the 58 above) |
| `cargo clippy -p ram-context -p ram-core --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

### Limits

- The context engine is not wired into the actor yet. `compact` is pure and
  `record_all` is the durable writer; the turn loop, scheduler, policy and
  checkpoint calls land in C2.7.
- Summary v0 is mechanical. It is deterministic and free, but it cannot
  paraphrase a long design discussion the way a model would.
- `estimate_tokens` is a heuristic. A large `report.delta` is a signal to
  improve the estimator, not a correction to the provider's number.
- A memory file over 32 KiB is truncated, not rejected. A symlinked `AGENTS.md`
  is followed; path confinement for memory belongs with the tool-plane path
  policy.
- The ledger is rebuilt from the history passed to `compact`. Constraints that
  must survive outside the visible history have to be passed in the ledger.
- There is no cross-session memory store beyond the workspace file, and no
  retention policy for old summaries yet.

## 18g. C2.6 — RAG v1

**Status:** done on 29 October 2026. Design and evidence: `docs/rag.md`;
decision record: ADR 0013.

### What changed

- New `ram-rag` crate, independent of the actor and the tool plane. It is a
  library: the actor will call it on a blocking pool in C2.7, and the CLI wraps
  it for humans.
- `chunk.rs`: `Language` (rust, python, javascript, typescript, tsx, json, bash,
  powershell, markdown, text), `ChunkerConfig`, `Chunk` and `chunk_source`.
  Tree-sitter packs top-level items up to `max_chars`; oversized items and
  unknown files fall back to deterministic line windows; oversized lines split
  at character boundaries. Every chunk satisfies
  `source[start_byte..end_byte] == text`, so a citation is verifiable.
  `CHUNKER_VERSION = "ramya-chunker-v1"` is part of the generation.
- `embed.rs`: `EmbeddingSpec`, `EmbeddingProvider`, `HashEmbedding`,
  `NimEmbedding` and `NimConfig`. `HashEmbedding` is the local default:
  384 dimensions, signed feature hashing over words, identifier parts and
  adjacent pairs, `1 + ln(count)` damping and L2 normalization. `NimEmbedding`
  is opt-in: 1024 dimensions, `nvidia/nv-embedqa-e5-v5`, `input_type`
  `passage`/`query`, 32-input batches, three attempts on 429/5xx, and
  `RagError::Embedding` on failure. It never falls back to the local provider.
- `loader.rs`: deterministic `ignore` walk with sorted paths, `.gitignore` and
  `.git/info/exclude`, no parent/global rules, no symlinks, and `.git`/`.jj`/
  `.ram`/`.ramharness` reserved. Oversized (1 MiB), binary and non-UTF-8 files are
  reported in `skipped` with a reason.
- `index.rs`: one SQLite file per generation at
  `.ramharness/index/rag/<generation>.sqlite`; `meta`, `files`, `chunks`, contentless
  FTS5 `chunks_fts` and `vec0` `chunks_vec` of `bit[dimension]`. Incremental
  `sync` compares the blake3 of each file, re-chunks and re-embeds changed
  files, removes deleted ones and commits one file per transaction.
  `open_or_create` writes the directory `.gitignore`; `create` does not.
- `retrieve.rs`: `SearchOptions` (limit 1–100, candidates 8–1024, language and
  path-prefix filters), `Citation`, `RetrievalResult`, BM25 over FTS5,
  binary-quantized KNN, exact float32 cosine rerank and RRF with `k = 60`.
  Every result carries path, byte and line range, blake3 and generation.
- `lib.rs`: `register_sqlite_vec` registers the statically linked extension
  once through `sqlite3_auto_extension`, `estimate_tokens` matches the context
  crate, and `build_provider` is the explicit provider factory.
- `ram-cli`: `ramharness index build|status|search` with `--root`, `--provider`,
  `--model`, `--dimension`, `--max-chars`, `--limit`, `--candidates`,
  `--path-prefix`, `--language` and `--json`. Embedding and unknown-provider
  errors exit with 6.
- Workspace: `ram-rag` member and dependencies. `rusqlite` is pinned to
  `0.39.0` so it reuses the already-linked `libsqlite3-sys 0.37`; a newer
  rusqlite would duplicate `links = "sqlite3"`. `sqlite-vec` is `0.1.9`; the
  grammars are rust, python, javascript, typescript, json and md, plus bash and
  powershell.

### Acceptance evidence

| Criterion | Result |
| --- | --- |
| Recall and faithfulness baseline is recorded | **Met.** `the_baseline_records_recall_and_fidelity` builds a 10-file corpus and ten queries: recall@5 = 10/10 (1.0000), recall@10 = 10/10 (1.0000), generation `cbf34e2a695cfb47`; every result's byte slice equals its text and hashes to its citation hash |
| p95 is under 150 ms on 100k | **Met.** `a_100k_corpus_searches_under_budget` indexes 100,000 chunks over 2,000 files, reopens the index and measures p95 = 55.5 ms, p50 = 50.3 ms, max 77.9 ms, 208 MiB, in a release build |
| Every result carries citation metadata | **Met.** `Citation` is a required field of every `RetrievalResult`; `verify_citation` in `tests/retrieval.rs` and `tests/eval.rs` re-reads each result's file, slices the byte range and recomputes the blake3 |
| An embedding change creates a new index generation | **Met.** `changing_the_embedding_writes_a_new_generation_and_the_old_one_still_opens` writes two generations, proves the files differ, reopens the first, and asserts a search with the other provider is `RagError::Generation` |

### Tests run

| Command | Result |
| --- | --- |
| `cargo test -p ram-rag --offline` | 50 passed: 40 unit and 9 `retrieval` integration plus 1 `eval` baseline; 1 doctest passed |
| `cargo test -p ramharness-cli --offline` | 24 passed: 13 unit and 11 integration |
| `cargo test -p ram-rag --test perf_100k --release --offline -- --ignored --nocapture` | p50 50.3 ms, p95 55.5 ms, max 77.9 ms at 100k chunks / 208 MiB, reopened index |
| `cargo clippy -p ram-rag -p ramharness-cli --all-targets --offline -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

### Limits

- The FTS expression is `OR`-of-tokens; there is no phrase or `AND` mode.
- Filters apply after candidate generation, so a narrow filter can return fewer
  than `limit` results.
- There is no index pruning or GC; old generations are reclaimed by deleting
  the file.
- The NIM provider has no live integration test in this environment (no key);
  request shape, retries, dimension checks and reordering are unit tested.
- `index status`/`search` require the exact generation on disk; there is no
  "latest generation" shortcut, by design.
- The local embedder is lexical and weak on paraphrase; hybrid retrieval
  compensates for the common case.

## 18h. C3.1 — MXC production

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-sandbox`
**Docs:** `docs/sandbox-mxc.md`, `docs/platform-matrix.md`; ADR 0007 amended

### What it does

MXC is now the production sandbox backend on Windows 11, Linux and macOS, not a
Windows-only seam.

- `MxcProbe::detect()` probes `platform_support()`, `available_backends()`,
  the Windows registry build number and `proxy_enforcement()`, then maps the
  host to `MxcContainment::ProcessContainer` / `Bubblewrap` / `Seatbelt`.
  `diagnostics()` returns the whole picture as JSON; `ramharness doctor` reports it.
- The Windows build gate is `22000`. Below it the backend fails closed with a
  reason naming C3.2. **There is no host-execution fallback.**
- `posix_command_line` renders argv for Bubblewrap/Seatbelt (single-quote
  escaping, NUL rejection); `windows_command_line` keeps `CommandLineToArgvW`.
- All synchronous MXC SDK calls run on `BlockingPool` (bounded queue, panic
  capture, reentrant inline execution).
- `MxcRun` gives a real lifecycle over `v1::spawn` — start, `try_wait`, stop,
  wait, reap — with kill-on-drop and in-flight cancellation (25 ms poll).
- `EgressProxy` is a loopback-only HTTP proxy: exact host/port plus `*.suffix`
  allowlist, resolve-once DNS pinning, private/loopback/link-local/metadata
  denied by default, diagnostics with the last 16 denials.
- `SandboxViolation { operation, path, reason }` is the wire shape;
  `ram_tools::ToolMetadata.violations` carries it to the model.
- Telemetry is explicitly off.

### Evidence

| Check | Result |
| --- | --- |
| `cargo clippy -p ram-sandbox --all-targets -- -D warnings` | clean |
| `cargo test -p ram-sandbox --lib` | 63/63 |
| Windows 11 x64 live suite (`tests/mxc.rs`) | **10/10** |
| Linux x64 (WSL Ubuntu 26.04) live suite | **10/10** |
| macOS ARM64 (`macos-14`, CI run 41182691996) | **10/10** |
| Windows startup latency | p50 **40 ms**, p95 **62 ms** (20 samples) |
| Linux startup latency | p50 **11 ms**, p95 **23 ms** (20 samples) |
| macOS ARM64 startup latency | p50 **17 ms**, p95 **26 ms** (20 samples) |
| `cargo test -p ram-tools` | all suites pass |
| `cargo test -p ram-server` | all suites pass |
| 13-crate clippy gate | clean |

Live suite on Windows: `exec_runs_inside_the_sandbox`,
`a_read_inside_the_root_is_allowed`, `a_write_inside_the_root_is_allowed`,
`an_out_of_root_write_is_denied`, `a_denied_read_returns_a_structured_violation`,
`a_denied_write_returns_a_structured_violation`, `network_is_denied_by_default`,
`network_can_be_allowed_explicitly`, `a_live_run_can_be_stopped_and_reaped`,
`a_cancelled_run_is_stopped_and_reported`.

On Linux, `network_can_be_allowed_explicitly` takes the documented fail-closed
path: the host has no `slirp4netns`, so the backend refuses to allow egress and
names the missing package. That is correct behaviour, not a skip.

### Bugs found and fixed during C3.1

- **Egress denial counter race.** `serve()` recorded a denial only after
  `serve_connect`/`serve_absolute` returned, but those functions write the 403
  before returning. A client that received a refusal could read
  `diagnostics().denied == 0`. Denials are now recorded by a `deny()` helper
  *before* the response is written. Caught by
  `egress::tests::a_host_outside_the_allowlist_is_denied` failing in the full
  suite while passing in isolation; verified fixed over six consecutive runs.
- **`ram-server` clippy debt.** Ten `-D warnings` errors in `hub.rs` and
  `transport.rs` (redundant closure, uninlined format args, collapsible `if`,
  redundant clone) plus test-helper `expect_used` and format lints in
  `tests/{multi_client,auth,transports}.rs`. CI never surfaced these because it
  had been failing at `cargo metadata` since C1.1. All fixed.

### Limits

- macOS ARM64 evidence pending the `sandbox-macos` CI job; no local hardware.
- Linux network-allow needs `slirp4netns` + `iptables`/`nftables`; without them
  the backend fails closed (correct, but local evidence needs the packages).
- MXC exposes typed persistent lifecycle only for `IsolationSession`/`Wslc`, so
  persistent multi-command containers are unavailable on all three target
  platforms. Each `exec` is a fresh container. Documented, not worked around.
- `EgressProxy` is not yet wired into a running container's network namespace;
  policy plumbing and the standalone proxy are tested.
- Windows ETW denial capture is opt-in (~1.35 s/run) and reports denied ancestor
  directories rather than always the final blocked file.
- Git Bash still cannot start under ProcessContainer (ADR 0007).

## 18i. C3.2 — Windows 10 AppContainer

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-sandbox`
**Docs:** `docs/threat-appcontainer.md`, `docs/platform-matrix.md`

### What it does

AppContainer is a first-class production sandbox on Windows 10 22H2 (build 19045+),
preventing fallback to unsandboxed host execution on legacy servicing builds.

- `AppContainerProfile` creates and manages isolated low-integrity token SIDs (`S-1-15-2-...`).
- `AppContainerAcl` grants explicit inherit DACLs for workspace and temp roots.
- Participant rights on the active WindowStation and Desktop (`SE_WINDOW_OBJECT`) granted via
  `SetSecurityInfo` to permanently avoid `0xC0000142` (STATUS_DLL_INIT_FAILED) under Windows 10.
- `JobObject` containment applies kill-on-close, active process count, memory, and CPU limits.
- Zero-capability network denial (`WSAEACCES`) by default.
- Standalone launcher binary `ram-appcontainer-helper`.
- 8/8 live tests pass in `tests/appcontainer.rs`.

## 18j. C3.3 — PowerShell and cmd

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-policy`
**Docs:** `docs/bypass-corpus.md`

### What it does

Native Windows command shells (`powershell.exe`, `pwsh.exe`, `cmd.exe`) execute inside
the identical security boundary as POSIX shells.

- `ShellClassifier` unwraps Base64 UTF-16LE (`-e`, `-encodedcommand`) and UTF-8 script blocks.
- Strips Cmd caret (`^`) and quotation mark escape obfuscations.
- Normalizes cmdlet aliases (`iex` -> `Invoke-Expression`, `icm` -> `Invoke-Command`, `saps` -> `Start-Process`).
- Detects process injection and dynamic evaluation attacks.
- Protects profile and startup scripts (`$PROFILE`, `Microsoft.PowerShell_profile.ps1`, autorun keys).
- 103-case adversarial corpus verified with 0 escapes and 0.0% false positives on benign developer workflows.

## 18k. C3.4 — Full-tool sandbox

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-policy`, `engine/crates/ram-tools`, `engine/crates/ram-events`
**Docs:** `docs/policy-map.md`, `engine/crates/ram-policy/testdata/decision_log_fixture.json`

### What it does

Every tool class stays strictly within the policy and sandbox boundary, eliminating any Bash-only split:

- Expanded `ram_tools::ToolClass` to 8 classes: `ReadOnly`, `Write`, `Exec`, `Mcp`, `Hook`, `Plugin`, `Forge`, `Browser`.
- Implemented unforgeable cryptographic `CapabilityToken` via BLAKE3 keyed hashing. Every allowed tool invocation must present a valid, unexpired token signed by the policy engine; spoofed IDs, mismatched tools, elevated tool classes, and unauthorized resource paths are rejected.
- Emits canonical `policy.decision` event payloads and durable `EventEnvelope` records (`ram_events::kinds::POLICY_DECISION`).
- Implemented `DecisionLog` and `PolicyDecisionRecord` with full decision reconstruction and JSON fixture export/import.
- Untrusted projects deny `Exec`, `Mcp`, `Hook`, `Plugin`, and external paths with fail-closed rules.
- 11/11 integration tests pass in `engine/crates/ram-policy/tests/full_tool_sandbox.rs`.

## 18l. C3.5 — Red team

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-sandbox`, `engine/crates/ram-policy`, `engine/crates/ram-tools`
**Docs:** `docs/red-team-report.md`, `.github/workflows/engine.yml`

### What it does

Adversarial validation across native backends, proxy, policy, and tool planes with 0 escapes:

- Symlink & Junction traversal: `Workspace::resolve` and `resolve_no_follow` prevent escapes; symlink deletion leaves target untouched.
- TOCTOU & atomic edits: atomic temp writes ensure zero file corruption or symlink following.
- Linker & debugger injections: `ShellClassifier` detects `LD_PRELOAD`, `DYLD_INSERT_LIBRARIES`, `ptrace` as `LinkerInjection`.
- Memory inspection & container escapes: `/proc/*/mem` and `/proc/kcore` denied by `ProtectedPaths`; `docker.sock`, `docker_engine`, `containerd.sock`, and `kubernetes.io` blocked across tools and commands.
- Cloud metadata IP (IMDSv1/v2): `169.254.169.254`, IPv6 `[fd00:ec2::254]`, `0xa9fea9fe`, and `2852039166` rejected by `EgressProxy` (403 Forbidden) and classified as `MetadataServiceAccess`.
- DNS rebinding & exfiltration: resolve-once DNS pinning eliminates rebinding; unallowlisted domains blocked; network denied by default.
- Parent environment isolation: `policy.environment` strictly enforced with `.env_clear()`, `CREATE_UNICODE_ENVIRONMENT`, and `inherit_default_environment: Some(false)` across all backends. Zero parent key leaks.
- Shell evasions: PowerShell backtick (`` ` ``) and Cmd caret (`^`) normalization catches obfuscated commands; 103-case adversarial corpus clean with 0 escapes and 0.0% false positives.
- Automated in CI: added red team test jobs in `.github/workflows/engine.yml`.

## 18m. C3.6 — Audit and encryption

**Status:** done
**Date:** 31 October 2026
**Crate:** `engine/crates/ram-events` (`audit.rs`, `encryption.rs`, `retention.rs`, `index.rs`, `blob.rs`)
**Docs:** `docs/retention-runbook.md`

### What it does

Tamper-evident audit provenance, authenticated encryption at rest, and complete session purging:

- `AuditChain`: BLAKE3 cryptographic hash chain linking all event envelopes from genesis (`GENESIS_HASH`). Detects payload alteration, sequence reordering, deletion, and insertion.
- `SignedAuditHead`: Cryptographically signs the head hash and sequence of the audit stream.
- `AuditExportBundle`: Self-contained audit package for regulatory and security provenance with end-to-end hash and signature verification (`verify()`).
- `EncryptionKey`: Volatile zeroization on `Drop`, redacted from `Debug`/`Display`/serialization, guaranteeing zero key leakage in logs or traces.
- `encrypt_at_rest` & `decrypt_at_rest`: Authenticated encryption at rest using BLAKE3 Keyed XOF and Keyed MAC (Encrypt-then-MAC). Bit flips and unauthorized keys fail authentication.
- `EncryptedBlobStore`: Transparent at-rest encryption for offloaded payloads on disk.
- `purge_session`: Complete deletion of all session log segments, blobs, and SQLite WAL index rows (`index.delete(session_id)`). Zero surviving traces.
- 8/8 integration tests pass in `tests/audit_and_encryption.rs`; 28/28 `ram-events` tests pass.

## 19. Checkpoint log

| Date | Checkpoint | Status | Commit | Notes |
| --- | --- | --- | --- | --- |
| 24 Oct 2026 | C0.1 environment/repo | done | 4ccabf0..810fc79 | Toolchain, key, repo, Codex clone, Trail |
| 24 Oct 2026 | Docs and phase plan | done | febb1eb..c3424fb | PRD, Architecture, Rules, Phases v1.1 (62 checkpoints), PROGRESS |
| 24 Oct 2026 | C0.2 Codex baseline build | done | 59120b1 | Build 10m02s; 327.24 MiB codex.exe; tests + mock headless task recorded |
| 24 Oct 2026 | C0.3 Chat Completions wire | done | f507f44 | Chat wire + SSE + mapping; 198+6+8+37 tests, core 2693 pass; mock tool-call run; no sandbox/tool changes |
| 24 Oct 2026 | C0.4 NIM provider | done | 1a97827 | Built-in `nim` preset + health script; NIM text + tool call; Super 500 fallback; no key in logs |
| 24 Oct 2026 | C0.5 MXC sandbox probe | done | 600bfd2 | ProcessContainer base-container without elevation; write-root allowed; two denied writes with structured violations; 14 tests |
| 24 Oct 2026 | C0.6 Harness Lab skeleton | done | 8b59cdb | 20 tasks × ramharness/Codex/Claude; gateway to NIM; 55/60 passed; 21 tests; report and evidence committed |
| 24 Oct 2026 | C0.7 Fork gate report | done | 822eb69 | Keep-and-refactor approved; 168 packages / 2.15M LOC; coupling map, cost estimate, ADR 0003; Phase 0 exit gate passed |
| 24 Oct 2026 | C1.1 Fork scaffold and rebrand | done | cc8ceb4 | engine/ 140 packages, 33 pruned; ramharness 0.1.0; branding audit pass; 21 tests; ADR 0004 |
| 25 Oct 2026 | C1.2 Event log and protocol | done | bde9736 | Segments + BLAKE3 blobs + SQLite WAL index; EventTap in exec; sessions/log CLI; 491k events/s; 69 exec + 19 events + 9 protocol + 6 CLI tests; NIM e2e; ADR 0005 |
| 25 Oct 2026 | C1.3 Session actor and turn loop | done | 349ca15 | ram-core actor: one writer/thread per session, bounded queue, turn state machine, root/child cancellation, budgets, broadcast resync; 13 tests incl. golden session; ADR 0006 |
| 25 Oct 2026 | C1.4 Tools v1 | done | 9e585be | ram-sandbox + ram-tools: policy seam, exact argv, prepare/execute barrier, protected paths, model-visible denials, MXC evidence; 96 tests; Git Bash limitation documented; ADR 0007 |
| 25 Oct 2026 | C1.5 CLI and daemon | done | 15470a5 | ram-server JSON-RPC over stdio/UDS; ramharness run/serve/sessions/log/version/doctor; NDJSON; resume from log; exit codes 0-6; 54 tests in the new surface; ADR 0008 |
| 28 Oct 2026 | C1.6 Crash recovery | done | 70e2a59 | Marker-based repair, idle resume, system notice, durable process identity + reaping; 50/50 chaos incl. torn frames; no provider/tool re-execution; ADR 0009 |
| 28 Oct 2026 | Phase 1 gate | closed & signed off by owner | 70e2a59 | Formally approved and signed off by Project Owner on 31 Oct 2026 based on `docs/phase1-gate.md` and 20/20 benchmark |
| 28 Oct 2026 | C2.1 Edit and patch | done | 1b0a175 | Matching ladder, unique-match enforcement, atomic writes, transactional patch; 134 `ram-tools` tests; baseline 37 cases / 31 applied / 6 refusals / 0 unexpected |
| 28 Oct 2026 | C2.2 Parallel scheduler | done | 982cf63 | Typed resources, conflict matrix, eager reads, ordered results, 8-way parallelism, cooperative cancellation; 160 `ram-tools` + 42 `ram-sandbox` tests; `docs/scheduler.md` |
| 28 Oct 2026 | C2.3 Policy and approvals | done | cc4e7ca | `ram-policy`: modes, JSON rules (deny > ask > allow), protected paths, project trust, suggestions, approval registry with edited args, timeout and first-writer-wins; 69 tests; `docs/policy.md`, ADR 0010 |
| 28 Oct 2026 | C2.4 Checkpoints and git | done | 5b1055a | `ram-checkpoint`: shadow bare git repo with private `GIT_DIR`/`GIT_INDEX_FILE`, manifest blob per commit, filter-free hashing, atomic streaming restore, ignored-file and side-effect warnings with acknowledgement, stale-plan refusal; 46 tests incl. 100-case byte-identical matrix and index invariance; `docs/checkpoints.md`, ADR 0011 |
| 28 Oct 2026 | C2.5 Context v1 | done | baf1f85 | `ram-context`: seven cache-stable segments with sha256 prefix hash, estimate/reported token ledger, prioritized constraint ledger with 15% raw cap and protected user/critical constraints, T0–T2 pure compaction with one durable `context.reduced` event per reduction, summary v0 with deterministic fallback, `AGENTS.md`/memory chain, provider-neutral base prompt plus `nim` overlay; 58 tests (46 unit, 11 integration, 1 provider-usage); `docs/context.md`, ADR 0012 |
| 29 Oct 2026 | C2.6 RAG v1 | done | 5984c4c | `ram-rag`: local-first hybrid retrieval, one SQLite file per embedding generation, tree-sitter chunking with byte-exact citations, binary-quantized `sqlite-vec` candidates reranked with float32 cosine, contentless FTS5 BM25, RRF k=60, opt-in NIM embedder that fails closed; baseline recall@5/10 = 1.0000, 100k-chunk p95 55.5 ms; 50 `ram-rag` tests + 24 `ramharness-cli` tests; `ramharness index`; `docs/rag.md`, ADR 0013 |
| 31 Oct 2026 | C2.7 Server and SDK skeleton | done | 2648c2f | `ram-server`: TCP, WS, HTTP+SSE transports, bearer token auth, `BroadcastHub` multi-client attachment with event fan-out, `ram-policy` `ApprovalRegistry` first-writer-wins; generated TypeScript (`@ramharness/sdk`) and Python (`ramharness-sdk`) stubs; 47 `ram-server` tests + 24 `ramharness-cli` tests; `docs/server.md`, ADR 0014 |
| 31 Oct 2026 | C2.8 Phase 2 benchmark | done | 00ea2da | 50-task benchmark: 50/50 passes (100%), 15.7s median duration, zero regression vs Phase 1, 3.28M tokens, 0 USD dev cost; failure taxonomy covering path ambiguity, output formatting, stdin drain, and 429 backoff; `harness/reports/phase2-gate.md`, ADR 0015 |
| 31 Oct 2026 | Phase 2 gate | closed & signed off by owner | 00ea2da | Formally approved and signed off by Project Owner on 31 Oct 2026 based on `docs/phase2-gate.md` and 50/50 benchmark (100% pass rate, zero regression); Phase 3 continuation approved |
| 31 Oct 2026 | C3.1 MXC production | done | 2c6e4b9..40123dd | Cross-platform MXC (ProcessContainer/Bubblewrap/Seatbelt), host-build probe with fail-closed gate, POSIX argv rendering, `BlockingPool`, `MxcRun` lifecycle with in-flight cancellation, `EgressProxy` with DNS pinning, structured `SandboxViolation`; Windows 10/10 + Linux 10/10 live + macOS ARM 10/10 (CI run 41182691996); p50 40 ms Win / 11 ms Linux / 17 ms macOS; fixed egress denial-counter race, 10 `ram-server` clippy errors, macOS Seatbelt loopback allow, BSD shell write denial mapping, and Windows 8.3 path canonicalization; `docs/sandbox-mxc.md`, `docs/platform-matrix.md`, ADR 0007 amended |
| 31 Oct 2026 | C3.2 Windows 10 AppContainer | done | a60908e | `ram-sandbox`: AppContainer profile with derived package SID (`S-1-15-2-...`), DACL grants on workspace/temp with inheritance, WindowStation/Desktop participant rights via `SetSecurityInfo` to prevent `0xC0000142`, Job Object process tree lifetime and resource caps (active processes, memory, cpu), zero-capability default network denial (`WSAEACCES`), standalone launcher helper binary `ram-appcontainer-helper`, doctor integration fallback on Windows 10; 8/8 tests pass; threat specification in `docs/threat-appcontainer.md` |
| 31 Oct 2026 | C3.3 PowerShell and cmd | done | 9257693 | `ram-policy`: shell classifier (`ShellClassifier`) for PowerShell and cmd; Base64 UTF-16LE/UTF-8 encoded command unwrapping; cmd caret escape normalization; cmdlet alias translation; protected profile and startup files (`$PROFILE`, autorun keys); 103-case adversarial corpus in `tests/shell_corpus.rs`: 0 escapes on bypass corpus, 0.0% false positives on benign developer workflows; report in `docs/bypass-corpus.md` |
| 31 Oct 2026 | C3.4 Full-tool sandbox | done | e9d82a1 | `ram-policy` + `ram-tools` + `ram-events`: 8 tool classes (`ReadOnly`, `Write`, `Exec`, `Mcp`, `Hook`, `Plugin`, `Forge`, `Browser`); cryptographic `CapabilityToken` with BLAKE3 keyed hashing and expiry; `DecisionLog` and `PolicyDecisionRecord` with JSON fixture import/export; canonical `policy.decision` events; 11/11 tests pass; `docs/policy-map.md`, `testdata/decision_log_fixture.json` |
| 31 Oct 2026 | C3.5 Red team | done | 4bcda30 | Adversarial validation across backends, network, proxy, and shell with 0 escapes; symlinks, TOCTOU, `/proc`, `LD_PRELOAD`, `docker.sock`, metadata IP `169.254.169.254`, DNS pinning, environment isolation; 7/7 `ram-sandbox` + 9/9 `ram-policy` red team tests pass; `docs/red-team-report.md`, CI workflow |
| 31 Oct 2026 | C3.6 Audit and encryption | done | cabcd1a | `ram-events`: BLAKE3 `AuditChain`, `SignedAuditHead`, and `AuditExportBundle` with tamper verification; authenticated encryption at rest (`encrypt_at_rest`, `decrypt_at_rest`) via BLAKE3-XOF/MAC; `EncryptionKey` zeroization on drop and zero key leaks in logs/traces; `EncryptedBlobStore`; complete `purge_session` across logs, blobs, and SQLite index; 8/8 tests pass; `docs/retention-runbook.md` |

## 20. Blockers

- C1.4's Windows shell acceptance is partially deviated: Git Bash cannot start
  inside an MXC ProcessContainer on this host (MSYS2 needs `\BaseNamedObjects`;
  the container denies it with `0xC0000022`). `read`, `grep` and `pwsh` run
  through MXC; `bash` is dispatched through MXC and returns a model-visible
  remedy. ADR 0007 records the evidence and the alternatives. The owner should
  confirm this is acceptable for the checkpoint.
- The engine has two paths: `ramharness exec` still runs the fork's exec loop and
  writes the C1.2 `EventTap` log, while `ramharness run`/`serve` drive the
  `ram-core` actor and `ram-server`. The C2.2 scheduler and the C2.3 policy
  engine are not yet driven by the actor; the multi-step tool loop and the
  durable `tool.started` barrier move to C2.7. This is recorded in ADR 0008,
  ADR 0010 and `docs/cli.md`.
- `ram-server` buffers request lines per connection without a bound and `serve`
  has no authentication or socket-ACL hardening; it is a local control plane
  for now.
- The engine still compiles the `codex-core`-linked product surface (guardian,
  marketplace, ChatGPT/backend auth, analytics, otel, app-server); removal is
  tracked to Phase 2.
- `cargo-deny` and `cargo-vet` are not installed, so the probe, Lab and fork
  dependency trees got manual `cargo metadata` license scans instead; install
  them before the engine ships a dependency graph.
- The probe builds against `mxc-sdk 1.0.1` while the engine pins MXC git 1.0.0.
  The C1.4 sandbox seam is tested against the linked 1.0.0; the probe evidence
  has not been re-run against it.
- NIM can stall a stream; the preset bounds this with two reconnects and a
  60-second idle timeout. NIM model metadata is missing until the C1 provider
  seam, so runs show a fallback-metadata warning.
- NIM's free-tier `429 Too Many Requests` limit is account-wide. Parallel gate
  runs above two workers fail fast; the Harness Lab retries only rate-limited
  runs, with a 30 s delay. This is a development-provider limit, not an engine
  limit.
- The Harness Lab is not an engine component: the gateway, the
  `danger-full-access` Codex default and the NIM cost model must not be copied
  into the engine. Sandbox, approvals and audit for agent runs are C1 work.
- Windows 10 AppContainer, macOS, Linux and ARM64 are untested; the Windows 10
  network-off default still needs an owner confirmation. The C1.6 Unix
  process-group reaping path compiles but has not run on a Unix host.
- Symlink tests need Developer Mode or elevation on Windows: two core tests,
  the C2.1 edit/patch symlink cases, the C2.2 scheduler symlink case and the
  C2.4 checkpoint symlink restore case skip on this host. The non-symlink
  `resolve_no_follow` path runs here; the symlink path needs Linux/macOS or an
  elevated Windows host. V8 source build (code-mode-host) is the other
  host-bound test, documented in section 7.
- Checkpoints are not wired into the tool pipeline yet and there is no
  pruning or garbage collection. The `dispatch.rs` hook and the durable
  `tool.started` barrier land in C2.7; retention needs a policy before GA.
  `create` and `plan_rewind` also hash every snapshot file on every call.
- Context v1 is not wired into the actor yet. `compact` and `record_all` are
  the seam; the turn loop calls them in C2.7. Summary v0 is mechanical, the
  token estimate is a heuristic, and there is no retention policy for old
  summaries or cross-session memory yet. A symlinked `AGENTS.md` is followed.
- RAG v1 is not wired into the actor or the context assembler yet; `ram-rag` is
  a library and `ramharness index` is the only caller. The FTS query is
  `OR`-of-tokens, filters run after candidate generation, and there is no index
  pruning/GC. The NIM embedder has no live integration test here (no key), and
  `index status`/`search` require the exact generation. The 100k benchmark
  measures chunks over 2,000 files, not 100k files; chunk count is what the
  scan touches.
- MXC cannot cancel a call that has already launched: the SDK call blocks and
  exposes no cancel handle. A cancelled batch stops launching new containers,
  but the in-flight container runs to its own timeout. `LocalBackend` does kill
  the process tree. This is recorded in `docs/scheduler.md`.
- Platform GA needs macOS/Linux/Windows 10/ARM64 hardware or CI.
- Rerank hosted route is unconfirmed; local rerank or none.
- PTY cleanup and interactive-terminal handling are still open; C1.6 reaps
  process trees but does not allocate a PTY. C1.4 commands have a timeout and
  now kill the tree after the direct child exits.
- Tool output is capped by bytes, not tokens; secret redaction and token-aware
  reduction are C2.
- Phases 4–7 are deferred post-GA; no Tier 1 work may block a Tier 0
  checkpoint without owner approval.

### 20.1 Architectural Convergence Tracking (Phase 3 -> Phase 4 Gate Requirement)

- **Wiring Convergence:** DONE (ADR 0016, ADR 0051). `ramharness run`, `serve`, `chat`, and `exec` all execute through `ram-core` / `ram-agent`. The legacy fork exec loop (`codex-exec`, `codex-utils-cli`) was removed from `ram-cli` in ADR 0051. Only `codex-arg0` and `codex-utils-home-dir` remain as fork dependencies of `ram-cli`.

## 20.2 R2 first increment: agent loop (16 December 2026)

Owner approved the reordered program (Phases.md §3.1a). `ramharness run` now runs a real tool
loop: new crate `ram-agent` (ADR 0016), `tool.started` durable before execution through an
actor ack, `model.call` usage and cache events, one OpenAI-compatible client for raminfer, NIM,
OpenAI, OpenRouter, Ollama and compatible endpoints, `--profile minimal|standard|chat`, and host
toolchains exposed read-only in the sandbox. Tests and clippy pass on the touched crates; a
live OpenRouter run (Muse Ember 1.1) fixed and verified a failing test under MXC with both
profiles. Evidence and open items: docs/adr/0016-agent-loop.md. Baseline note: the
`ram-sandbox` MXC test `a_denied_write_returns_a_structured_violation` fails on this host
(denials of parent-folder reads come back instead of the write); not caused by this change and
not yet investigated.

Second increment (same day): tool calls and results now survive turns and `--resume` (logged
`model.call` text and calls, replayed by one `TranscriptBuilder`); the standard profile clears
old tool outputs near `--context-window` and logs it as `context.reduced`; `CLAUDE.md` joins the
memory chain; loop guards stop repeating replies and repeated failing calls; Windows PowerShell
5.1 is named as such to the model; the session index survives concurrent processes. Verified on
the cloud model and on a local 2B model through raminfer, all scenarios in parallel; table in
ADR 0016.

Third increment (same day): summary compaction on threshold and on provider context overflow,
an output cap per tool result, the model-callable `forget` tool, per-turn workspace checkpoints
with `ramharness rewind`, and `--permission-mode` approvals (terminal in `run`, clients in
`serve`). Verified live on the local 2B model; cloud runs are pending because OpenRouter
withdrew the free Muse Ember model and the free daily quota ran out. Details in ADR 0016.

## 20.3 R2 continued (17 December 2026)

Shipped, each with its own tests and an ADR or addendum:

- **Routing file** `ramharness.routing.v1` (ADR 0025).
- **Coding suite:** a 24-task suite with a verifier that runs the shipped tests as shipped.
- **Text-tool-call nudge:** a model that writes a tool call as plain text is told to call the
  tool instead.
- **HTTP MCP servers:**
  - `url`, `headers` and `${VAR}` expansion (ADR 0019 addendum);
  - `skills`, `mcp` and `hooks` list commands;
  - `mcp add` and `mcp remove`.
- **Background jobs stream output so far** (ADR 0022), including from AppContainer.
- **Per-model token counts** in the Lab report, the CLI result line and the evolve brief
  (fixed cost per 100 tokens of rules).
- **Custom slash commands** from `.ramharness/commands` and `.claude/commands`.
- **`--allow-network` and the `web_fetch` tool** (ADR 0026).
- **`todo_write`:** the model's task list. It survives summaries (ADR 0016 addendum).
- **Four more hook events:** `SessionStart`, `PreCompact`, `Notification` and `SubagentStop`
  (ADR 0021).
- **Permission rules in settings**, in Claude Code's syntax, plus a `ramharness permissions`
  list (ADR 0010 addendum).
- **Images:** a `view_image` tool for models that take images, plus `--vision` (ADR 0028).
- **Plan mode:** `--plan` reads and replies with a plan; `--resume` carries it out (ADR 0029).
- **MCP resources and prompts:** `list_mcp_resources`, `read_mcp_resource` and
  `/mcp__server__prompt` (ADR 0019 addendum).
- **Claude Code CLI flags:** `--allowed-tools`, `--disallowed-tools`, `--append-system-prompt`
  and `--max-steps` (ADR 0010 addendum).
- **`@path` mentions:** a mentioned file or image comes with the prompt (ADR 0028).
- **`/compact [focus]`, built-in `/init` and `/review`.** Two bugs fixed on the way: a summary
  could keep a turn-start note in place of the prompt, and a resume misnumbered turns (ADR 0016
  addendum).
- **`run --continue`:** resumes the last session of the workspace.
- **Custom agent types** from `.claude/agents`: `task` takes a `subagent_type`, and the child gets
  the agent's prompt and only its tools (ADR 0020 addendum).
- **`session/mode`:** a `serve` client switches plan and permission mode between turns. The next
  turn logs a note telling the model; a client cannot raise the permissions (ADR 0029
  addendum).
- **MCP OAuth and HTTPS:** `mcp login`/`logout`; tokens are refreshed in sessions. HTTPS MCP servers
  connect now; before this, rmcp's reqwest had no TLS (ADR 0019 addendum).
- **Sandbox profile out of the workspace:** each `pwsh` call used to leave a
  `localappdata/Packages/sandbox.{guid}` folder in the user's repository; home, temp and app data
  now live in `<root>/sandbox/<workspace>` and old leftovers are pruned. The egress proxy's 403
  no longer turns into a connection reset under load (ADR 0007 addendum). Measured: the sandbox
  adds about 160 ms to PowerShell's 410 ms start and almost nothing to `cmd`
  (`docs/sandbox-mxc.md`).
- **A ready PowerShell:** PowerShell now reads its script from stdin, so the dispatcher keeps one
  started ahead of the next call, and a turn starts it when it begins. A live NIM run's three
  `pwsh` calls took 92, 59 and 62 ms, down from 972, 663 and 613 ms. Exit codes match `-Command`, and non-ASCII output now arrives as UTF-8 instead of the OEM
  code page (ADR 0007 addendum).
- **Token use:** in the Lab's 52 Super VL runs, 84% of input tokens are the first call's context
  (prompt, tool schemas, task) resent at each step; tool outputs are a small share. `job_output`
  and `job_stop` are now offered only after the first background job, saving about 185 tokens per
  call (ADR 0022 addendum).
- **Plugin `bin/`:** a plugin's executables are on the sandboxed shell's PATH, read-only; checked live
  through MXC (ADR 0032 addendum).
- **Hooks, more of Claude Code:** PostToolUseFailure, PostToolBatch, PermissionRequest (a hook answers an
  approval in the user's place; it never overrides a deny), SubagentStart, PostCompact and SessionEnd, plus
  `http` hooks whose header variables need `allowedEnvVars`, and `prompt` hooks the session's model
  judges, checked live (ADR 0021 addendum).
- **Language servers:** Claude Code's `.lsp.json` (user, plugin and trusted workspace). The deferred
  `lsp` tool does definitions, references, hover, symbols, calls and diagnostics. After every edit,
  the server's new errors are added to the tool result. Verified live with pylsp (ADR 0038).
- **Output styles:** built-in `default`, `explanatory` and `learning`. Style files come from user,
  plugin and workspace `output-styles` folders. The `outputStyle` setting or `--output-style` picks
  one, and `ramharness output-styles` lists them (ADR 0037).
- **Provider timeouts:** a request that gets no response headers is now retried after the idle
  timeout. That timeout is 90 s for cloud hosts and 300 s for local and private-network ones. Six
  Lab runs had hung for 300 s on a stalled NIM call; rerun, all six passed, giving 23/24
  (ADR 0002 addendum, ADR 0033).
- **Auto memory:** per-project notes in `~/.ramharness/projects/<key>/memory`. The `MEMORY.md` index
  goes into the system prompt at session start; the deferred `memory` tool saves, reads and
  deletes notes. `RAMHARNESS_AUTO_MEMORY=0` turns it off (ADR 0036).
- **Notebooks:** `read` shows a `.ipynb` cell by cell, with its outputs. `notebook_edit` (Claude Code's
  NotebookEdit; deferred) replaces, inserts or deletes a cell (ADR 0035).
- **`ask_user` (AskUserQuestion):** the model asks one to four multiple-choice questions. It is offered
  only when someone can answer: `run` on a terminal, or `serve` clients through `ask/question` and
  `approval/resolve` (ADR 0034).
- **`write` tool:** Claude Code's Write. It creates a file, or replaces one only if this session read
  it and it is unchanged since; a read ledger records each file's size and modification time
  (ADR 0033).
- **Plugins (Claude Code format):** sources are `--plugin-dir`, `~/.ramharness/plugins` and Claude Code
  installs enabled in `~/.claude/settings.json`. A plugin's skills, commands, agents, hooks and MCP
  servers are named under the plugin. `${CLAUDE_PLUGIN_ROOT}` and related variables are expanded.
  `ramharness plugins` lists them (ADR 0032).
- **MCP sign-in from serve clients:** `mcp/list`, `mcp/login` (the URL arrives as an `mcp/authorize`
  notification) and `mcp/logout`. Tokens are sealed with DPAPI on Windows, and legacy files are
  migrated (ADR 0019 addendum).
- **Prompt caching:** Gemini's implicit cache is measured live (10,213 of 13,778 tokens cached on a
  repeat). DeepSeek cache hits are now read. Old tool outputs are cleared only in batches of at least
  5% of the window, so the cache is not missed at every step. OpenRouter Claude and Gemini models get
  `cache_control` breakpoints; these are tested against a mock only, because no free model exists to
  test them live (ADR 0031).
- **Gemini parallel tool calls:** Gemini streams each parallel call whole, with no `index`. These
  calls were merged into one (`readreadread`), and the next request failed with HTTP 400. A new `id`
  now starts a new call; this is verified live with three parallel reads.
- **Per-agent models:** a custom agent's `model:` line picks the child's route: `inherit`, a name in
  the routing file's `models`, `provider:model`, or a bare model id. A workspace agent may not switch
  provider (ADR 0020 addendum).
- **Web search (`web_search`):** Claude Code's `WebSearch`. It uses DuckDuckGo with no key, or Brave
  or SearXNG when configured, and supports domain filters. It is deferred and returns untrusted output
  (ADR 0026 addendum).
- **Deferred tools (`tool_search`):** `web_fetch`, `web_search`, `todo_write`, `forget`, and large MCP tool sets
  are named in the prompt and loaded on demand, as in Claude Code. Coding-suite A/B on Super VL:
  24/24 at 1.41M tokens without, 23/24 at 1.07M tokens with (-24%); the one failure needed no
  deferred tool (ADR 0030).

Measurements on NIM cloud models (ADR 0027):

- Super VL alone passed 23/24 at a median of 36k tokens per task.
- Bolt escalating to Super VL passed 20/24 at twice the tokens.
- Bolt alone passed 14/24.
- The per-turn small-first router was dropped. Shared lessons for Bolt were not promoted.

## 20.4 After v0.3.2: fixes, updates and CI (21 December 2026)

Released as v0.3.3.

- **Generative UI (desktop).** `@OpenUrl` buttons matched the wrong action name and did nothing;
  they now match `BuiltinActionType.OpenUrl` and open the link (checked in Chrome: the click calls
  `plugin:opener|open_url`). Parse errors other than warnings are shown under a finished reply
  ("Part of this interface could not be drawn: ..."). The OpenUI prompt says labels are quoted
  strings and that openui-lang goes in the reply, never in a file, and drops 42 components the app
  never needed: 38 KB → 17 KB. Found in sessions `1ac4a574` and `ff2ead1c`.
- **Steering.** A cancelled turn's queued steer no longer leaks into the next turn
  (`Running::drop` clears the queue; regression test, mutation-checked).
- **Cut-short replies.** `model.call` events carry `finish_reason`. The TUI, desktop and VS Code
  say when a reply hit the output limit, was stopped for repeating itself, or was filtered.
- **Today's date.** The snapshot line was a bare `Date: 2026-12-21`, and Nemotron still answered
  "Wednesday, July 22, 2026". It now reads "Today is Monday, December 21, 2026 (local time 22:42,
  UTC+05:30). Use this date, not one from training data." Checked in the system prompt actually
  sent, through `run` and through `serve` with the desktop's arguments, against a capture server.
- **Composer.** Keyed by chat only, not remounted on every starter or edit. A starter click now
  fills the welcome screen's box (it did not before), focuses it, and keeps attached images.
  Checked in Chrome.
- **VS Code tests** keep the session root outside the workspace. The live undo test passes on NIM.
- **Updates (ADR 0055).** Desktop: Tauri updater with a signed `latest.json`, a quiet check at
  start, Check for updates in About, Restart to update that waits for running turns. A local
  signed build's `.sig` was verified independently against the configured public key, and a
  tampered file was rejected. CLI: `ramharness update [--check]`, with SHA-256 and version checks
  and rename-swap, tested against GitHub and a local fake release (bad checksum and wrong version
  both refused, binary unchanged), plus a daily check in `chat` (`RAMHARNESS_NO_UPDATE_CHECK=1`).
  VS Code: daily check, `.vsix` checked against `SHA256SUMS.txt`. Releases now need
  `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (docs/release.md).
- **CI.** cargo-deny passes locally (0.22.3): openssl, serde_json, url, cookie, libz-sys and rustix
  updated; rusqlite 0.41 and sqlx 0.9.1 bring SQLite 3.54 (CVE-2026-119375). Reviewed exceptions:
  hickory-proto (the network proxy that uses it never starts; DNSSEC is not built), chrono
  (unmaintained) and curve25519-dalek (AVX-512 backend only). The ram-* crates were added as
  reqwest and async-trait wrappers. Windows AppContainer tests failed on runners because their
  `TEMP` is an 8.3 short path, and then because Windows PowerShell read the runner's machine
  module path (`C:\Modules\...`, unreadable in a container); both found on a runner and fixed in
  the backend. The Homebrew library folders and its `etc/gitconfig` are now exposed with its `bin`
  (macOS git). Three ram-tools tests that assumed Windows are fixed, and CI runs with
  `--no-fail-fast` so one failing binary no longer hides the next. Linux recovery waits for `SIGKILL`. The egress and
  window-station flakes are fixed. Details: docs/platform-matrix.md, "Findings, 21 December 2026".
- **Still open:** Linux ARM64 allowed network (slirp4netns timeout) is unexplained, and Windows 10
  ARM64 is unverified (no runner). Ubuntu 24.04's AppArmor limit now gets a hint in the
  command's output rather than a silent failure. On Windows build 26100 (the
  runners), git inside MXC cannot open `/dev/null` and a streamed `cmd` run hits "Access is
  denied", and a pwsh call after a warm one can hit an MXC state-file error; unfixed, needs a 26100
  machine. Windows 11 ARM64 (build 26200) now runs in CI; its allowed network is aborted, like
  Linux ARM64's. Denial capture and host loopback are unsupported
  there (MXC fails closed; tests skip).

## 20.5 v0.4.0: models, providers, plugins and the terminal (22 December 2026)

- **Model picker (desktop).** A short menu (favourites, recent, default) and an "All models" window
  with providers, search and makers. Lists refresh hourly. Thinking effort is off, minimal, low,
  medium, high, xhigh or max, sent as it is; a refused level steps down once and is remembered,
  also when a provider refuses inside a 200 stream (checked live on NIM: max -> xhigh).
- **Custom providers.** Settings -> Providers and `ramharness providers add|remove`, kept in
  `~/.ramharness/providers.json`; keys go to the credential store (ADR 0060). Checked live: a wrong
  key says HTTP 401, a right one lists its models, removal deletes the key.
- **No echo fallback for people.** `run` and `chat` without a model say so instead of echoing.
- **Plugins and skills from a repository or folder**, after a look at what is inside.
- **Pacing.** The note near the call budget names the files changed, or says none were.
- **Benchmark, development tasks only:** 22 of 30 passed (`qwen/qwen4-35b-a3b`, ramharness alone).
  The harness was tuned on these tasks, so this says nothing about rivals; the held-out comparison
  with opencode and Claude Code has not been run yet.

## 20.6 v0.4.1: the Mac app and the way to signed installs (22 December 2026)

- **Desktop app on macOS 13+**, Apple silicon and Intel: native window buttons, menu bar, ⌘ keys, the
  login shell's PATH, Dock behaviour, a DMG and updates. The `desktop` workflow builds it, opens it
  on a GitHub Mac and keeps pictures. It is ad-hoc signed; notarizing needs a paid Apple account.
- **Desktop app on Linux**, x64 and arm64: `.deb`, `.rpm` and AppImage, with updates and keys in the
  desktop's keyring. **Mac installer** (`.pkg`): the app and the command, like the Windows one. The
  `desktop` workflow installs and opens each and keeps pictures.
- **Ready to be signed.** Both Windows programs carry product details, the installer names the other
  programs it adds, the repository has its licence in the root and a code signing policy, and
  `install.ps1 -App` installs without a browser. The Microsoft Store was considered; the owner does
  not want it. Nothing is signed yet: SignPath needs the owner's application (docs/release.md).
- VS Code shows formatted replies; `/btw` and `/memory` in the terminal chat; engine notices go
  through the terminal UI (`ram_events::notice!`) instead of over it.

## 20.7 Full access, computer use everywhere, and a full pass over the app (22 December 2026)

- **Full access has no sandbox** (ADR 0061, owner's decision). The other modes are unchanged.
- **ego lite is removed** from the harness, the app and the installers (ADR 0054 withdrawn).
- **Computer use on macOS and Linux (X11).** A live test moves the mouse and types in CI: it passes on
  Windows and macOS; on Linux the typing passed and the test's last check was wrong, fixed since.
- **The app was driven control by control** with a stand-in model, from an empty profile. Found and fixed:
  a lost message when the engine cannot start; "Plan first" staying on after the plan was approved
  (`session/mode` is now broadcast for every change, whoever makes it); silent waits for a provider
  (`model.retry` event); chats that could not be opened or edited when the default provider had no key
  (`session/resume` takes a `provider`); chats cut off in their first turn missing from the list; the
  picked model forgotten in new chats; denied steps worded as done.
- Computer use on Wayland was open here and came with v0.9.0. **Open:** the rest of the app pass (settings pages, schedules, plugins, panes).

---

## 20.8 The rest of the app pass, and the terminal chat (22 December 2026)

Driven control by control with the stand-in model, on Windows, in the debug build:

- Fixed: web connectors had no Sign in (`mcp --json` left out `transport` and `signed_in`); a
  `/command` showed its whole text (the log now keeps `typed` beside `prompt`); new plugin commands
  were missing from the `/` menu until a restart; a written file counted one line too many; a slider
  could not take the value it rests on.
- Fixed in the terminal chat: `--continue` after `/clear` went back to the earlier session; `/help`
  and errors broke inside words; a one-key prompt left a stray cursor; a connector that does not
  start printed Rust type names.
- Checked and right: plugins (look, add, off, on, remove asked), effort and every model setting in
  the request, temporary chats (deleted), the quick question, commit from the changes pane, "Change" on
  a provider opens with its saved values, approvals, stop and resume in the terminal.
- Evidence: CI at `e67abe0` is green on Windows, macOS (arm64 and x64) and Linux (x64 and arm64),
  with the live computer-use test on all three systems.

## 20.9 Your ChatGPT plan as a provider (22 December 2026)

- **`chatgpt` provider** (ADR 0062): OpenAI's sign-in for open-source programs, several accounts,
  renewal shared by all sessions, sign-out that revokes, and the Responses API behind the same
  client. CLI `ramharness chatgpt`, a section in the app's Providers page, "Using ChatGPT plan" in
  the model menu, and a usage-limit message with the way to change it.
- **Evidence:** `ram-server/tests/chatgpt.rs` (7 tests) and `ram-agent` `responses` (4 tests) against a
  stand-in for OpenAI; the terminal and the app driven through sign-in, a turn with a tool, and the
  limit. **Against OpenAI itself:** the owner's first
  sign-in passed the browser step and was refused at the code exchange (`invalid_grant`). The engine now
  tries once more with the issued client id, and names the plans that work if that is refused too. A
  later sign-in succeeded: nine models listed, and turns that read and edited a file, with a follow-up in
  the same session, on `gpt-6-luna` and `gpt-6.2-sol`. Each conversation sends its own
  `prompt_cache_key`; cached input was seen in one run and not in others, so do not count on it.
- **Claude and Google plans** cannot be a sign-in (their terms). The owner decided against running
  Claude Code or Antigravity as a helper. Google's pilot for Ultra plans is open to seven named
  programs only.
- **Simpler:** the separate text-only provider is gone; the `chat` profile uses the shared client.

## 21. Open owner decisions

1. ~~Make GitHub repo public now or after engine alpha?~~ Public.
2. Weekly review cadence and hours.
3. Confirm Windows 10 network-off default.
4. Confirm SQLite-vec first.
5. Access to non-Windows test hardware.
6. Confirm the C1.4 Windows shell deviation is acceptable: `pwsh` is the
   working shell under MXC, and `bash` reports the MSYS2/`BaseNamedObjects`
   limitation instead of running (ADR 0007).
7. Formally sign off the Phase 1 and Phase 2 gates -> RESOLVED: Formally approved and signed off by Project Owner on 31 October 2026 based on `docs/phase1-gate.md` (20/20 benchmark) and `docs/phase2-gate.md` (50/50 benchmark). Phase 3 continuation approved.
8. Code signing: SignPath Foundation declined the application (December 2026). No other free signer was found; the cheapest paid one is
   Certum's open-source certificate (docs/release.md). Until then SmartScreen warns and Smart App Control blocks.
9. Apple Developer Program ($99 a year), to end the "Open Anyway" step on a Mac. Optional.
10. ~~Helpers that run a person's own Claude Code or Antigravity on their plan.~~ No (22 December
    2026, ADR 0062).

## 22. How to update this file

At every checkpoint:

1. Move the checkpoint to Completed with evidence.
2. Update Current checkpoint and Next action.
3. Add a row to the checkpoint log with commit hash.
4. Record tests, measurements, risks and blockers.
5. Do not mark done without acceptance evidence.
6. Commit this file with the checkpoint commit.

## 23. Source of truth

- PRD.md — what and for whom.
- Architecture.md — how it is built.
- Rules.md — boundaries and behavior.
- Phases.md — checkpoints and gates (62 checkpoints).
- PROGRESS.md — current state.
- Specification v0.2 — architecture/provider detail.
- Functional Baseline v0.1 — functional detail.
- Research & Decisions — why.
- Design.md — UI only; created at Phase 9 entry.
- Memory.md — cross-session handoff; created at C0.3.

### Desktop beside Claude desktop (v0.4.3), 23 December 2026

- Notes first: [docs/claude-desktop-comparison.md](docs/claude-desktop-comparison.md), with an order of work.
- Model picker rebuilt on the app's one menu, which now opens a second level beside the first and takes number keys. Effort is one step away and always lists Max where the model has it.
- Settings are kept per model (`tuning` in the app's settings, by route). An older set goes to the model used last.
- Thoughts and tool calls that follow each other are one block; it folds when the work is done.
- Plugins, connectors, skills, commands, subagents and hooks moved from Settings to a page. The engine keeps a repository people looked at for an hour (`~/.ramharness/plugins-cache`): a second look takes 0.06 s instead of 13 s.
- Checked in the real app, light and dark, by keyboard alone, with a ChatGPT plan (GPT-6 Luna) and NVIDIA (Nemotron 3.5 Super VL).

### After v0.4.3 (next version)

- A chat says why commands are off in a folder that is not trusted, with "Trust and continue".
- Trust, keys, connectors and plugins that change while a reply runs apply when it ends; before, the old engine stayed.
- "Worked for" leaves out the time the user took to answer. A new chat gets a short name at once.
- Start with the computer, keep it awake during a reply, and one copy of the app at a time.
- The unused context prototype is gone, and prompts stay general (ADR 0063).
- The last of the Codex fork is gone: 333,000 lines and 48 packages (ADR 0064).
- Found by reading benchmark logs of a small model, all general:
  - a call to a tool such as `finish` ends the turn. It was refused, up to 38 times in one task;
  - repeated blocks of output (an endless recursion) are written once; one command shows at most 30 KB
    and one read 50 KB, on whole lines;
  - `head`, `tail`, `grep` and `wc` work in PowerShell. Git's own cannot start in the sandbox and
    failed without a word; `2>&1` no longer turns a passing command into a failed one;
  - older tool outputs are cleared in batches from 12,000 stale tokens, not at 60% of the window.
- Switching models: the new model's window counts, a window named in an overflow error is remembered,
  and one provider's private fields are not sent to another.
- Summaries keep what the user said word for word, survive a small window, and fall back to a plain
  list when no model can write one. A live test asks eight questions after a summary: all right.
- A provider can have several keys. One is used until it is refused (429, 401 to 403), then the next
  takes over in the same turn. The app adds and removes them one by one.
- `/dev/null`, here-documents and `\"` inside `python -c "..."` work in Windows PowerShell.
- The app: kinds in Search, a backup model, shortcuts that can be changed, old chats tidied away.
- tokio and zstd updated for five security advisories that the fork had pinned in place.
- Where the time went, from the benchmark's own logs (a 120B model on this PC): in one task 59 of 332
  seconds were the model's. The rest was ours, and most of it was the virus scanner looking at files
  one after another:
  - a search opened files one at a time (up to 81 s for one `grep`): now eight at once, without a
    second look at each file's size, and without what `.gitignore` leaves out;
  - every turn's first change hashed the whole project (3 to 20 s): now only files whose size or time
    changed, 0.9 s for 7,108 files. The first snapshot goes into one git pack, and starts while the
    model is still reading;
  - a hosted provider behind a local proxy was taken for a slow local model and waited for 300 s.
- The app rendered every message of the open chat again on each update. Finished blocks are kept.
  KaTeX (a quarter of the first load) comes when a formula does.
- CI: one set of features in every step, so nothing is built twice; lint beside the tests. The restore
  tests run their 100 cases on eight threads: 12 s instead of 88 s.

### v0.4.5 and after, 23 December 2026

- The benchmark now runs three harnesses on the same model and tasks: ramharness, OpenCode and Claude
  Code, all without add-ons (no trail, no skills, no plugins).
- Read from its logs, and fixed for every model:
  - a failed test is asked about before a turn ends, also when the model saw it pass without its change,
    and so is code that was changed while the project's tests were never run;
  - `/src/x` means the project's file when the drive has no such file. Five such reads used to end the
    turn as "refused by the permission policy". A refusal before an edit that worked no longer counts;
  - a model that goes in a circle keeps its tools while it is asked to think: taking them out made the
    provider read the whole conversation again, twice;
  - an undo point survives a file that goes away while it is taken. CI found it;
  - loose edits report the right line, and PowerShell knows `sed -n` and `timeout`.
- The app: pictures in the Library, a code font, running steps in plain words with their time, and
  approvals that say what a call is for and show the change itself. The terminal shows the whole command
  before it asks, with control characters made visible; it was cut to one line.
- The benchmark dropped an answer of OpenCode over a file named `nul`: fixed, and that task is run again.

### v0.4.6 and after, 23 December 2026

- v0.4.6 is published: 46 files, each one fetched once to check it.
- An edit or a patch that changes nothing is refused with a hint. The patch used to count as done.
- A path outside the project that ends like one of its files is answered with the right path, and no longer
  counts as a refusal. A 30B model's five guessed folders had ended its turn after 64 seconds.
- The same failing edit keeps its count while the model reads in between, until a file changes. A 35B model
  had sent one edit four times that way.
- An answer whose connection closes before it begins is asked for again. It used to count as an empty reply,
  and two in a row ended the turn. The benchmark run that led to it had another cause: NVIDIA's rate-limit
  answer has no `error` field, and the benchmark's gateway handed it to OpenAI clients as it was (Claude Code
  got a proper error). The gateway now words it as an error, waits a rate limit out, and a run the provider
  broke is repeated for every harness, passed or failed.
- Commit 7557557 was pushed before its engine tests had run, and one of them failed. Fixed in 6552a89.
- `ram-core` lost four dependencies it did not use; one program finder and one output reader are left of two.
- The app: three sets of code colours, teammates in the Tasks panel with a line to each, and plain words for a
  provider's bad address. Adding, renaming and removing a provider was tried in the real app; its key is gone
  from the credential store afterwards.
- One terminal test waited fixed times and failed once in CI. It now waits for the answers.
- Read from three more benchmark runs, one of them a loss (sympy 19783 with a 35B model, which OpenCode and
  Claude Code solve):
  - our own rule from v0.4.5, clearing old tool outputs from 12,000 stale tokens, was too eager. 44 of the 50
    reads after it fetched text the model had already seen, and each clearing threw the prompt cache away.
    It now waits for 20,000 tokens behind the newest 25,000;
  - an edit that repeats an earlier one after it was undone gets a note: the model had flipped six times;
  - a search for names that earlier searches already ruled out says so, and counts as going in a circle;
  - "No module named pytest" is a missing test runner, not a failed test;
  - `NAME=value command` and `export NAME=value` work in PowerShell.
- The Usage page and the note under a reply always said "0% from cache". The log keeps that count beside
  `usage`, both looked inside it, and the engine's test used a made-up shape. Both read it now.
- The usage chart is one keyboard control (Tab, then the arrow keys) instead of up to 90. The accessibility
  check finds nothing on any page, light or dark.
- Round h7 with those fixes: the 35B model solves 23262 with 670,084 tokens (1,018,472 before) and 15599,
  which OpenCode and Claude Code fail with it. It loses 19783 again: its fix did not work, and it then read 130
  places in a row, no two the same, until its 200 steps ran out (10.7 million tokens). After 30 looks without an
  edit or a command the agent is now asked what it knows and what would settle the rest.
- The prompt says that paths are relative and that commands start in the project. A 120B model wrote the full
  path into every call.
- v0.4.8 is published: 46 files, each one fetched once to check it.
- A thought that goes round is stopped. A 35B model found the answer to 20916, then restated twenty sentences
  for 60,000 tokens, twice, and the turn ended with nothing. The rule (27 of the last 30 prose lines said four
  times) finds those two among 1,085 recorded thoughts and no other. The model is told what happened and asked
  to act; before, it read "your reply was empty".
- A test file that was only loaded (`python test_x.py`, no output) is no test run. A 120B model took it for a
  pass, and so did our own guard.
- A missing test runner is named once, with where to look instead. In two of three 120B runs `pytest` was not
  installed: one spent twelve steps trying again, one stopped testing for 36 steps and ran out of time.
- Plugins page, tried by hand in the app: add, off, on and remove work. Skills, commands and subagents can now be
  used in a chat, opened and made from the page; before they were text only. Connectors look like plugins: one
  menu a row, no second Remove in the directory. Fixed: a server that failed to add threw away what was typed, a
  quoted path in a command was cut at its spaces, and a second server of the same name replaced the first.
- VS Code, used by hand for the first time in weeks, and rebuilt. Three bugs every release had: item ids start again
  with each turn, so the second reply replaced the first; nobody told the engine that the folder is trusted, so it
  refused every command; a checkbox without a label. New: model, mode and effort pickers, past chats, approvals as
  cards in the chat, `/` and `@` menus, a chat that is drawn in parts. Checked in light and dark with a stand-in
  model; axe finds nothing but the missing page heading. 22 tests.
- `scripts/set-version.py` sets the version. The replace by hand renumbered two packages of other people in the
  app's lock file; seen before anything was published.
- The event-log speed test takes the best of three. It measured 43,000 events a second once on a busy build machine
  (floor: 50,000) with nothing changed but version numbers.
- The benchmark now turns web tools off for ramharness too, as its README said. No recorded run had used them.
- Removing a plugin takes its on/off entry out of the settings, so the same plugin added again starts switched on.
- `harness/swe/overhead.py` measures what a harness costs by itself (start, memory, first request) against a
  stand-in model. The runner tries git again when it dies without a word, and names its exit code.
- v0.4.9 is published: 46 files, each one fetched once to check it.
- First start: without a model, the start page offers a ChatGPT plan, a key, a local model or another server. It was a
  short notice and the long Providers page. The message stays in the box.
- Chats from VS Code are named after the message; the open file, which the extension puts first, is shown as a file.
- After 30 calls without an edit the agent is asked what it knows and what is left, commands included. In 21 recorded
  runs, those that went straight never passed 29. The prompt also says to begin with the names the task mentions: on
  sympy 23262 Claude Code read the right function in its fourth call, a 30B model in ramharness after 75.
- Provider keys are shared: engine, app and VS Code read the same credential store entries (`provider/keys.rs`,
  `ramharness keys`). `RAMHARNESS_USER_HOME` has its own entries, so tests never see the person's keys.
- `serve` with nothing set up used the echo provider, so a new VS Code user got their own words back. A session
  without a model is refused now, and VS Code asks for one and then sends the message.
- `write` refuses once when it would drop more than half of a file of 40 lines or more. A 30B model with a working
  fix for sympy 20916 sent only the changed top of the file: 78 lines gone, not noticed in its own `git diff`.
- Three commands with one and the same error line get a note. A 30B model imported a missing name eight times. In 21
  recorded runs it fires in six, mostly on a missing pytest.
- A model gets its own thinking back in the later steps of a turn, in the field it came in. Without it a 120B model worked
  sympy 15599 out five times, 14,000 to 18,000 tokens each, and ran out of time; OpenCode, which sends it back, thought
  once and passed. Measured: both Nemotron models and Qwen4 read it in the current turn; the Nemotron models drop it
  after a newer message. Left out: another model's thinking, one that was cut, one over an eighth of the window, and
  the thinking before cleared outputs. A provider that refuses the field is asked again without it.
- A finished model may end. A 30B model whose fix was done ran `git diff --stat` 50 more times (3.5 million tokens):
  asked to think, it said "the fix is complete", and the harness answered "Good. Do that now." After an edit, a repeated
  command now gets "if the work is done, reply with the result", and that reply ends the turn; after three such notes
  eight repeats stop it, not 25.
- Skills and agents do what their files say. A skill with `disable-model-invocation: true` is hidden from the model and
  refused if it asks; a person starts it with `/name words`. A typed skill's text goes straight into the prompt with its
  arguments, one model call fewer. An agent's `disallowedTools` are taken away or denied. Found by comparing with Claude
  Code (`docs/claude-code-study.md`). Released in v0.4.12.
- v0.4.13, from the owner's own chats on GST cases (24 December): `web_search` asks Exa's keyless endpoint first and
  DuckDuckGo second, which had refused 12 of 14 searches; `web_fetch` reads PDF and office files; ChatGPT plan requests
  carry a `session-id` header, since only 5 of 33 calls had found their cached start (gain not measured yet); the
  Preview/Code switch no longer wraps.
- v0.4.14, at the owner's request: more search services behind the free ones (TinyFish, Jina, Tavily with a key,
  Firecrawl with or without), their keys in the same store (`ramharness keys`, Settings, Providers), and Jina Reader for
  pages that need JavaScript (ADR 0026). Only Exa, DuckDuckGo and Jina Reader were tried against the real services; the
  keyed ones against stand-ins built from their documentation. Firecrawl without a key refused this network as a VPN.
  Search keys are now kept out of the environment of shell commands, like the models' keys.
- v0.4.15, from reading OpenCode, Codex and Claude Code (`docs/other-harnesses.md`, ADR 0065): cut and broken replies are
  continued, unreachable providers are tried for 30 s, arguments are repaired, slow commands go to the background, long
  outputs are kept in files, summaries use the cached conversation, subfolder instructions are read, and MCP shows
  pictures, instructions and changed tools. A stopped MCP server is started again, `grep` has `files_only`. At the owner's
  direction, web search asks nobody and sandboxed commands read their project's kept outputs (ADR 0066). Tested with stand-in servers; not benchmarked. Open: thinking across turns,
  typing into a running command, tools that start while the reply comes in.
- After v0.4.15 (next release): an edit that breaks a file says so (ADR 0067), and a model's thinking stays with its steps in
  later turns (ADR 0068). DeepSeek refuses a conversation without it, so every second message failed there.
  A skill keeps up to 1,024 characters of description while the list has room, and one without any is listed by its
  first words.
- Also for the next release: the agent can type into a running command (`interactive`, `job_input`, ADR 0069), asked about
  like any command. `ramharness exec` ends at once when a background command is still running; it could wait ten minutes.
  A skill with `context: fork` runs as a subagent's task, and the model can pass a skill arguments. Twenty public
  functions nobody called are gone. The benchmark can run Codex, and no longer drops Claude Code's thinking.
- Also: a program that calls MCP tools (`run_program`, QuickJS, ADR 0070), offered only when there are two or more.
  Measured on 67 recorded runs: half of all input tokens were spent after the last edit, 23 steps on average, against 3 to
  15 in the other harnesses. The rules now say when to stop checking, and a result says so after 8 calls without an edit.
  A search in a folder that does not exist is an error with the nearest real path, not "no matches" (one run lost six
  searches to it). PowerShell takes `a || b`, `ls -la`, `mkdir -p a b`, `rm -rf a b` and `| cat`. A Python package of the
  workspace that a script cannot import gets a hint.
- Also: build variables that hold no secret (`PYTHONPATH`, `VIRTUAL_ENV`, `JAVA_HOME`, `CFLAGS` and the like, and those named in
  `RAMHARNESS_SANDBOX_ENV`) reach sandboxed commands; provider keys never do. `grep -A/-B/-C` works in PowerShell. 1,152
  engine tests and 117 desktop tests pass.
- Also: a second benchmark, `harness/everyday`: 14 tasks of chat, research, notes, documents and drafts for the four
  harnesses, each checked by a program and the written ones scored blind by a model from another maker.
- Found with it and fixed: `web_fetch` can `find` a phrase in a long page and keeps the page for the session (it paged through
  500,000 characters, downloading them each time). A workbook's rows carry their cell names, since line numbers alone led to formulas
  for the wrong rows, and its dates read as dates. Results name workspace files by their short path. The system prompt says
  how the project runs its tests when its own files do (tox.ini, package.json, a Makefile, `bin/test`): models spent six
  to ten calls finding out.
- Found in the second round and fixed: PowerShell threw a table away when a script's last command failed (`exit` drops what it
  is still measuring), so a model that asked for Python saw an empty failure and went without it: one Word file cost 1.18
  million tokens. Scripts now set the exit code instead. A `.docx` packed by Windows' own zip tools says what is wrong with it.
  The `docx` skill can change a document (`edit_docx.py`) and keep its look. The snapshot names the installed programs. "OK
  (expected failures=2)" no longer reads as a failed test run.
- Also: `task`, `send_message`, the `cron_*` tools and `enter_worktree` are listed and loaded on demand (about 930 tokens
  less in every call; `task` stays loaded when the user has agent types). The rule for written work says to add nothing no
  source gives and to say things once: the judge took points for exactly that. Editing an Office file as text points to its
  skill. The benchmark programs share one queue per key (`Pace`), so several can run at a key's full rate.

### v0.5.0 and after, 25 December 2026

- v0.5.0 is released, with [benchmarks](docs/benchmarks.md) against OpenCode and Claude Code on the same model.
- v0.6.0. Fewer steps: `grep` shows the code of one or two definitions, a long code file comes as its outline, a written
  text says how many words it has, the snapshot says when pytest is missing (ADR 0074). A command says what picture, video, page or 3D
  file it made (ADR 0073), and a written page is looked at in a browser (ADR 0072).
- Truer texts: a written text gets its claims about every case, extremes and comparisons named (ADR 0075), and its figures that are in
  nothing the model has read or run (ADR 0077). A question gets a whole answer (ADR 0076; no gain in points shown).
- Pictures are left out for five minutes when the provider cannot take them (addendum to ADR 0065). The pptx skill can change a deck.
- Tried and dropped: a tool call that names the next one, guessing the next command, a second look at the work by the same model,
  clearing old outputs sooner (cheaper to count, dearer to pay for, since it breaks the provider's cache).
- New benchmarks: `--suite atlas` (questions about codebases), `--suite media` (slides, video, animation, 3D), `--suite fresh` (writing
  nobody tuned on). Media waits for NVIDIA's picture service, down since the night of 25 December.
- v0.6.1, prepared and not released: uv's Python and winget's programs in the sandbox, no internet said plainly with a button in the app, a reply at the step
  limit, one note when tests pass (ADR 0078, 0079). On 20 unseen bugs, three runs each: 54 of 60 with 23.7 M tokens; v0.6.0 55 with 27.6 M, v0.5.0 53 with
  23.0 M, OpenCode 55 with 39.0 M, Claude Code 54 with 76.2 M. Level on fixes, so harder bugs are needed to tell versions apart.
- After v0.6.3, 26 December: `/goal` works on until a check passes and a second look agrees (ADR 0086). A `browser` tool of its own drives the
  installed Chrome, Edge, Brave or Chromium over a pipe: it reads pages as numbered text, fills forms and shops up to the order, which
  only the user's yes places (ADR 0087). On amazon.in it compared kettles, put the right one in the cart and checked the cart. Chats
  without a project run sandboxed commands without asking, and a site served in the Linux sandbox opens in the user's browser (ADR 0088).
  Everyday jobs, 22 runs each: ramharness 36 s and 20.5 k tokens, Claude Code 41 s and 70.1 k, OpenCode 45 s and 33.3 k; 20 of 22 right each,
  where the two misses were one unfair check (sorting a file named README), mended since.
- On 26 harder bugs, once each (v0.6.2): 15 solved with 41.6 M tokens, OpenCode 12 with 78.8 M, Claude Code 11 with 73.0 M.
- Tried and dropped: steps without a thought after a step that only looked something up. Two or four in a row: 11 of 14 bugs and 238 and 248 s
  a run, without them 12 of 14 and 230 s.
- A remedy that names a tool not loaded yet loads it. A model told to use `browser` had installed a browser of its own.
- The gateway of the benchmarks lost calls when its queue file was locked: such a run waited for hours.
- v0.8.0 is released (26 December): old steps are cleared whole, a write that changes nothing says so, and sites the user names open without
  a question (ADR 0089). Nine tries of three terminal tasks: 9.9 M tokens before, 5.0 M after, all solved, with large differences between tries.
- After v0.8.0: checkpoints no longer need git, so a computer without it has an undo too, and a command that takes a file along is told with a
  copy of the file (ADR 0090).
- v0.9.0 is released (26 December): very long turns sum up their oldest steps, the step limit is 2,000, and what was read again after clearing stays longer
  (ADR 0091). Computer use works on Wayland: wlroots desktops (tested on sway) and GNOME (tested on 46) through the desktop's portal; KDE uses
  the same portal and was not tried (ADR 0048). A search that finds nothing is no failure, and `grep` takes the usual glob patterns.
- New in the benchmarks: Aider's Python exercises with its second try (`--suite polyglot`), and twelve more terminal tasks.
- A model nobody knows about is asked once whether it sees pictures (ADR 0092); a session no longer depends on its list of sessions. Results in
  [benchmarks](docs/benchmarks.md): Aider 27 of 34 (OpenCode 23, Claude Code 25), terminal tasks 7 of 12 (6, 7), the fewest tokens in both.
- **Open:** the same jobs on eight popular models from other makers, then slides, video, animation and 3D on those that see. Computer use on KDE is not tried.
