# ADR 0046: Agent teams

Status: Accepted, 19 December 2026.

## Context

Claude Code's experimental agent teams have a lead session start teammates. Each teammate:
- is a full agent with its own context;
- works in parallel;
- shares a task list;
- talks with the lead and the other teammates by message.

A subagent (`task`, ADR 0020) returns only to its caller. It ends with its answer.

ramharness had subagents and `send_message`, which continues a finished subagent. It had no
way for agents to work at the same time and talk while they do. The TeammateIdle hook event was
the last hook event missing.

## Decision

- **On only by request.** `RAMHARNESS_AGENT_TEAMS=1`, or Claude Code's
  `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, gives a top-level session a team. Subagents and
  teammates never get one.
- **Teammates are sessions.** `spawn_teammate {name, prompt, subagent_type?}` starts
  `<lead>-team-<name>` in the background (`crate::team::drive`):
  - it has its own event log, under the same root as the lead;
  - it uses the lead's provider, policy, approver and current mode;
  - `subagent_type` applies an agent definition as `task` does: its prompt, its tools, and its
    `model` route.

  A team has at most 8 teammates. Teammates cannot start teammates or subagents.
- **Messages.** `send_message {to, message}` leaves a message in the member's inbox
  (`ram_agent::team::Inbox`).
  - The lead's `send_message` reaches a teammate by name, besides subagent ids. A teammate's
    reaches `lead` or another teammate.
  - A working member reads its inbox before each step, as one logged `team` note, so the
    model sees it and a resumed session has it.
  - An idle teammate's next message starts its next turn.
- **Going idle.** When a teammate's turn ends, the lead's TeammateIdle hooks run with
  `{teammate_name, team_name, last_assistant_message}`.
  - Exit 2 or `decision: "block"` gives the reason back as the teammate's next prompt, at most
    5 times in a row. `continue: false` lets it go idle.
  - When idle, the teammate's final reply reaches the lead:
    `[message from NAME] [idle; its final reply] ...`.
- **Waiting.** A lead whose model replies without a tool call while teammates work does not end
  its turn. It waits for the next message, reads it, and goes on. Esc still interrupts, and
  `run` and `chat` see the team's work through. `team_wait {timeout_secs?}` waits explicitly
  (default 10 minutes, at most 30). It returns the messages and who is still working.
  - Live, Gemini 3.5 flash lite would not end its turn to wait. It polled with `echo`, up to
    18 times. Given `team_wait`, it called that instead.
- **No stop tool.** Live, the same model stopped teammates it had just started, and once forced
  the stop past a guard, then answered without their results. Claude Code gives the lead no
  stop tool either, so teammates stay until the lead's session closes. An idle teammate costs
  nothing until a message wakes it.
- **Task list.** The tools are `task_create {subject, description?, blocked_by?}`,
  `task_list`, `task_get {id}` and `task_update {id, status?, owner?}`. The list is kept in
  `<root>/teams/session-<first 8 of the lead's id>/tasks.json`. One process holds a team, so a
  mutex takes the place of Claude Code's file lock.
  - **Statuses:** `pending`, `in_progress` and `completed`.
  - **Claiming:** a task is claimed by setting its owner (`"me"`). Starting an unowned task
    claims it. A task someone else owns cannot be taken, except by the lead, which may assign.
  - **Dependencies:** a task waits for its `blocked_by` tasks and cannot start until they are
    completed. Completing one unblocks the tasks that wait on it.
  - **Hooks:** TaskCreated and TaskCompleted hooks run with `{task_id, task_subject,
    task_description, teammate_name, team_name}`, and a block refuses the change.
- **Config.** `config.json` beside the tasks lists the members: their names, session ids
  (`agent_id`) and types. The lead's type is `team-lead`.
- **Lifetime.** Dropping the lead's tools (its session closing) stops every teammate.
  Teammates are not restored when the lead's session is resumed, as in Claude Code. The task
  list is kept.

## Not done

- In-process panes for teammates in `chat`, and split panes. The lead's log shows their
  messages; each teammate's log has its own work.
- Plan approval requests from teammates, and shutdown requests a teammate may refuse.
- `teammateMode` and `--teammate-mode`.

## Verified

- **Tests:**
  - `a_lead_and_a_teammate_share_tasks_and_messages` (server, end to end, scripted model):
    - the lead creates a task and starts `alice`;
    - alice claims and completes the task and messages the lead;
    - a TeammateIdle hook blocks once, so her first final reply never reaches the lead;
    - the lead's turn waits while she works, then ends with her message and her final reply;
    - `tasks.json` and `config.json` hold the results.
  - `tasks_are_claimed_once_and_wait_for_what_blocks_them`: claiming, taken tasks, `blocked_by`,
    unblocking, the TaskCreated refusal, and the list read back from disk.
  - `team_wait_returns_messages_as_they_come`, `messages_go_to_the_named_member`, and the inbox
    tests in `ram_agent::team`.
- **Mutation checks**, each failing its test:
  - a lead that does not wait;
  - ignoring the TeammateIdle block;
  - no claim on start;
  - no taken-task check;
  - no `blocked_by` check;
  - no TaskCreated hook;
  - a `team_wait` that does not wait.
- **Live** with Gemini 3.5 flash lite (`run`, two teammates, one reading `notes.txt` (7 lines)
  and one reading `colors.txt` (last word `blue`)):
  - twice: `spawn_teammate` ×2, `team_wait` ×2, then `LINES=7 LAST=blue`;
  - the lead read neither file;
  - each teammate had its own session log, and `config.json` listed both.

## Addendum (19 December 2026): teammates in `chat`

Claude Code lets the user cycle through teammates and message one directly. `chat` now does the
same:
- **Team line.** It lists the teammates under the editor. ● means working and ○ means idle.
- **Viewing.** Shift+Down and Shift+Up move the view to a teammate and on, and back to the lead.
  The viewed teammate's turns, tool calls, results and replies are shown under its name.
  - A first look starts at its latest turn.
  - After that, the chat shows each new event once, read every second with `session/events`.
- **Writing.** What the user types while viewing a teammate goes to it with `team/message`, also
  during the lead's turn. Slash commands still go to the chat.

The server keeps a `TeamDirectory` of each lead session's team. That directory serves two
methods:
- `team/list` returns the members, their session ids and whether each is working.
- `team/message` delivers a message from `user`.

Teammate panes in separate terminals (tmux) are not done: `chat` is one inline view.

Evidence:
- The integration test now checks `team/list` and `team/message` too. An unknown name is
  refused, and idle alice's next turn starts with `[message from user] PING-USER`.
- Two UI tests: `shift_down_views_teammates_and_typing_goes_to_the_viewed_one` and
  `the_team_line_and_a_viewed_teammates_activity_are_shown`.
- `the_chat_views_a_teammate_and_writes_to_it` runs the chat loop against a real server and a
  scripted model:
  - the lead starts alice;
  - Shift+Down views her and shows her first turn;
  - the typed message reaches her;
  - her reply appears under her name.
- Mutation checks each made a test fail:
  - not registering the team;
  - Shift+Up moving forward.
