# ADR 0030 — Deferred tools and `tool_search`

**Version:** 1.0
**Date:** 18 December 2026
**Status:** Accepted (owner direction: "if Claude Code does it then we also do the same")
**Owner:** Suyash

## Context

Every model call resends the system prompt and every tool schema. In the Lab's 52 Super VL runs
(`harness/.runs/r5-supervl`), 84% of all input tokens were the first call's context resent at
each step; tool outputs were a small share. In about 3,000 tool calls across every Lab run,
models called `web_fetch` and `todo_write` never and `forget` 7 times, yet their schemas cost
about 480 tokens on every call. MCP servers make this worse: one server can bring dozens of
tools.

Claude Code solves the same problem with tool search: rarely used tools are named in the
prompt, and the model loads their schemas when it needs them.

## Decision

- **Deferred** (`ram_agent::deferred`): `web_fetch`, `todo_write` and `forget`, and MCP tools
  once their schemas would take more than 10% of the context window (Claude Code's `auto`).
  Standard profile only; the minimal profile keeps every tool.
- **The system prompt** names each deferred tool with the first sentence of its description.
- **`tool_search {query, max_results?}`** loads tools: `select:a,b` by name, other words by
  name and description. Its answer starts `Loaded tools: a, b.`; the schemas are sent from the
  next step on. A deferred tool the model calls without loading still runs, and counts as
  loaded.
- **The loaded set is read from the transcript** (`loaded_in`): the `Loaded tools:` lines of
  `tool_search` answers, and direct calls. A resumed or replayed session offers the same tools,
  and the prompt is rebuilt from the profile the same way (`initial_messages`).
- **`task` stays loaded**, as Claude Code's Agent tool does: its schema lists the custom agent
  types.
- **`RAMHARNESS_TOOL_SEARCH`**: `auto` (default), `on` (also defer every MCP tool), `off`.

## Measurements

Lab A/B on the 24-task coding suite, Super VL on NIM, same binary, run side by side
(18 December 2026, `harness/.runs/ts-off` and `ts-auto`):

| `RAMHARNESS_TOOL_SEARCH` | Passed | Total tokens | Median tokens per task | Median steps |
| --- | --- | --- | --- | --- |
| `off` | 24/24 | 1,412,843 | 46,826 | 9.5 |
| `auto` | 23/24 | 1,074,994 | 43,291 | 9 |

The one failure (1011) wrote tests that passed but missed the planted width bug; that run used
only `list_dir`, `glob`, `read`, `edit` and `pwsh`, and needed no deferred tool, so it is
model variance, not the deferral. No run in either arm called `tool_search`, `web_fetch`,
`todo_write` or `forget`.

## Consequences

- Each call carries about 480 fewer tokens of schema, and an MCP-heavy session much more.
- A model that needs a deferred tool spends one step loading it.
- Compaction can drop a `tool_search` answer; the model then loads the tool again.

## References

- `engine/crates/ram-agent/src/deferred.rs`
- `engine/crates/ram-agent/src/agent_loop.rs` (`deferral`, `initial_messages`, `run`)
- `engine/crates/ram-agent/tests/loop.rs` (`a_deferred_tool_is_listed_then_loaded_by_tool_search_and_replays`)
- ADR 0022 addendum (job tools appear with the first job)
