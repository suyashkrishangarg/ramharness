# ramharness — Phase 0 Kickoff

**Date:** 23 October 2026
**Status:** Documentation complete; implementation not started.
**Base:** pinned OpenAI Codex CLI fork, refactored into the ramharness seam kernel.
**First milestone:** a Codex fork that boots on this machine, calls NIM, runs read/grep/bash inside MXC, and writes a replayable session log.

---

## 1. Machine audit

| Item | Result | Meaning |
| --- | --- | --- |
| OS | Windows 11 25H2, build 26200.9711, x64 | Meets the MXC processcontainer minimum for 25H2 (26200.9278) |
| CPU arch | AMD64 | Windows 11 x64 path first; ARM64 needs a separate runner |
| Rust | 1.99.1 MSVC at C:/Users/suyash/.cargo/bin | Installed; use scripts/cargo.ps1 to load MSVC |
| Cargo | 1.99.1 | Installed; wrapper verified |
| Visual Studio C++ tools | BuildTools 17.14.37806.7, MSVC 14.44.35207 | Installed |
| Windows 11 SDK | 10.0.26100.0 | Installed |
| Git | 2.55.0 | Ready |
| Node | 24.19.0 | Ready |
| pnpm | 11.7.0 | Ready |
| Python | 3.14.7 | Ready |
| wxc-exec | Not found | MXC SDK builds in-process; standalone executor not required for the SDK path |
| Codex checkout | Not present | Need to clone and pin |
| Git repo | Not initialized | Need git init |
| Free disk | 311 GB | Plenty |

The Windows toolchain is now installed and verified: Visual Studio BuildTools 17.14 with MSVC 14.44 and Windows SDK 10.0.26100.0. Rust is not globally on PATH, so scripts/cargo.ps1 loads vcvars64 and invokes cargo with the right environment. A cargo metadata check against the Codex workspace completed successfully.

MXC's Windows processcontainer also requires an enabled native PSEC contract. The build number is new enough; actual availability must be probed with the MXC SDK. wxc-exec.exe is only needed for standalone executor use; the Rust SDK builds the engine in-process.

---

## 2. What is already done

- Specification v0.2: seam kernel, MXC, NIM, RAG, Codex fork.
- Functional Baseline v0.1: event kinds, tools, context rules, protocol, security.
- Research & Decisions: NIM probe results, MXC, DeepSeek Harness, base comparison.
- Development Plan v3: phases, gates, risks, first 90 days.
- NIM probe: Nemotron 3.5 Lightning, Nemotron 3 Ultra, MiniMax 3.1 Flash and nemotron-3-embed-1b work; Nemotron 3.5 Super is listed but returns HTTP 500; DeepSeek V4.1 Flash times out.
- .gitignore and .env.example for secret hygiene.
- Git repository initialized and pushed to a private GitHub repo: https://github.com/suyashkrishangarg/ramharness
- Codex evaluation clone at vendor/codex, commit f970f4be6783428af0d39527102917a5305c71d7. It is ignored by git.
- Windows C++ build tools and Windows 11 SDK installed; scripts/cargo.ps1 loads vcvars64 and runs cargo.
- NIM key stored in .env.local (gitignored, user-only ACL); scripts/load-env.ps1 loads it without printing it.
- Decision locked: restore a Chat Completions wire path in the Codex fork; the gateway is only for benchmarking other harnesses.

## 3. What is missing

1. The Codex fork gate: baseline build, Chat Completions wire path, NIM tool-call task, keep vs fallback.
2. MXC PSEC probe: confirm processcontainer is available on this Windows 11 build.
3. Harness Lab gateway for Claude Code/Codex comparison.
4. Test access to macOS, Linux, Windows 10 and ARM64.
5. A weekly time budget and review cadence for solo + AI development.
6. Rotation of the NIM key after the development phase.

---

## 4. Step-by-step start

### Step 0 — Install the Windows native toolchain (done)

Visual Studio BuildTools 17.14 with MSVC 14.44 and Windows SDK 10.0.26100.0 are installed. Rust 1.99.1 is installed at C:/Users/suyash/.cargo/bin.

Verify the wrapper:

