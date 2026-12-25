# ADR 0065: A turn is not given up, and nothing long is lost

Status: Accepted, 24 December 2026. From reading OpenCode, Codex and Claude Code
([other-harnesses.md](../other-harnesses.md)). Changes ADR 0022 (time limits) and the summary of ADR 0063.

## Context

Five things ended a turn or lost work where the others go on: a reply cut at the output limit, a connection that broke, a
call with a number sent as text, a command past its time limit, and an output too long to show.

## Decision

- **A reply that was cut or broke off is continued.** What was said stays in the log, a `[harness]` note asks for the rest,
  and the answer is all parts together. After three in a row the turn ends. A stream counts as broken when it ends
  without a finish reason, `[DONE]` or usage. A call that was cut is never run.
- **A provider that cannot be reached is tried 6 times, about 30 s; one on the same network 3 times.** With fallback
  models set, the first model gets 3, since the next one is waiting.
- **Arguments are repaired against the tool's schema** when there is one way to read them, before they are logged, checked
  or run. Permissions therefore see what will run.
- **A shell command past `timeout_ms` becomes a background job**, for ten minutes at most (seven days since
  [ADR 0085](0085-found-by-using-it.md)). This holds for a command that is
  alone in its step; beside others it is stopped as before.
- **A long output is kept whole** in `~/.ramharness/outputs/<project>/` for seven days, up to 2 MB. The model sees start and
  end, 20,000 bytes instead of 30,000. Only the folder of the same project can be reached, and only for reading (commands: ADR 0066).
- **The summary is asked for in the conversation itself** when the last call found at least half its input in the cache.
  Else the separate, shortened request stays, because without a cache it is the cheaper one.
- **An `AGENTS.md` or `CLAUDE.md` in a subfolder** is added as a note when the first file there is read, once per chat.
- **MCP:** pictures are shown, a server's instructions go into the prompt (2,000 characters), changed tool lists are read
  again at the next turn, and a call may take ten minutes or the server's `timeout`. A server that stopped is started
  again by the next call to it. The call that was lost is not repeated, since it may have done its work. A server that
  stops again before a call works is left alone for 5 seconds, then 10, up to about three minutes.
- **`grep` takes `files_only`:** the paths that match and how many lines in each.

## Consequences

Tests in `ram-agent/tests/loop.rs`, `jobs.rs`, `patience.rs`, `ram-tools/tests/dispatch.rs` and `ram-mcp/tests/hub.rs`. No
benchmark has been run on these changes, so nothing is claimed about scores or cost.

## Addendum, 25 December 2026: pictures

NVIDIA's check of pictures was down for a while: each request with one failed or stayed silent for ten minutes, and text went on
working. As the picture stays in the conversation, so did every later step. After the second failure (the first, when it was
silence) the request now goes out without its pictures, each replaced by a word that says so. When that is answered, pictures
stay out for five minutes and are then tried again. A request with pictures waits in a provider's queue for three minutes at most.
