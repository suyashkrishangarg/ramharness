# Harness Lab (C0.6)

A minimal, repeatable comparison harness for the ramharness, Codex and Claude
Code. It is **not** part of the engine path. The gateway and the adapters exist
only so the same task can be run through three agents against NVIDIA NIM during
Phase 0.

## Layout

~~~text
harness/
  ram-harness/          Rust crate: gateway, runner, verifier driver, report
  tasks/manifest.json   20 tasks, schema ramharness.harness.tasks.v1
  tasks/verify.ps1      case-driven verification for every task
  fixtures/workspace/   tiny repository copied for every run
  reports/c06.md        generated result table
  reports/c06/          committed evidence for one task per harness
~~~

Each run gets a fresh copy of the fixture, a fresh `CODEX_HOME`/Claude config,
and its own trace directory under `harness/.runs/<run-id>/` (gitignored). Agent
workspaces themselves live under `%TEMP%\ramharness-lab\<run-id>\workspace` so
Claude Code cannot walk up into this repository's `AGENTS.md` or git root.

## Task contract

`tasks/manifest.json` names the fixture, the exact prompt, the verification
script and a whole-run timeout. Verification runs after the agent exits, with
its working directory set to the fixture copy; it exits 0 only when the task's
files are exactly right. The same prompt is sent to every harness.

The 20 tasks cover create, edit, append, replace, sum, CSV parsing, JSON,
sorting, dedupe, case conversion, line counting, extraction, concatenation,
move, delete, directory trees, report writing and copy.

## Harnesses

| Harness | Command | Wire |
| --- | --- | --- |
| `ramharness` | fork's `codex.exe exec` | built-in `nim` provider, Chat Completions |
| `codex` | fork's `codex.exe exec` | Responses to the local gateway, then Chat to NIM |
| `claude` | `claude -p --output-format stream-json` | Anthropic Messages to the local gateway |

The `ramharness` adapter is a stand-in for the engine until C1.1 copies the fork into
`engine/`: it uses the restored Chat Completions path from C0.3/C0.4 against
NIM. It does not use the gateway.

## Gateway

`ram-harness` starts an ephemeral gateway on `127.0.0.1` for the `codex` and
`claude` runs. It translates:

- OpenAI Responses (`POST /v1/responses`) to Chat Completions,
- Anthropic Messages (`POST /v1/messages`) to Chat Completions,

and streams Chat chunks back as the protocol each client expects. Anthropic
SSE events carry both `event:` and `data:` lines, which the Claude client
requires. Unknown input items and image blocks fail closed; hosted tools such as
`web_search` are reported in `warnings` and not advertised to the model.

Every request appends one redacted record to `gateway.jsonl` in the run
directory: protocol, model, duration, translation summary (message count, system
characters, tool names, ignored items, warnings), finish reason, tool-call count
and token usage. The key is never logged.

## Commands

Run from the repository root, after `scripts/load-env.ps1` or with
`NVIDIA_API_KEY` in the environment (`.env.local` is also read):

~~~powershell
cargo build --manifest-path harness/ram-harness/Cargo.toml
.\harness\ram-harness\target\debug\ram-harness.exe run --harness ramharness --task 0001
.\harness\ram-harness\target\debug\ram-harness.exe run-all --harness codex
.\harness\ram-harness\target\debug\ram-harness.exe report
~~~

`scripts/harness.ps1` wraps the same commands: it loads `.env.local` when
needed, builds the crate and forwards its arguments.

~~~powershell
powershell -NoProfile -File scripts\harness.ps1 run --harness ramharness --task 0001
powershell -NoProfile -File scripts\harness.ps1 report
~~~

Flags: `--manifest`, `--out`, `--model`, `--sandboxed`. The default is
`danger-full-access` because `codex exec` has no approval channel: ordinary
commands under `workspace-write` are classified as needing approval and are then
rejected by policy on this host. Every trace and summary records the mode
(`sandbox`, `unsandboxed`). `--sandboxed` selects `workspace-write` for
experiments; the engine's sandbox enforcement is a Phase 1 concern, not a Lab
concern.

`report` de-duplicates re-runs by `(task, harness)`, keeping the newest, and
writes `harness/reports/c06.md`.

## Results and evidence

First report: `reports/c06.md`. One complete bundle per harness is committed
under `reports/c06/evidence/0001-<harness>/` (trace, summary, gateway log for
the two gateway harnesses). All strings pass through a redactor that removes the
exact environment secrets and provider-shaped tokens.

## Limits

- NIM is a development backend; cost is recorded as the NIM dev cost (0 USD),
  while Claude Code's own estimate remains in the trace `result` event.
- NIM can stall a stream; the fork's 60 s idle timeout and reconnects bound it.
- Claude Code is capped at 16 turns per task and its Bash tool is the MSYS
  shell; Windows path and encoding differences show up in the failure list.
- The model is one small NIM model. Results compare harness plumbing, not the
  eventual engine.
- Windows 11 x64 only for this report.
