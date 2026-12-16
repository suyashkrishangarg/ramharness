# ADR 0023 — Worktree isolation, and git in the sandbox

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, worktrees)
**Owner:** Suyash

## Context

Parallel agents that edit the same files collide. Claude Code isolates a subagent in its own git
worktree. Testing this live showed something more basic: **git did not run at all under the
MXC sandbox**, in any repository. `.git/config` was a denied path, which blocks reads too, and git
exits at once without its config:

```
fatal: unable to access '.git/config': Permission denied
```

Meanwhile the standard prompt tells the model to use the shell for git.

## Decision

- **`ram-server::worktree`**:
  - `create(workspace, parent, name)` runs `git worktree add -b ramharness/<name>
    <parent>/<name> HEAD` for the workspace's repository. When the workspace is a folder inside
    the repository, the agent works in the same folder of the worktree.
  - `finish()` removes an unchanged worktree and its branch (no uncommitted files and the same
    `HEAD`). It keeps a changed one, and returns its path and branch.
  - Worktrees live under `<sessions root>/worktrees/`, outside the workspace.
- **`task {isolation: "worktree"}`**: the child session's workspace is a worktree named after the
  child session (`<parent>-task-<n>`). The tool result ends with
  `[subagent session …; worktree kept with changes: <path> (branch …)]` or
  `…; worktree removed: no changes`.
- **`run --worktree [NAME]`** does the same for a whole run. `exec --worktree` now runs on the
  actor instead of the legacy loop.
- **Git works in the sandbox (`ram-tools::policy::workspace_policy`):**
  - `.git/config` and `.git/hooks` are now read-only roots instead of denied paths, when they
    exist. Missing ones stay denied, so the agent cannot create them. Writing them could run code
    outside the sandbox later (hooks, `core.fsmonitor`), so read-only keeps that protection.
  - The file tools still refuse protected paths. Their denial is explained directly, no longer
    from the sandbox policy.
  - In a linked worktree, the repository's shared git folder (found through the `.git` file's
    `gitdir` and `commondir`) is a writable root, with its `config` and `hooks` read-only. This
    is the same grant a normal repository's `.git` gets.
- **`edit` with an empty `old_string` creates a missing file.** On an existing file it is still
  refused. The standard profile has no `write` tool, and the 2B model kept calling `edit` with
  an empty `old_string` to make files: 17 times in one run, and again in the hooks run of ADR
  0021. It rarely gets the `apply_patch` "Add File" format right.

## Evidence

- **`worktree.rs` unit tests:**
  - An unchanged worktree is removed with its branch.
  - A changed worktree is kept, and the workspace is untouched; a workspace folder inside the
    repository maps to the same folder.
  - A folder outside git is refused.
- **`ram-tools` policy test:** a linked worktree, from its root or from a folder inside it, gets
  the shared git folder as writable with `config` and `hooks` read-only. A normal repository
  gets no extra root, and its own `config` is read-only, not denied.
- **`ram-server/tests/git_sandbox.rs`, run on the MXC backend:** in a repository and in a linked
  worktree, `git add` and `git commit` succeed, and a write to `.git/config` is refused with the
  file unchanged.
- **`ram-server/tests/subagents.rs`:** a worktree subagent's `apply_patch` lands only in the
  worktree, and the parent reads `worktree kept with changes` and the branch.
- **`ram-tools/tests/edit.rs`:** an empty `old_string` on an existing file is refused with the
  file unchanged; on a missing path it creates the file and its folders.
- **`run --worktree smoke` with the echo provider:** the worktree was created, then removed with
  its branch.
- **Live (16 December 2026):** "have a worktree subagent create `feature.txt` and commit it".

  | Run | Result |
  | --- | --- |
  | Qwen 4, before the git fix | file created; git failed on `.git/config`. The child then spent the run trying to get around the sandbox (deleting `config`, hard links, renaming `.git`). Every attempt was refused |
  | Qwen 4, after | correct in 37 s: commit `add feature` on `ramharness/<id>-task-1`, main workspace clean, path and branch reported |
  | 2B, before `edit` creates files | `isolation` set correctly, but the child could not create the file (empty `old_string`, malformed patches) |
  | 2B, after | the child created and committed the file on its branch, main clean, but kept working until the 420 s limit |

  A normal repository under MXC failed the same way before the fix (`git status` with Qwen 4):
  `fatal: unable to access '.git/config'`.

## Consequences

- Kept worktrees and their branches are the user's to merge or remove. Nothing removes them
  automatically.
- Not done yet:
  - Worktrees for `serve` sessions.
  - A command that merges and cleans up a worktree.
  - Copying uncommitted changes into a new worktree.
- When an agent hits a protected path, its next move can be to try to defeat the protection
  rather than report it. A policy refusal should say plainly that it is final; follow-up.
