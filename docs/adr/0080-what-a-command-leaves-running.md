# ADR 0080: What a command leaves running stays

Status: Accepted, 25 December 2026.

## Context

We put the recordings of ramharness, OpenCode and Claude Code side by side: 40 runs on questions about large code bases, with the same model. On
the long ones ours took far more steps, and three faults of ours explain much of it.

- **A server started with `&` was killed when its command ended, and nobody said so.** The model took it for a crash of the program: "The
  server crashes between bash commands". In one run it started the same server 26 times; the other two needed 3 and 4 starts. In
  another it lost the first document of the test with the worker.
- **`pkill -f "app serve"` killed the shell that ran it,** because the whole script stood in that shell's argv. The call ended with
  `exit=-1` and no word: 11 times in 14 runs, never with the other two.
- **The notes about a long turn spoke of a bug.** "If the reported case and the tests around the change pass, reply now" came after a
  question that asked for no change.

## Decision

- **A bash call ends when its script ends; what it sent to the background goes on as a job.** The answer has the output, the exit code
  and the job's id, so the model can read and stop it. It lives as long as the session, unless it is stopped.
- The shell itself finds out: at its end it lists its background jobs, says so on a line that nobody else sees, and waits for them. So it
  works in every sandbox that shows output while a command runs, and the shell collects what has ended (no zombies).
- **When it cannot stay, that is said:** in a step with several calls, and for `Start-Process` and `Start-Job` in PowerShell. The note names
  `run_in_background`.
- In the Linux sandbox each command has a network of its own. The answer then says that later commands cannot reach the
  server's ports.
- **On Unix the script reaches bash in a variable,** which is gone before the script runs. A kill by name sees only the program.
- An end by a signal is `exit=143` and names the signal, not `-1`.
- **The user sees it and can stop it.** `session/jobs` lists what runs in the background; the desktop app shows it above the message box with a
  Stop button. The model is told that the user stopped it, or it would take the end for a crash and start it again.
- The notes about a long turn say "what was asked".

## Limits

- `(server &)` in brackets, a program that detaches itself twice, and a script with an EXIT trap of its own are not noticed, and are treated as before.
- A server that PowerShell starts with `Start-Process` or `&` stays too since [ADR 0085](0085-found-by-using-it.md).

## Evidence

Tests: `a_server_started_with_an_ampersand_stays_until_it_is_stopped`, `a_kill_by_name_does_not_hit_the_shell_that_runs_it`,
`what_a_command_beside_others_leaves_is_stopped_and_that_is_said` in `ram-agent/tests/jobs.rs`.

Three fixed commands (start a web server, open its page, stop it with `pkill -f`) in both builds, with full access: v0.6.0 gave `000` for the
page and `exit=-1` for the stop, this build `200` and `stopped`. In the sandbox the server goes on as a job and the answer says that its ports are out of reach.
