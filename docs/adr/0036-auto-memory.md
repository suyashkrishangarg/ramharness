# ADR 0036: Auto memory

Status: accepted, 18 December 2026

## Context

Claude Code keeps a per-project memory folder: an index file loaded at session start, and one
note per fact, which the agent writes as it learns things about the user and the project.
ramharness had `AGENTS.md` and memory files a person writes (`ram-context`), but nothing the agent
kept for itself across sessions.

## Decision

- **Where:** `~/.ramharness/projects/<workspace key>/memory`, outside the workspace, so a
  repository never sees or ships it. The key is the one session folders already use.
  `RAMHARNESS_USER_HOME` moves it with the rest of the user folder.
- **Index in the prompt:** `MEMORY.md` holds one line per memory,
  `- [name](name.md) — description`. At session start, up to 200 lines go into the system prompt,
  after short instructions on what is worth saving. An empty folder gives "No memories yet." The
  index is read once, so the prompt stays the same, and cache-stable, for the whole session.
- **The `memory` tool** (`ram-agent/src/automemory.rs`):
  - `save` takes `name`, `description` and `content`, writes `<name>.md` with front matter, and
    adds or updates its index line;
  - `read` returns a note;
  - `delete` removes a note and its index line.
  - Names are lower-case kebab case, 1 to 64 characters, so a name cannot leave the folder. A
    description is required. Notes are capped at 16 KB.
  - It writes nowhere but its folder, so it has no policy class and needs no approval.
  - It is deferred behind `tool_search` (ADR 0030): one prompt line until the model needs it.
- **When:** only in the standard profile, and not in subagents, which return their findings to
  the parent instead. `RAMHARNESS_AUTO_MEMORY=0` turns it off.

## Verification

- Unit tests: save, update, read and delete; index lines; bad names and missing descriptions
  refused; the prompt section with and without memories.
- Live, NIM Super VL, two sessions on one project:
  - In the first, the user asked to remember a commit-message rule. The model's first call
    guessed `{key, value}` without loading the deferred schema. The error's remedy put it right,
    and the note was saved. Since then, the prompt section and every error give the call shape.
  - The second session read the note and followed it (an imperative message of 44 characters),
    and saved a new fact. All six tool calls succeeded.
- `ram-server/tests/auto_memory.rs`: a scripted model saves a memory in one session. The next
  session's first request carries the index line, and the workspace stays empty.

## Consequences

- Memory is per user and per project, never committed. Moving a checkout to another path gives it
  a new key, so it starts empty, as in Claude Code.
- A note can be wrong. The prompt tells the model to read a note before relying on its details
  and to delete one that proves wrong.
