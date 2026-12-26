# ADR 0011 — Shadow-repository checkpoints and planned rewind

- **Status:** accepted; the git store is replaced by ADR 0090
- **Date:** 28 October 2026
- **Checkpoint:** C2.4
- **Crates:** `engine/crates/ram-checkpoint` (new)
- **Depends on:** ADR 0007 (tools and sandbox seam), ADR 0009 (crash recovery)

## Context

Every mutating tool call needs a point it can return to. The checkpoint
acceptance is specific: 100 restore cases pass, restore is byte-identical,
side effects are warned about before a rewind, and the user's git index is
never mutated.

The obvious implementation — stash or commit in the user's repository — fails
the last criterion. It mutates the index and refs, and a crash between the
index write and the ref update leaves the repository in a state the user did
not create. A `git worktree` per checkpoint is cheaper on objects but still
checks out into an index, and a plain directory copy has no deduplication and
gets slow on the first large workspace.

Two more constraints shape the design:

- The fork already requires a `git` binary. Adding an in-process
  object-database implementation (`gix`) would mean a second implementation of
  hashing, zlib framing and packfiles to keep byte-compatible with the CLI.
- A snapshot must record the worktree **as it is on disk**, not what a
  `.gitattributes` filter or `core.autocrlf` would produce on checkout.
  Otherwise a rewind silently rewrites line endings.

## Decision

### A new crate with a private shadow repository

`ram-checkpoint` owns a bare repository under the engine's data directory:

```text
<root>/gitconfig        empty global config
<root>/repo.git/        objects, refs/checkpoints/N, shadow-index
```

