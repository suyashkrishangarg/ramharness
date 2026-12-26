# Claude Code parity audit

**Date:** 18 December 2026. **Basis:** the code at commit 3eaaf17 plus the sandbox fix that follows
it, checked by listing the CLI, the tool names in the source and the hook events; not from memory.

Legend: **Done** = built, tested and verified live. **Partial** = built but missing pieces.
**Missing** = not built.

## Tools the model can call

| Claude Code | ramharness | State |
|---|---|---|
| Bash, PowerShell | `bash`, `pwsh`, sandboxed (MXC) | Done |
| Read, Write, Edit, Glob, Grep | `read`, `write`, `edit`, `apply_patch`, `glob`, `grep`, `list_dir` | Done |
| NotebookEdit | `notebook_edit` | Done |
| WebFetch, WebSearch | `web_fetch`, `web_search` | Done |
| TodoWrite | `todo_write` | Done |
| Agent/Task (subagents, custom agents) | `task`, `.claude/agents` | Done |
| SendMessage (continue a finished subagent) | `send_message` (ADR 0020 addendum) | Done |
| Skill | `skill` | Done |
| AskUserQuestion | `ask_user` | Done |
| Background Bash, output and stop | `run_in_background`, `job_output`, `job_stop` | Done |
| ToolSearch (deferred tools) | `tool_search` | Done |
| MCP resources | `list_mcp_resources`, `read_mcp_resource` | Done |
| LSP | `lsp`, diagnostics after edits | Done |
| EnterPlanMode / ExitPlanMode | `--plan`, `session/mode`, `exit_plan_mode` with approval (ADR 0029 addendum) | Done |
| EnterWorktree / ExitWorktree | `enter_worktree` / `exit_worktree` move a running session (ADR 0047), plus `--worktree` | **Done** |
| Monitor (stream a background command) | `monitor: true` on shell tools, plus plugin monitors (0022 addendum) | **Done** |
| CronCreate / CronList / CronDelete, wakeups | `cron_create`, `cron_list`, `cron_delete` in `serve`, kept across restarts (ADR 0040) | Done |
| Image input | `view_image`, `--vision` | Done |
| Typing while the agent works (steering) | `session/steer`; Enter during a turn in `chat` (ADR 0049) | **Done** |
| Computer use | `--computer-use`: `computer` (screenshot, click, type, key, scroll, drag), Windows (ADR 0048) | **Done** |
| Agent teams: TeamCreate-style teammates, SendMessage, TaskCreate/TaskGet/TaskList/TaskUpdate | `RAMHARNESS_AGENT_TEAMS=1`: `spawn_teammate`, `send_message`, `team_wait`, `task_create`, `task_get`, `task_list`, `task_update` (ADR 0046) | Done, with teammate views in `chat` (Shift+Down) |

## Hooks

- **Events (34):** PreToolUse, PostToolUse, PostToolUseFailure, PostToolBatch,
  UserPromptSubmit, UserPromptExpansion, Stop, StopFailure, SubagentStart, SubagentStop,
  SessionStart, SessionEnd, PreCompact, PostCompact, Notification, PermissionRequest,
  InstructionsLoaded, PreModelSwitch, PostModelSwitch, PermissionDenied, TaskCreated,
  TaskCompleted, WorktreeCreate, WorktreeRemove, FileChanged, ConfigChange, Interrupt,
  Elicitation, ElicitationResult, PreSkillShellCommand, DirectoryAdded, Setup, MessageDisplay
  and TeammateIdle (34). All are Done.
- **Not applicable:** CwdChanged. ramharness has no working directory that persists between
  shell calls; each call names its own `workdir`.
- Claude Code has 35 events. ramharness has 34, and CwdChanged does not apply.
- **`` !`command` `` in slash commands and skills:** Done (ADR 0021 addenda).
- **MCP elicitation:** Done. Servers may ask for a form or a page to open; hooks answer first,
  then the user (ADR 0021 addendum).
