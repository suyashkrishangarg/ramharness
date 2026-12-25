# ADR 0081: A summary ends with the files that were changed and read

Status: Accepted, 25 December 2026.

## Context

When the context is nearly full, a model writes a summary that stands in place of the older steps. It is asked for the files it read and
changed, but whether it names them all is up to it. A changed file that is forgotten is left out of the last check, or is changed again.
The user's words, the todo list and the running jobs already come from the harness and not from the model (ADR 0049 and later).

## Decision

- The harness adds two lines to every summary: `Files changed so far` and `Files read so far`, taken from the calls themselves.
- Only calls that worked count. A changed file is not listed as read too. At most 25 in each list; the newest stay.
- The next summary carries the lists on, so they outlive any number of summaries.
- Git's state is not added: running Git in a folder that is not trusted can start programs (ADR 0043), and the lists give what matters.

## Limits

Files that a shell command wrote are not in the lists.

## Evidence

Test `the_files_worked_on_outlive_every_summary` in `ram-agent/src/compact.rs`. That it saves steps is not shown: in 420 recorded looks at
files only 15 were a second look after old outputs had been cleared. It is there so that long work forgets nothing.