Every command runs with `GIT_DIR` and `GIT_INDEX_FILE` pointing inside that
store, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=<root>/gitconfig`,
`GIT_TERMINAL_PROMPT=0` and `GIT_OPTIONAL_LOCKS=0`. `GIT_WORK_TREE`,
`GIT_OBJECT_DIRECTORY` and `GIT_ALTERNATE_OBJECT_DIRECTORIES` are removed from
the inherited environment, so a parent process that exported them cannot
redirect the store at the user's repository. On Windows the child is spawned
with `CREATE_NO_WINDOW`.

The dependency direction is one-way: `ram-checkpoint` depends on no other
`ram-*` crate. `ram-tools` will call it at the checkpoint stage of the tool
pipeline in C2.7, not the other way round.

### The manifest is the checkpoint

A commit's tree holds one blob named `manifest`. The manifest lists every
file's path, git mode and blob id, plus the empty directories git cannot
represent. Paths are hex-encoded so spaces, quotes, newlines and unicode need
no escaping rules, and every path is validated before it can reach the
filesystem: no absolute paths, no `..`, no empty components, no drive
prefixes, and no first component of `.git`, `.jj`, `.ram` or `.ramharness`.

The commit history is linear and the ref name is the checkpoint id, so
`refs/checkpoints/7` is both the identity and the storage location. Listing
and loading read the manifest, so `files`, `bytes` and `empty_dirs` always
agree with what a rewind would restore.

### Snapshot content ignores filters

Content is written with `git hash-object -w --stdin-paths` and **no**
`--path`. That option is what would engage the attribute machinery; without
it, `.gitattributes`, clean/smudge filters and line-ending conversion cannot
touch the bytes. Symlink targets are hashed from `read_link`, and files whose
names contain a newline bypass the batch path.

The snapshot set uses the `ignore` crate with `git_ignore` and `git_exclude`
enabled but `git_global` and `parents` disabled. The set must be identical on
every machine and independent of the developer's global excludes. `.git`,
`.jj` and the shadow store are never entered; hidden files are included;
symlinks are recorded, never followed.

### Rewind is a plan the caller must acknowledge

`plan_rewind` returns a `RewindPlan` with `restore`, `delete`, `remove_dirs`,
`create_dirs`, `warnings` and a sha256 fingerprint over `(path, mode, blob)`.
`apply` revalidates every entry against the checkpoint manifest, re-walks the
workspace and compares the fingerprint, and refuses:

- `UnacknowledgedWarnings` when a warning exists and `acknowledge()` was not
  called;
- `StalePlan` when the workspace changed after the plan was made;
- `BlockedByDirectory` when a restore target became a non-empty directory;
- `Corrupt` when a plan entry does not match the checkpoint.

Restores stream from one long-lived `git cat-file --batch` process into a
temporary file in the destination directory, sync it, set the mode, and rename
it over the target. Symlinks are created at the temporary name and renamed, so
a link is restored rather than followed. Files that did not exist at the
checkpoint are deleted, directories the rewind emptied are pruned bottom-up,
and the checkpoint's empty directories are recreated.

Warnings cover what the snapshot cannot restore: ignored files that changed at
or after the checkpoint, a truncation notice when more than 200 did, and any
`SideEffect` the caller reports (a shell command, a path outside the
workspace, a git index change, anything else). Ignored files are left in
place; a rewind never deletes work it did not checkpoint.

## Alternatives considered

| Alternative | Why not |
| --- | --- |
| stash or commit in the user's repository | mutates the index and refs; fails "the user's git index is never mutated"; a crash leaves the repository dirty |
| `git worktree` per checkpoint | still writes an index and checks out a worktree; more moving parts for the same bytes |
| copy the tree to a directory | no deduplication, no compression, linear disk growth per checkpoint |
| `gix` object database in process | a second implementation of hashing, zlib and packfiles to keep byte-compatible |
| store the manifest as a tree | a tree cannot carry empty directories, sizes or the checkpoint label without extra objects |
| rewind by `git checkout -- .` | runs against the user's repository and index; filters and EOL conversion rewrite bytes |

## Consequences

- A checkpoint is ordinary git data. `git fsck`, `git cat-file` and
  `git log --git-dir <root>/repo.git refs/checkpoints` work for debugging
  without any engine code.
- `create` and `plan_rewind` hash every file in the snapshot set on every
  call. Git deduplicates the content, but the read cost is real; a stat cache
  or an mtime/size fast path is a later optimization, not a correctness
  requirement.
- Objects and refs accumulate. There is no pruning or garbage collection yet;
  it needs a retention policy before GA.
- Rewind restores the worktree only. The user's index, staged state, `HEAD`,
  branches and refs are deliberately out of scope, and the index invariance
  test locks that in.
- Paths that are not valid UTF-8 are refused. The fork's git utilities already
  carry non-UTF-8 support where it matters; the checkpoint manifest does not,
  and a refusal is safer than a lossy path.
- Symlink creation needs Developer Mode or elevation on Windows. The restore
  path returns `SymlinkUnsupported` rather than silently writing a regular
  file, and the integration test skips on a host that cannot create links.
- The store is not yet wired into the tool pipeline. `ram-tools`' prepare /
  execute split is the hook point, and the durable `tool.started` barrier plus
  the actor integration land in C2.7.

## Addendum, 19 December 2026: the engine's folders are skipped

- **The bug:** the walk went into a workspace's top-level `.ramharness` folder. Its paths then
  failed `validate_relative`, which reserves that folder, so the whole checkpoint failed. A
  workspace with project settings, skills or commands got no checkpoints at all, with only a
  warning ("checkpoint failed, continuing without one").
- **The fix:** top-level `.ramharness` and `.ram` folders, matched in any case, are skipped like
  `.git`. A checkpoint neither records nor restores them. A nested folder with the same name is
  an ordinary folder.
- **Verified:** `the_engine_folders_are_skipped_so_the_walk_succeeds`. A live run in a
  workspace with `.ramharness/skills` showed the warning before the fix.

## Addendum, 21 December 2026: rewinding an open session, and "Undo changes"

- **The bug:** the desktop app and the VS Code extension rewound with the `ramharness rewind`
  CLI while their `serve` process held the session open. On Windows the second process could not
  open the session index (`index.db-shm: Access is denied`), so undo failed.
- **`session/rewind {session_id, checkpoint?, apply?}`:** the server rewinds an open session
  through the session's own actor. A new `SessionCmd::WhenIdle` runs the restore between turns
  (a running turn gets `TurnBusy`), appends the `system.notice` and puts it in the model's
  history, so the next turn knows the files changed. A closed session is rewound as the CLI does.
  It returns `{checkpoint_id, plan, warnings, noop, applied}`; without `apply` it only plans.
- **The session root is left out of checkpoints.** With `--root` inside the workspace (the
  extension's tests use `.sessions`), a checkpoint recorded the live log and index and the
  restore tried to overwrite them. `CheckpointStore::excluding` now skips it, beside the store
  itself.
- **Clients:** VS Code shows "Undo changes" on a turn that has a checkpoint, asks for
  confirmation, and calls `session/rewind`. The desktop app's rewind uses it for a live chat and
  keeps the CLI for a closed one.
- **Verified:** `ram-server/tests/session_rewind.rs`, with the session root inside the
  workspace: a turn reads and overwrites a file, the plan alone changes nothing, the rewind
  restores it, the notice is logged, and the next turn's input carries it. **Live** with NIM
  (`RAMHARNESS_LIVE=1 RAMHARNESS_LIVE_PROVIDER=nim`): the extension's test "Undo changes
  restores the files a turn edited" passed.
