# ADR 0070: A program that calls MCP tools

Status: Accepted, 24 December 2026.

## Context

Every answer of an MCP tool goes to the model and stays in the conversation, also when it is only handed on to the next
call. "The price of each item on this list" costs a step and a full answer for every item. OpenCode 2.6 and Codex let the
model write a small program instead. For files and the web our shell already does this; it cannot reach an MCP server.

## Decision

- `run_program` takes JavaScript. `tool(name, arguments)` calls an MCP tool and returns its answer, parsed when it is
  JSON. The model reads what the program prints or returns, and which tools it called how often.
- It is offered only when two or more MCP tools are connected, and never in plan mode. Without them it costs no tokens.
- Each call takes the road of a direct one: `PreToolUse` and `PostToolUse` hooks, the permission rules, the question to
  the user, the stored files before the first change. A refused call throws inside the program. A program is no way around
  a rule.
- The engine is QuickJS inside our process, about 1 MB. It has no files, network, modules or timers; the only thing it can
  do is ask for a tool call. It may take 128 MB, compute for 20 s between two calls, and make 200 calls.

## Left out

- Our own tools (`read`, `grep`, the shell): the shell does that, inside the sandbox.
- Calls that run at the same time. `Promise.all` works and runs them one after the other, so two questions to the user
  never overlap.
