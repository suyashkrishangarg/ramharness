# Claude Code parity audit

**Date:** 18 December 2026. **Basis:** the code at commit 3eaaf17 plus the sandbox fix that follows
it, checked by listing the CLI, the tool names in the source and the hook events; not from memory.

Legend: **Done** = built, tested and verified live. **Partial** = built but missing pieces.
**Missing** = not built.

## Tools the model can call

| Claude Code | ramharness | State |
|---|---|---|
| Bash, PowerShell | `bash`, `pwsh`, sandboxed (MXC/AppContainer) | Done |
| Read, Write, Edit, Glob, Grep | `read`, `write`, `edit`, `apply_patch`, `glob`, `grep`, `list_dir` | Done |
| NotebookEdit | `notebook_edit` | Done |
| WebFetch, WebSearch | `web_fetch`, `web_search` | Done |
| TodoWrite | `todo_write` | Done |
| Agent/Task (subagents, custom agents) | `task`, `.claude/agents` | Done |
| SendMessage (continue a finished subagent) | none | **Missing** |
| Skill | `skill` | Done |
| AskUserQuestion | `ask_user` | Done |
| Background Bash, output and stop | `run_in_background`, `job_output`, `job_stop` | Done |
| ToolSearch (deferred tools) | `tool_search` | Done |
| MCP resources | `list_mcp_resources`, `read_mcp_resource` | Done |
| LSP | `lsp`, diagnostics after edits | Done |
| EnterPlanMode / ExitPlanMode | `--plan`, `session/mode`; no model-callable exit with approval | **Partial** |
| EnterWorktree / ExitWorktree | `--worktree` flag only | **Partial** |
| Monitor (stream a background command) | plugin monitors only | **Partial** |
| CronCreate / ScheduleWakeup (`/loop`, scheduled tasks) | none | **Missing** |
| Image input | `view_image`, `--vision` | Done |

## Hooks

- **Events (18):** PreToolUse, PostToolUse, PostToolUseFailure, PostToolBatch,
  UserPromptSubmit, UserPromptExpansion, Stop, StopFailure, SubagentStart, SubagentStop,
  SessionStart, SessionEnd, PreCompact, PostCompact, Notification, PermissionRequest,
  InstructionsLoaded and PostModelSwitch. All are Done.
- **Missing events:**
  - PermissionDenied and Interrupt;
  - TaskCreated and TaskCompleted;
  - WorktreeCreate and WorktreeRemove;
  - CwdChanged, FileChanged and ConfigChange;
  - Elicitation;
  - PreModelSwitch, which needs a user model-switch command first.
- **Handler types:** `command`, `http`, `prompt` and `mcp_tool` are Done. `agent` is **Missing**.
- **Handler fields:** `if`, `async`, `onFailure`, `args` and `shell` are Done.
- **Decisions:**
  - allow, ask, deny and `updatedInput` are Done.
  - PermissionRequest `updatedPermissions` and `interrupt` are **Missing**.

## Configuration and extension

- **Done:**
  - settings, permission rules and permission modes;
  - `CLAUDE.md`/`AGENTS.md` memory and auto memory;
  - custom slash commands;
  - plugins with `userConfig`, monitors, MCP, LSP, skills, agents and output styles;
  - output styles;
  - MCP over stdio and HTTP with OAuth.

## Sessions and running

- **Done:**
  - `run --json` (headless and streaming), `--resume`, `--continue`, `rewind` (checkpoints) and
    `--worktree`;
  - `serve` (JSON-RPC: `session/*`, approvals, `ask/question`, MCP login, `session/teleport`);
  - `--allowed-tools`, `--disallowed-tools`, `--append-system-prompt` and `--max-steps`.
- **Missing:**
  - an interactive terminal UI, the status line and keybindings;
  - built-in slash commands that need a UI (`/model`, `/clear`, `/context`, `/cost`, `/export`,
    `/add-dir`). UI work waits for engine GA.

## Where ramharness goes further

- Local and cloud routing, with fallback and escalation (`--fallback`, `--escalate-to`, `--routing`).
- A sandbox for every command, with network egress control.
- A durable event log in which every model-visible input is logged and replayable (`log --full`).
- Harness variants and the Harness Lab for self-evolution (ADR 0024).
- A local retrieval index (`index`).

## Cowork-style features (knowledge work)

- **Missing:**
  - scheduled and recurring tasks;
  - document skills for Word, Excel, PowerPoint and PDF;
  - a connector directory;
  - computer and browser use.
- **Available today:** these can come through plugins and MCP, but nothing ships built in.

## Order of work from here

1. **ExitPlanMode:** the model proposes its plan, the user approves, and the same turn carries on
   with edits allowed.
2. **SendMessage:** continue a finished subagent with its context intact.
3. **Scheduling:** `/loop`-style wakeups and cron tasks, in `serve`.
4. **The `agent` hook type and the missing hook events.**
5. **Speed and code optimization**, then the UI at GA.