~~~powershell
cd C:/Users/suyash/Downloads/coding
.\scripts\cargo.ps1 --version
.\scripts\cargo.ps1 metadata --no-deps --manifest-path vendor/codex/codex-rs/Cargo.toml
~~~

The wrapper loads vcvars64 and finds link.exe/cl.exe. No global PATH change is required.

Open a new terminal again.

### Step 1 — Initialize the repository (already done)

The repository is initialized with commit 4ccabf0. Verify:

~~~powershell
cd C:/Users/suyash/Downloads/coding
git log --oneline -1
~~~

### Step 2 — Clone Codex as the evaluation base (already done)

Codex is cloned at vendor/codex, commit f970f4be6783428af0d39527102917a5305c71d7. The next step is the build:

~~~powershell
cd C:/Users/suyash/Downloads/coding/vendor/codex
git rev-parse HEAD
cargo check -p codex-core
~~~

Do not modify it beyond a build until the fork gate passes.

### Step 3 — Build unmodified Codex

~~~powershell
cargo build -p codex-cli
~~~

Run its tests and one headless task. This gives a baseline.

### Step 4 — Add a NIM provider behind a flag

Important finding from the Codex checkout: current Codex only supports the OpenAI Responses wire API. The Chat Completions wire API was removed. NIM is Chat Completions.

Decision: restore a Chat Completions wire path in the fork. Do not put a gateway in front of the engine for NIM. The compatibility gateway is only for running Claude Code/Codex as comparison harnesses in the Harness Lab.

This is the main fork-gate work item. Record the changed files and the test results.

Do not rewrite the whole model layer yet. Add a minimal provider path that:

- reads NVIDIA_API_KEY from env;
- calls https://integrate.api.nvidia.com/v1;
- uses nvidia/nemotron-3.5-lightning-30b-a3b as the operational default;
- probes nvidia/nemotron-3.5-super-vl-120b-a12b and switches when it returns 200;
- maps streaming, tool calls, usage and stop reasons into the Codex message model.

Run one tool-calling task. Record where the Codex core assumes OpenAI-specific message shapes.

### Step 5 — MXC sandbox probe

Write a small Rust probe using mxc-sdk:

- platform_support;
- available_backends;
- a processcontainer request for cmd /c echo hello with a read-only workspace and network denied;
- a second request with a temp write root;
- a denial test writing outside the root;
- capture exact error codes and timings.

If processcontainer is unavailable, record whether native PSEC is missing and whether the AppContainer fallback is needed.

### Step 6 — Harness Lab skeleton

- Task runner with repo snapshot, prompt, timeout and verify script.
- Trace bundle per run.
- Adapters for ramharness, Claude Code and Codex.
- Compatibility gateway: Anthropic Messages and OpenAI Responses to NIM Chat Completions.
- First baseline: 20 tasks, one NIM model, three harnesses.

### Step 7 — Fork gate report

Answer in writing:

1. Does Codex build and run on Windows without major surgery?
2. How coupled is the core to OpenAI message and prompt assumptions?
3. Can the model provider be replaced behind a seam without editing tools?
4. Can the sandbox and protocol be kept unchanged?
5. What is the estimated refactor cost versus a new kernel?

Decision: keep and refactor, or fall back to a new kernel plus vendored Apache-2.0 sandbox/protocol crates.

---

## 5. What I need from you

### Required now

1. Nothing is blocking the baseline build now. The toolchain, key file, repo, and Codex clone are ready.
2. Confirm the repository visibility. The GitHub repo is private today; say when you want it public.
3. Tell me your weekly time budget and review cadence. Solo + AI is the planning assumption now.
4. Rotate the NIM key after the development phase. It is stored in .env.local with a user-only ACL and is gitignored; do not paste it again.
5. Approve the defaults: Windows 10 network-off by default, SQLite-vec first, pinned LiteLLM for the Harness Lab.

### Needed for platform GA

6. Access to Windows 10 x64/ARM64, Windows 11 ARM64, macOS Intel/Apple Silicon, and Linux x64/ARM64. GitHub Actions covers some; ARM64 Windows and macOS Intel may need dedicated runners or local machines.
7. Decision on Windows 10 network: I recommend network-off by default, with an optional elevated strict proxy tier.
8. Decision on the first vector store: I recommend SQLite-vec.
9. Decision on the compatibility gateway: I recommend pinned LiteLLM for the Harness Lab first, then a Rust gateway if needed.
10. Code signing certificates later, not now.

