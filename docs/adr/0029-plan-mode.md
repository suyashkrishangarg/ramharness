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
`serve` session came later (see the addendum): `session/mode`, without rebuilding the loop.

## Addendum (17 December 2026): `session/mode`

A `serve` client now switches a session's mode between turns:
`session/mode {session_id, plan?, permission_mode?}`.

- **Shared switch, not a rebuilt loop.** Rebuilding the loop would drop the session's
  background jobs, so the loop holds a `ModeSwitch` (`ram-agent/src/mode.rs`). Each turn
  reads it when it starts: plan mode is added to that turn's copy of the profile, and the
  policy is the one built for the current permission mode. `build_for` gives the switch a
  factory that builds the policy for any mode with the session's rules, trust and sandbox.
  Full access without a sandbox fails to build and changes nothing.
- **Model-visible iff logged.** A turn that starts in a mode other than the one the model
  was last told of logs a `context.note` (source `mode`) after the prompt:
  "The user changed this session's mode: plan mode on, permissions read-only." Switching
  back before a turn notes nothing. A replay reads the same note.
- **Resume.** The server reads the last mode note from the log. When the server's own mode
  differs, the first resumed turn notes the change, so the model is never told it is still
  planning after the plan was lifted.
- **No escalation.** A client may lower the permissions or toggle plan mode. It cannot go
  above the mode the server was started with (`sandbox-only`, meaning no permission mode,
  counts as the most open).
- **Subagents** start in the parent's current mode.

Verified by:
- the loop test `a_mode_switch_between_turns_is_noted_and_replays_identically`;
- the server test `ram-server/tests/mode.rs`;
- live over `serve --permission-mode workspace-write` on NIM Super VL. In plan mode the model
  replied with a plan and `a.txt` stayed unchanged. Raising the session to `sandbox-only`
  was refused. With plan mode off, the next turn made the edit. The log holds both mode
  notes.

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

## Addendum, 18 December 2026: `exit_plan_mode`

- **The tool.** Claude Code's ExitPlanMode. It takes `plan` (Markdown) and is offered only while the
  session is in plan mode and someone can approve: a terminal `run`, or a `serve` client. Subagents
  never get it.
- **Approval.** The user approves through the approver, like any other approval: on the terminal, or
  as `approval/request` with `tool: "exit_plan_mode"` and the plan in the summary, cut at 4,000
  characters.
- **Approved.** The session's `ModeSwitch` turns plan mode off, keeping the permission mode. Before
  its next model call the loop:
  - gives back the editing tools;
  - logs the mode note ("plan mode off");
  - carries the plan out in the same turn.

  A resumed session reads the same note.
- **Rejected or unanswered.** Plan mode stays on, and the model is told to refine the plan or ask.
- **Serve fix found on the way:**
  - **Approvals:** on `serve --stdio` (and UDS), `session/attach` did not register the connection
    for broadcasts. Approval requests and `ask_user` questions therefore reached no client, and
    counted as denied. These connections now register on attach, as TCP connections did.
  - **Duplicate events:** a client that prompts a session it is attached to was sent each event
    twice, once directly and once by broadcast. The broadcast now skips that client.
- **Verified:**
  - `an_approved_plan_ends_plan_mode_and_the_same_turn_edits` and
    `a_rejected_plan_keeps_plan_mode_and_changes_nothing`, mutation-checked;
  - `a_stdio_client_that_attaches_receives_the_sessions_broadcasts`, mutation-checked;
  - `a_broadcast_skips_the_client_that_was_already_sent_it`.
  - **Live:** `serve --stdio --plan` with Gemini 3.5 flash lite. The model read the workspace and
    sent its plan, a client approved it, the model edited the file in the same turn and checked it.
    Each event arrived once.
