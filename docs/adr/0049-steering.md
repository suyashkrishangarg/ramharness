# ADR 0049: Steering a running turn

Status: Accepted, 19 December 2026.

## Context

A turn can run for many steps. Before this change, the user had two choices while a turn ran:
- interrupt it (Esc, `session/cancel`) and lose the work in progress;
- queue a prompt for after it ends, by which time the agent may have gone the wrong way.

Claude Code lets the user type while the agent works, and the agent reads the message at its
next step. Other agent servers (for example HarnessAgent v2) expose three verbs: prompt, steer
and cancel. ramharness had prompt and cancel.

## Decision

`session/steer` takes `session_id` and `message`. It delivers the message to the turn that is
running in that session.

- **When the loop reads it.** The loop reads queued messages at the start of each step, before
  the model call. They go in as one note (`context.note` with source `steer`), one line per
  message: `[the user, while you worked] <message>`. Notes are logged, so a resume keeps them.
- **A late message.** A message can arrive during the last model call, the one that would end
  the turn. The loop checks once more before it ends the turn. If a message is waiting, the turn
  goes on with it.
- **No turn running.** The method is refused: "no turn is running in session X: send it with
  session/prompt". An empty message or an unknown session is refused too.
- **No lost messages.** The last check and the closing happen under one lock (`Running::finish`).
  A message sent from then on is refused rather than accepted and never read. The client then
  sends it as the next prompt. After that check, a team lead's wait or a Stop hook can still
  continue the turn. Steering stays closed for the rest of that turn, so those messages also go
  as prompts.
- **Who reads it.** Only the session's main agent. Subagents and teammates have their own
  channels (`send_message`, `team/message`).

**In `chat`:**
- Enter during a turn steers it. The message shows as a dim `↳ message` line in the
  transcript.
- If the server refuses it because the turn just ended, it is queued and sent as the next
  prompt, as before.
- A slash command typed during a turn is still queued for after the turn.

## Consequences

- The user can correct course without losing a turn's work.
- A steer costs nothing until the next step, and it adds no extra model call. The exception is a
  late message, which needs one more call to be answered.

## Tests

- `ram-agent` unit tests (`steer.rs`):
  - messages are taken only while a turn runs;
  - a finishing turn takes the last messages, or closes in the same step, and the count never
    drops below zero.
- `ram-agent/tests/steer.rs`:
  - a steer sent during a step reaches the next model call;
  - a steer sent during the last call keeps the turn going, and steering is closed afterwards;
  - without a steer, the turn ends as before.
- `ram-server/tests/session_steer.rs`:
  - refused while idle, for an unknown session and for an empty message;
  - accepted while the model's first answer is held, and the next request carries it.
- Chat tests:
  - Enter during a turn gives `Steer`, and a slash command is queued;
  - a refused steer is queued, and the `↳` line and the queue line show.
- Mutation checks:
  - removing the step-start read fails the step test;
  - removing the last check fails the late-message test.
