# ADR 0090: Checkpoints without git, and files a command takes along

Status: accepted (26 December 2026). Replaces the git part of ADR 0011.

## Checkpoints

The snapshot before a turn's first change was kept in a bare git repository of our own. On a computer
without git there was no snapshot and no undo, only a line in the log: that is most people who do not
program, and 44 of our own terminal runs. It also started two to five programs a turn.

- Contents now go into packs of our own (`ram-checkpoint/src/objects.rs`): zstd, one pack for what a
  snapshot adds, each content kept once under its SHA-256. A checkpoint is one file, `records/<id>`.
- A pack or a record gets its name when it is whole and on the disk. Two processes that take the same
  number do not overwrite each other: the second moves on.
- What is read back is hashed again. A damaged pack is an error, never a damaged file in the project.
- Old checkpoints stay where they are. The first use copies one over; only that needs git. New ones
  count on from the last old number.
- Considered: `gix` (a large dependency for a format nobody else reads here), plain copies (no
  sharing between turns).

## Files a command takes along

A program can remove or empty a file nobody asked it to: a database folds its journal in when it is
opened, `sort f > f` empties `f`, a clean-up script goes too far. A prompt rule ("copy originals
first") helped in three of four runs.

- After a command, the files of the snapshot are looked at once more (up to 2,000 of them). One that is
  gone or empty now is named to the model, once, with a copy from before the turn in the folder for
  kept outputs, which commands may read.
- A file whose name or folder the command itself names is gone on purpose and not mentioned. `*` and
  `.` name nothing. One whose content is elsewhere in the folder now was moved, and is not mentioned
  either. An emptied file is always mentioned.
- Nothing is put back by itself: the model knows whether it was meant.
- Not covered: files `.gitignore` leaves out, background jobs, and folders with more files.
