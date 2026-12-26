# Checkpoints and rewind — C2.4

- **Status:** done
- **Date:** 28 October 2026
- **Checkpoint:** C2.4 — checkpoints and git
- **Crate:** `engine/crates/ram-checkpoint`
- **Entry point:** `CheckpointStore`
- **Tests:** `engine/crates/ram-checkpoint/src/*.rs` (unit),
  `engine/crates/ram-checkpoint/tests/restore.rs` (integration)
- **Decision record:** ADR 0011

## 1. The two invariants

A checkpoint is a snapshot of the workspace taken before a mutating call.
Rewind restores it. Two properties matter more than speed or storage:

1. **The user's repository is never touched.** The snapshot lives in a store of
   its own and no other program takes part (ADR 0090).
2. **A rewind cannot silently lose work.** Files the checkpoint does not cover
   (ignored files, caller-reported side effects) become warnings, and `apply`
   refuses a plan whose warnings were not acknowledged.

## 2. Layout

```text
<root>/store/
  packs/<time>-<process>.pack   contents, each once, zstd, named by SHA-256
  records/<id>                  one checkpoint: when, label, manifest
  known-files                   what the last snapshot found
<root>/repo.git/                only checkpoints from v0.8.0 and before
```

`CheckpointStore::open(workspace, root)` canonicalizes both paths and creates
what is missing. The store may live inside the workspace; the walk skips it.

A pack is `RAMPACK1`, one zstd frame per content, a list of what is where, the
length of that list and `RAMPACK1` again. It is renamed into place when it is
whole and synced. A checkpoint made in git is copied over when it is first used.

## 3. Manifest

The manifest is a UTF-8 text blob:

```text
RAMHARNESS-CHECKPOINT 1
files 2
100644 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 0 612e747874
100755 f328e4d9d04c31d0d70d16d21a07d1613be9d577 13 6469722f622e7273
dirs 1
656d707479
```

- mode is `100644`, `100755` or `120000`;
- blob is the SHA-256 of the exact bytes (a git object id in old checkpoints);
- size is informational and drives `Checkpoint::bytes`;
- paths are hex-encoded, so spaces, quotes, newlines and unicode are
  unambiguous.

`Manifest::new` sorts and deduplicates, then validates: paths must be relative,
must not contain an empty component, `..`, a drive prefix or a NUL, and the
first component must not be `.git`, `.jj`, `.ram` or `.ramharness`. `decode` is
strict about the header, the counts and trailing data.

Empty directories are recorded separately because a list of files cannot show them.
A checkpoint therefore restores files, symlinks, the executable bit and empty
directories.

## 4. What is checkpointed

The snapshot set is what a careful `git add -A` would record:

- every tracked and untracked file that is not ignored;
- `.gitignore` and `.git/info/exclude` semantics apply, but not the user's
  global excludes and not parent directories — the set must be identical on
  every machine;
- hidden files are included;
- `.git`, `.jj` and the store are never entered;
- symlinks are recorded by target, never followed;
- empty directories are recorded.

Several threads read, hash and compress; one writes the pack. Files over 8 MiB
are copied through without being held in memory. No filter, `.gitattributes`
rule or line-ending conversion rewrites a byte.

## 5. Rewind

```text
plan_rewind(id, side_effects) -> RewindPlan
        |
        +-- restore      files whose bytes or mode differ
        +-- delete       files that did not exist at the checkpoint
        +-- remove_dirs  empty directories created after the checkpoint
        +-- create_dirs  empty directories the checkpoint recorded
        +-- warnings     what the checkpoint cannot restore
        +-- fingerprint  sha256 over (path, mode, blob)
        |
   acknowledge() when warnings exist
        |
     apply(plan) -> RewindOutcome
```

`apply` refuses a plan in four cases:

- a warning exists and was not acknowledged (`UnacknowledgedWarnings`);
- an entry does not match the checkpoint manifest (`Corrupt`) — the plan is
  data, so it is revalidated, not trusted;
- the workspace changed after the plan was made (`StalePlan`);
- a restore target is now a non-empty directory (`BlockedByDirectory`).

