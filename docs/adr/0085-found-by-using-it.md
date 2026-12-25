# ADR 0085: What ten ordinary uses found

Date: 2026-12-26. Status: accepted.

## Context

Benchmarks do not show what annoys a person. So ramharness was used for ten everyday jobs on the command line and in the app, from a first start with no key to a shop's
workbook, a letter, a small website and a repository with a bug, in a clean Linux machine, reading every line it printed and opening
every file it made. Each flaw below was seen in one of those runs.

## Decision

- **Workbooks have addresses.** `read` showed rows without their column letters, so a formula was written against the wrong (empty)
  column and every tax came out as zero. The view now has the letters on top and the row number in front. When a formula uses an empty cell,
  the reading says which, and so does the result of a command that made the workbook.
- **New files are ordinary files.** A file that `write` or `patch` made could be read only by its owner (mode 0600, inherited from the
  temporary file), so a web server could not show the page. New files now follow the umask; replaced files keep their mode.
- **PowerShell servers stay.** What a PowerShell command starts now lives on as a job, as in bash ([ADR 0080](0080-what-a-command-leaves-running.md)).
- **The command can be left out.** `ramharness "fix the tests"` was refused as an unknown command, and so was `-c`. Both now open the
  chat, or do the task when there is no terminal. One plain word is still a command, so a mistyped one is named.
- **`ramharness run` reads like a conversation.** Tool calls are one readable line each, not raw JSON, and only failures are reported.
  Text piped into `ramharness run` is read; a pipe that stays silent for three seconds is left, with a note.
- **A server outlives `ramharness run`, or is not promised.** The agent said "the server is still running, open localhost:8123", and it
  had ended with the run. With full access, what still runs now goes on after a one-off run, and its output is drained so that the
  next line it prints does not end it. In the sandbox it cannot (nobody else reaches its network), and the agent is told so before it
  finishes. Terminal-Bench has tasks that ask for exactly this; the first trial failed one for this reason.
- **Long commands may be long.** A command in the background was stopped after ten minutes, which ended the install of a large package,
  and a `timeout_ms` above ten minutes was refused. Jobs may now run for seven days, and a longer `timeout_ms` counts as ten minutes:
  the command goes on in the background after it.
- **Commits carry the person's name.** The sandbox hides `~/.gitconfig`, so the agent signed a commit as `bench@local`. Name, email and
  a few harmless settings (line endings, default branch, pull and push style) are now handed over. Credentials and address rewrites are not.
- **A busy disk does not stop the start.** Opening the session index gave up after 30 seconds; it now waits three minutes, and an index
  that is up to date is no longer written to at every start.
- **The app is told to make each page once,** as a file or in the reply, not both.
- **Without a key** the messages name the exact command to type, and the provider is called `nvidia` as in `keys add`.
- **A desktop update that fails says so,** with "Try again" and a link to the download page. It used to do nothing.

## Limits

- On Windows the output of a server that outlives `run` is not drained: start it with its output sent to a file.
- The empty-cell check reads plain references and ranges of the same sheet. It does not evaluate formulas.
- A PowerShell script that begins with `param` or `using` runs as before.