### What I do not need yet

- OpenAI or Anthropic keys. NIM is enough for development.
- A desktop UI.
- Code signing.
- A cloud account.

---

## 6. How I will develop it end to end

### Working model

- One vertical slice at a time: spec, code, tests, benchmark, docs, commit.
- I write implementation, tests and docs; you review product behavior, provide credentials and run hardware-specific checks.
- Every slice has an exit criterion. No slice is done without a test and a measured result.
- I use the Codex fork for platform and protocol leverage, then move its model/context/policy layers behind ramharness seams.
- I keep an ADR for every irreversible choice.
- I do not claim benchmark superiority without a trace bundle.

### Sequence

1. Phase 0: toolchain, Codex fork, NIM provider, MXC probe, Harness Lab, fork gate.
2. Phase 1: session actor, turn loop, NIM, read/grep/bash, headless CLI, daemon, crash recovery.
3. Phase 2: edit/apply_patch, parallel tools, policy/approvals, checkpoints, context v1, RAG v1.
4. Phase 3: MXC production on Windows 11/macOS/Linux, Windows 10 AppContainer, full-tool sandbox, red team.
5. Phase 4: subagents, teams, workflows, 100+ agents, Claude Code/Codex/DSH subagents.
6. Phase 5: MCP, skills, hooks, plugins, ACP, SDKs.
7. Phase 6: forge, code mode, RAG provider swaps.
8. Phase 7: goals, schedules, remote, browser, computer use.
9. Phase 8: benchmark targets, security review, packaging, engine GA.
10. Phase 9: UI, later.

### Division of labor

| I do | You do |
| --- | --- |
| Code, tests, docs, ADRs, benchmark harness | Product priorities and final approval |
| Build and run on this Windows machine | Install admin toolchain and OS prerequisites |
| NIM probes and provider adapter | Rotate and supply credentials securely |
| MXC policy and sandbox probes | Provide Windows 10/11 ARM64 and macOS/Linux test access |
| Failure analysis and fixes | Decide when to cut scope or hire |
| Weekly demo and gate report | Review the demo and sign off the gate |

### First milestone acceptance

- Codex fork builds on Windows 11 x64.
- NIM provider answers a prompt and a tool call.
- MXC runs cmd /c echo hello in a processcontainer with network denied.
- A file read, grep and shell command go through the same policy.
- Session log can be replayed.
- Harness Lab records one baseline task.
- Fork gate report is written.

Target: 2–4 weeks after the toolchain is installed.

---

## 7. Model status

| Model | Status | Role |
| --- | --- | --- |
| nvidia/nemotron-3.5-super-vl-120b-a12b | Listed, HTTP 500 on this account | Preferred primary once healthy; auto-probe |
| nvidia/nemotron-3.5-lightning-30b-a3b | Working, tool calls | Operational default |
| nvidia/nemotron-3-ultra-550b-a55b | Working, slow | Planner fallback |
| minimaxai/minimax-m3.1-flash | Working, fast | Fast fallback |
| deepseek-ai/deepseek-v4.1-flash | Timeout | Pending |
| nvidia/nemotron-3-embed-1b | Working, 2048 dims | Default embedding |
| nvidia/nemotron-3.5-rerank-8b | Listed, route not found | Use local rerank |

Nemotron 3.5 Super is the intended primary. Because the hosted endpoint returns 500, the engine probes it at startup and falls back to Lightning. When Super returns 200, the profile switches automatically.

---

## 8. Security note

The NIM key was pasted in chat. It is not in the repository. Rotate it before shared use. Store it in an environment variable or the OS keychain. The Harness Lab must redact Authorization headers from traces, and .env.local must remain gitignored.

---

## 9. Immediate next action

1. Install the Visual Studio C++ build tools and Windows 11 SDK.
2. Rotate the NIM key and make it available through env or .env.local.
3. Confirm the Codex fork as the base.
4. I initialize the repository, clone Codex, pin the commit, and run the build.

First commands after the toolchain is ready:

~~~powershell
cd C:/Users/suyash/Downloads/coding
git init -b main
git add .
git commit -m "docs: initialize ramharness specification and plan"
~~~
