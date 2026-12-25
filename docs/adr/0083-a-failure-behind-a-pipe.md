# ADR 0083: A failure behind a pipe is named

Status: Accepted, 25 December 2026.

## Context

Models shorten output with a pipe: `make 2>&1 | tail -15`. The call then ends with the exit code of `tail`, so our answer said `exit=0`
for a build or an install that had failed. In 26 recorded runs on large codebases, up to 226 of 1,902 shell calls (12%) looked like that.
Slow commands were also run again only to filter their output differently: 23 times, seven minutes in all.

## Decision

- Bash itself watches its pipes (`ram-tools/src/pipes.sh`). When the last program of a pipe succeeds and the first does not, the output
  ends with a line such as `[pip install -r requirements.txt ended with 1; the pipe hid it]`.
- Not said: an exit code of 1 from programs for which that is an answer (`grep`, `diff`, `find`), and a program that stopped because `head`
  had enough. At most three lines per call.
- After ten seconds or more it adds that the output can go to a file once.
- **Nothing about the script changes.** Its exit code, `PIPESTATUS` and `$_` stay as they are. `pipefail` was no choice: it changes what
  `&&` does. A script that looks at the statuses itself, or traces itself, is not watched.
- PowerShell needs nothing: there a pipe does not hide the exit code.

## Limits

- Pipes inside functions, `$( )` and brackets are not watched.
- A script with a pipe takes about 0.03 ms longer for each command that bash runs itself.

## Evidence

Test `a_failure_hidden_by_a_pipe_is_named` runs 13 scripts in a real bash. The effect on scores is not measured yet.
