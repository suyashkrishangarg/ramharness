# ADR 0079: The end of a turn

Status: Accepted, 25 December 2026.

## Context

In 56 runs on bugs, 26% of all tokens were spent after the tests had passed on the change that was handed in: 143 more test runs, and
in 6 of the 56 runs the code changed again. At the other end, a turn that used up its 200 steps ended with the last half sentence
("let me upload it again") as its answer, and all it had found was lost.

## Decision

- When a test run passes and a file that existed before has been changed, the output carries one sentence, once per edit: these tests pass
  with your change in; if they cover it and the reported case works, reply now; otherwise check all that is left in one command.
  It does not stop the agent, and it leaves room for what the tests do not cover.
- Before the last step a turn may take, the agent is told that no tool call will be followed up, and to reply in full: the result, what shows it,
  and what is open.

## Evidence

20 bugs of SWE-bench Verified that were not looked at, three runs each, same model: 54 of 60 solved with 23.7 M tokens. v0.6.0 solved 55
with 27.6 M, v0.5.0 53 with 23.0 M. Drawing the bugs again at random gives 0.69 to 1.04 times the tokens of v0.6.0 (95% range), so the
saving is likely and not shown. On 14 bugs we did tune on, it had looked larger: 6.0 M instead of 7.5 M on 15 runs.

The note before the last step is covered by a test (`the_last_step_of_a_turn_is_kept_for_the_reply`); how often it helps was not measured.