Restores are atomic per file: the content streams from its pack into a
temporary file in the destination directory and is hashed on the way, the file
is synced, the mode is set, and the temporary is renamed
over the target. Symlinks are created at the temporary name and renamed, so a
link target is restored rather than followed. A link standing where the
checkpoint had a regular file is replaced by the file; only a real directory in
the way blocks the restore, and only when it is not empty.

After the deletes, directories the rewind emptied are pruned bottom-up. Pruning
stops at the workspace root, the store, any directory the checkpoint
still needs, and any directory that is not empty.

## 6. Warnings

| Warning | Meaning | Effect |
| --- | --- | --- |
| `UncheckpointedFile` | an ignored file changed at or after the checkpoint | left in place |
| `UncheckpointedFilesTruncated` | more than 200 ignored files changed | list capped |
| `ExternalSideEffect` | the caller reported a shell command, a path outside the workspace, a git index change or anything else | nothing is undone |

The ignored-file scan is a second, unfiltered walk. A file is reported only when
its mtime is at or after the checkpoint's commit time (whole seconds are
recorded, so the comparison is deliberately inclusive). Pre-existing build output
does not nag; newly generated output does.

`SideEffect` is the caller's channel for what the filesystem cannot show:

```rust
store.plan_rewind(id, &[
    SideEffect::Shell { command: "npm install".into() },
    SideEffect::Path { path: "/etc/hosts".into(), reason: "edited".into() },
    SideEffect::GitIndex,
])?;
```

## 7. Why not the user's git

| Option | Why it was rejected |
| --- | --- |
| stash / commit in the user's repo | mutates the index and refs; a crash mid-operation leaves the repository dirty |
| `git worktree` per checkpoint | cheap refs, but a checkout still touches the index and the worktree |
| copy the tree to a directory | no deduplication, no compression, slow for large workspaces |
| a bare git repository of our own (until v0.8.0) | without git installed there was no undo; several programs started a turn |

## 8. Evidence

`cargo test -p ram-checkpoint`: **48 tests, 0 failed** (41 unit, 7 integration).

- **100 restore cases** (`one_hundred_restore_cases_are_byte_identical`, seeds
  0–99): each case builds a workspace from a fixed name pool and a content pool
  (empty, binary with NUL and `0xff`, CRLF, BOM, emoji, 3000 bytes, no trailing
  newline), adds an optional empty directory, checkpoints, applies 1–4 random
  mutations (modify, delete, add, rename, truncate, write an ignored file,
  create an empty directory), rewinds, and compares every file's bytes and the
  complete directory set. Ignored files must still exist afterwards. The suite
  runs in under a second (74 s when git kept the contents).
- **The user's index is never mutated**: after checkpoint, edit and rewind,
  `.git/index` and `.git/HEAD` are byte-identical, `git ls-files -s` and
  `git for-each-ref` are unchanged, and the set of paths under `.git` is
  unchanged (the shadow store wrote nothing there).
- **No filters or EOL conversion**: a workspace with
  `* text eol=crlf` and `*.bin filter=retype` stores the worktree bytes
  verbatim (the copy equals the original including `\n`, NUL and `0xff`) and restores them verbatim.
- **Side effects are warned before rewind**: a reported `npm install` produces
  a warning, `apply` fails with `UnacknowledgedWarnings`, and the acknowledged
  plan restores the file.
- **Old checkpoints work**: one built with git commands is listed, copied over and
  restored, and still loads after the git store is deleted.
- **Damage is found**: a flipped bit in a pack fails the restore, and half a pack is
  passed over; its contents are stored again.
- **Rewind is ordered**: an older checkpoint is restored after a newer one
  exists, then the newer one is restored, and `list` reports `[1, 2]`.

The symlink test skips on this host because Windows without Developer Mode or
elevation cannot create symlinks; it runs on Unix and on an elevated Windows
host.

## 9. Limits

- `plan_rewind` reads and hashes every file in the snapshot set. `create` reads only what
  is new or changed since the last snapshot.
- The ignored-file scan is capped at 200 entries per plan.
- There is no checkpoint pruning or garbage collection yet; packs
  accumulate until one is added.
- Rewind restores the worktree only. It deliberately does not restore the
  user's index, staged state, `HEAD`, branches or refs.
- Paths that are not valid UTF-8 are refused (`UnsupportedPath`).
- Empty-directory removal is best effort: a directory that gained contents
  since the plan was made is left alone.
