# ADR 0047: Moving a session into a worktree and back

Status: Accepted, 19 December 2026.

## Context

Claude Code's EnterWorktree tool makes a git worktree and moves the running session into it.
ExitWorktree moves the session back to where it started. It either keeps the worktree or removes
it.

ramharness had worktrees only at the start of a run (`--worktree`, ADR 0023) and for subagents.
A session's agent is built for one folder: its tools, sandbox, policy, hooks, skills, language
servers and checkpoints all depend on that folder. Moving the session means building them again.

## Decision

The main agent of a session gets two tools.

- `enter_worktree` takes an optional `name`. It makes `<root>/worktrees/<name>` from HEAD on
  the branch `ramharness/<name>`. A `WorktreeCreate` hook can make the worktree instead.
- `exit_worktree` takes `action` (`keep` or `remove`) and `discard_changes`. It is offered only
  while the session is in a worktree. `remove` refuses while the worktree has uncommitted changes
  or new commits, and lists them, unless `discard_changes` is true. A worktree that a hook made
  can be removed only by a `WorktreeRemove` hook.

Subagents and teammates do not get these tools.

**How the move works:**
1. The tool asks the loop to end its turn after the step (`TurnEnd`).
2. A tool that ends the turn runs alone. If the step also holds other calls, they are not run,
   and each says so.
3. The session's provider is `Relocating`. When the move happens, it builds a fresh agent for the
   new folder in the session's current mode.
4. The same turn then goes on in the fresh agent. The agent receives the prompt and every step so
   far, rebuilt from the turn's events, followed by a note that names the new folder.

**Removal waits for the old agent.** `remove` deletes the worktree only after the old agent is
dropped. On Windows, the old agent's open handles made `git worktree remove` fail on the folder
itself, after git had already emptied and unregistered it. `Worktree::remove` now finishes such
a half-done removal too.

**Resume.** The session keeps its worktree in `worktree.json` beside its log, so a resumed
session opens in the worktree again. If the folder is gone, the session opens in the workspace.

Slash commands and `UserPromptExpansion` hooks are read from the folder the session works in.

## Consequences

- A move rebuilds the session's agent. MCP servers, language servers and teammates restart in
  the new folder.
- The actor still records one turn. Its history holds every step from both sides of the move.
- Up to 4 moves can happen in one turn.

## Evidence

- `a_session_moves_into_a_worktree_and_back` (ram-server) runs with a scripted model:
  - A `write` sent in the same step as `enter_worktree` does not run.
  - The fresh agent sees that refusal and the move's result.
  - Its own write lands in the worktree; the workspace is untouched.
  - `exit_worktree` is offered only inside the worktree.
  - `remove` is refused while the worktree has changes, then succeeds with `discard_changes`.
    The folder, the branch and `worktree.json` are gone afterwards.
- `a_resumed_session_opens_in_its_worktree_while_it_exists` (unit) covers resume.
- Mutation checks each made the integration test fail:
  - removing before the old agent is dropped;
  - offering `exit_worktree` everywhere;
  - leaving out the turn end;
  - not running such a tool alone;
  - not carrying the steps forward.
- Live run on Gemini 3.5 Flash Lite: `enter_worktree`, then `write` (inside the worktree), then
  `exit_worktree keep`, then a final reply naming the worktree's path, in 5 model calls. An
  earlier live run, before the steps were carried forward, showed the model losing track after
  the second move and making worktrees by hand with `git`. That run is why the steps are carried.