- **Handler types:** `command`, `http`, `prompt`, `agent` and `mcp_tool` are all Done.
- **Handler fields:** `if`, `async`, `onFailure`, `args` and `shell` are Done.
- **Decisions:**
  - allow, ask, deny and `updatedInput` are Done.
  - PermissionRequest `updatedPermissions` and `interrupt` are Done (ADR 0021 addendum).
    `setMode` to a permission mode and `removeDirectories` are refused on purpose.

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
  - `serve` (JSON-RPC: `session/*`, approvals, `ask/question`, MCP login, `session/rewind`);
  - `--allowed-tools`, `--disallowed-tools`, `--append-system-prompt` and `--max-steps`.
- **Done (v1, ADR 0044):**
  - the interactive terminal UI, `ramharness chat`, with a status line and Claude Code's keys;
  - the slash commands `/model`, `/clear`, `/context`, `/cost`, `/mode`, `/plan`, `/status`,
    `/export` and `/help`;
  - typing ahead while a turn runs, input history kept across sessions, and the `statusLine`
    setting (Design.md).
- **Done:** `--add-dir`, and `/add-dir` during a session (ADR 0045 and addendum).
- **Done:** image paste: Alt+V or Ctrl+V, and pasted or dropped image paths (ADR 0044
  addendum).

## The desktop app

**Date:** 22 December 2026. Compared with the Claude desktop app, chat and code sides. The engine
has most of what these need; the app does not show it yet.

| Feature | State |
|---|---|
| Sidebar: folders, filter, group, pin, archive, unread, search, back and forward | Done |
| Chat without a folder | Done |
| Model picker: every provider's list, kept fresh; every setting the provider takes | Done |
| Artifacts with versions, library, scheduled tasks, generated UI | Done |
| Permission modes, plan mode, approvals, questions, steering while it works | Done |
| Comments on changed lines | Done |
| Edit a message you sent, and go on from there; switch between the versions | Done |
| Ask on the side without touching the chat | Done |
| Changes since the last commit, not only this chat's edits; commit, push, open a pull request | Done |
| Pull request state and checks beside the chat | Done |
| Terminal pane | Done |
| Preview pane for a local server | Done |
| A chat in its own worktree | Done |
| Open the folder or a file in an editor | Done |
| Internet for commands and the reply style from the + menu, with a link to the connectors | Done |
| Instructions for a project, edited in the app | Done |
| Tray icon, and a quick question from anywhere with a shortcut | Done |
| Find in the chat, and search what was said in every chat | Done |
| Usage: tokens by day, model and project | Done |
| Read an answer aloud, dictate a message (dictation on Windows) | Done |

## Where ramharness goes further

- Local and cloud routing, with fallback and escalation (`--fallback`, `--escalate-to`, `--routing`).
- A sandbox for every command, with network egress control.
- A durable event log in which every model-visible input is logged and replayable (`log --full`).
- Harness variants and the Harness Lab for self-evolution (ADR 0024).
- A local retrieval index (`index`).

## Cowork-style features (knowledge work)

- **Done:**
  - scheduled and recurring tasks that outlive the process (ADR 0040);
  - document skills for Word, Excel, PowerPoint and PDF, built in, with no extra packages
    (ADR 0041);
  - a connector directory, `ramharness connectors` (ADR 0042). Its Playwright entry gives
    browser use;
  - desktop computer use: `--computer-use` adds a `computer` tool for screenshots, mouse and
    keyboard. It works on Windows, macOS and Linux (X11, and Wayland on wlroots desktops), and each call is asked about unless a mode or rule
    allows it (ADR 0048).
- **Missing:** nothing from this list.

## Order of work from here

1. **ExitPlanMode:** done (ADR 0029 addendum).
2. **SendMessage:** done (ADR 0020 addendum).
3. **Scheduling:** done in `serve`, and jobs outlive the process (ADR 0040 addendum).
4. **The missing hook events:** all are done, TeammateIdle with agent teams (ADR 0021 addenda, ADR 0046).
5. **Speed:** a workspace snapshot cuts orientation steps (ADR 0043). **The terminal UI** v1 is done (ADR 0044).
