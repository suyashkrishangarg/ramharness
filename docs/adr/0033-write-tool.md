# ADR 0033: `write`, with a read ledger

Status: accepted, 18 December 2026

## Context

During the plugin check (ADR 0032), NIM Super VL first called `write`, Claude Code's Write tool,
and got `unknown_tool`. Models trained on Claude Code reach for it. Until now, ramharness made new
files through `edit` with an empty `old_string`, and full rewrites through `apply_patch`.

## Decision

- **`write {path, content}`** creates the file, along with any missing folders, or replaces it
  entirely. It is class `write`, so the policy, the checkpoints and plan mode treat it like `edit`.
  The settings names `Write` and `Edit` now cover `edit`, `write` and `apply_patch`.
- **Replacing a file needs a fresh read.** As in Claude Code, an existing file is replaced only if
  this session saw it and it has not changed since. A successful `read`, `edit`, `apply_patch` or
  `write` records the file's size and modification time in the dispatcher's `ReadLedger`. Two
  cases are refused with a remedy:
  - a file never read ("read it first; for a small change use `edit`");
  - a file changed since it was read ("read it again").

  A whole-file rewrite therefore cannot erase a user's edit, or content the model guessed. The
  ledger is per dispatcher, which means per session and not persisted. After a resume, the model
  reads the file again.
- **The standard profile** offers `write` after `edit`. Its rules line says: `edit` for small
  changes, `write` for new files and whole rewrites, `apply_patch` for multi-file changes.

## Verification

- `write.rs` unit tests:
  - a new file is created and can be written again;
  - an unread file is refused and left untouched, then accepted after a read;
  - a file changed after reading is refused;
  - a directory is refused.
- `ram-tools/tests/dispatch.rs` `write_replaces_only_a_file_this_session_read_unchanged` runs the
  whole pipeline:
  - `created` for a new file;
  - an unread file is refused and stays unchanged;
  - after `read`, the rewrite succeeds;
  - an outside change is refused;
  - an `edit` counts as seeing the file.
- The catalog test now lists nine tools (ten once `notebook_edit` came, ADR 0035). The settings test maps `Write(//etc/**)` to `edit`,
  `write` and `apply_patch`.
- Live, NIM Super VL: "create hello.py … rewrite app.toml completely". The model wrote `hello.py`,
  read `app.toml`, and rewrote it with `write`. Both files are correct.
- Harness Lab, coding suite (24 tasks, Super VL, `--jobs 3`), 18 December 2026:
  - The first run passed 17 of 24. Six of the failures were 300 s timeouts, all in runs that
    started within one 10-minute window. In each, a model call never returned: either NIM sent no
    response headers, or the stream went silent. The provider waited because the header wait had
    no timeout, and a silent stream got 300 s.
  - Rerun once NIM answered normally again (first token in 0.4 s), the six all passed. That makes
    23 of 24, the same as the previous baseline (`ts-auto`).
  - The one real failure, 1011, is the task the baseline also fails: the model's "exact width"
    test uses a single word, so it cannot catch the planted bug.
  - The model used `write` for new files (a test file, a verification script) and `edit` for
    changes to existing code, as the tool rules ask.
