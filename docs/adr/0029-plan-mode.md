# ADR 0029 — Plan mode

**Version:** 1.0
**Date:** 17 December 2026
**Status:** Accepted (owner direction: every Claude Code feature, and better)
**Owner:** Suyash

## Context

Claude Code's plan mode lets the model explore a codebase and propose a plan before it touches
anything. The user then accepts the plan, and the same conversation carries it out. Many users
plan before every larger change. ramharness had no way to say "look, but do not change".

## Decision

- **`--plan`** on `run` and `serve` (`ServerConfig::with_plan_mode`, `AgentOptions.plan`).
  Subagents inherit it.
- **The profile** (`Profile::with_plan_mode`):
  - removes `edit` and `apply_patch`, so a call to them is `unknown_tool` before anything
    runs;
  - adds a paragraph to the system prompt: plan, do not act; read with the read tools; only
    read-only commands run; reply with the plan (goal, files and changes, order, how to check,
    open questions).
- **The loop** refuses every other call that could change something:
  - **Shell calls** run only when the read-only classifier passes them. That classifier was
    already used for scheduling (`ram-tools::readonly`): one simple command from a list of
    read-only programs, with no pipes, redirection or writing flags. Anything else is refused
    with `denied: plan mode only reads …`, and the remedy is to put the step in the plan.
  - **MCP calls** are refused, because they may change things outside the workspace.
  - **Allowed:**
    - `web_fetch`, when the network is open;
    - `view_image`;
    - `todo_write`;
    - skills;
    - `forget`;
    - job tools.
- **Carrying the plan out.** The user resumes the session without `--plan`
  (`ramharness run --resume --session-id ID "go ahead"`). The plan is in the history, and the
  plan-mode system prompt is not, because the profile is built per process and not logged.
  `run` prints that command on stderr after a plan.

## Why not a mode switch inside one session

Claude Code switches modes inside a session through an `ExitPlanMode` tool and a user
approval. Here the profile is fixed when a session's loop is built. Resuming is one command,
keeps every turn in the same log, and needs no new state in the actor. A switch inside one
`serve` session can come later, through a `session/set_mode` call that rebuilds the loop.

## Verification

- **Loop test** (`plan_mode_reads_but_changes_nothing`):
  - the prompt carries the plan paragraph and the tool list has no edit tools;
  - an `edit` call is refused as `unknown_tool`;
  - `Remove-Item big.txt` (or `rm`) is refused by plan mode;
  - `Get-ChildItem` (or `ls`) runs;
  - a later read shows the file unchanged;
  - replay matches.
- **Live** on NIM Super VL. `run --plan "area() in geo.py is wrong. Plan the fix."` read the
  file and replied with a plan: change `w + h` to `w * h`, then check with
  `area(3, 4) == 12`. The file was unchanged. `run --resume --session-id ID "go ahead"` then
  made the edit and ran the check.
