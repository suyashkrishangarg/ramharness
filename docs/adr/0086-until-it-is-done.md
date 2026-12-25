# ADR 0086: Work goes on until it is done

Status: Accepted, 26 December 2026.

## Context

A turn ended with the first reply that called no tool. For a job of many hours that is the wrong moment: models say "done" with a
part missing, stop after the first of several parts, or ask whether they should go on. The turn also had 200 steps and four summaries at
most, and a provider that was away for longer than about a minute ended it. Somebody had to be there to type "go on".

## Decision

`/goal TASK` in any prompt, or `--check`, `--until` and `--for` on the command line, make a turn that ends only when its work does.

- **The checks run first.** Each `--check "npm test"` runs in the session's own sandbox after every reply, with its hooks, policy and
  approvals. A failing one goes back to the agent with the end of its output.
- **Then somebody else looks.** The same model, in a new conversation that holds only the request, the reply and the read-only tools,
  compares the files with the request point by point. What it finds missing goes back as well. `--until "..."` says in the user's words
  when the work counts as done.
- **Time is the limit, not steps.** 24 hours unless `--for 30m`, `8h` or `2d` says otherwise. When it is over the agent has ten steps to leave the files
  in a state that works, and to say what is open. Summaries are not counted.
- **An outage is waited out:** after the usual tries, again in 1, 2, 4, 8 and then every 15 minutes. A refused key or a bad request is not.
- **It asks only when it must.** The agent decides small questions itself and names them at the end. A reply that asks for something only
  the user can give ends the turn as "needs your answer".
- **It does not go on for nothing.** Two replies in a row without any work, or the same thing missing four times in a row, end it.
- **The last line tells the truth**: `[goal] Done:` or `[goal] Not finished:`, with the reason. `ramharness run` exits with 1 for the second.

It is one turn: Esc stops it, a message sent meanwhile steers it, and it may start background commands and subagents.

## Limits

- The second look reads files; it runs nothing. Whether a program works is a matter for `--check`.
- It is made by the same model, which can miss what it missed before. A check is the stronger half.
- When ramharness itself is closed the goal ends. Resume the session and send `/goal` again; the conversation is still there.
- The computer is kept awake while a goal runs. The screen may turn off; closing the lid of a laptop still sends it to sleep and pauses the work.
