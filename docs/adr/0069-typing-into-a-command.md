# ADR 0069: Typing into a running command, and closing with one running

Status: Accepted, 24 December 2026.

## Context

A command read an empty input, so a program that asks a question had to be started again with its answers piped in, if it
allowed that. Codex can type into a running command.

## Decision

- `interactive: true` on a shell call starts it as a background job with its input open, and returns what it prints first.
  `job_input` types a line and returns what the program answers; `close` ends the input. The tool is offered only once a
  session has a job. Other commands still read an empty input: with an open one, a program that reads it would wait forever.
- What is typed goes through the policy as a command of the same shell. Otherwise an allowed `bash -i` would be a way
  around every rule. The command stays in the sandbox it was started in.
- There is no terminal behind it. A program that insists on one says so.

## Closing

A session waited for its background commands before it closed, up to their limit of ten minutes, because they were told to
stop only afterwards. `exec` and `run` seemed to hang after their answer whenever the agent had left a server running. They
are now stopped first.
