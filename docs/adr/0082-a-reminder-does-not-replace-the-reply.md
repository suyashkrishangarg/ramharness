# ADR 0082: A reminder does not replace the reply

Status: Accepted, 25 December 2026.

## Context

When the agent finishes while something it started still runs, it is reminded once. It then stopped the job and wrote its reply again,
shorter, and the shorter one was the result of the turn. In one run on a large codebase a reply of 3,900 characters, with the output that
had been asked for, became one of 1,900 without it. Since ADR 0080 servers stay up, so the reminder comes more often.

## Decision

- The reminder says that the user has the reply, and asks only for what to add to it.
- The result of the turn is the first reply followed by the addition. If the later text is at least as long as the first, it stands alone:
  the model then had something new to say, such as the outcome of a build it waited for.
- A message the user sends meanwhile starts a new reply.

## Evidence

1 of 17 recorded runs on large codebases lost its reply this way. The effect on scores was not measured yet.
