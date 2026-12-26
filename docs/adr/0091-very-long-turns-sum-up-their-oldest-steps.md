# ADR 0091: Very long turns sum up their oldest steps

Status: accepted (26 December 2026)

## Context

Clearing (ADR 0084, 0089) frees outputs, long inputs and thinking of old steps. What it leaves of each, a
short call, the start of a text, a remark, stays for the whole turn. In a recorded turn of 199 calls the
least a call held grew from 22,000 tokens (calls 21 to 40) to 56,000, some 27,000 of them such leftovers.
The summary at 85% of the window never comes in such a turn: clearing keeps it below that.

## Decision

- When the leftovers behind the newest 30,000 tokens of output pass 20,000 tokens, those steps are summed
  up like a full window is, by the same request and with the same parts (goal, done, facts, open, next).
  The newest steps stay as they are.
- The log says `trigger: leftovers`, and a replay rebuilds the same context.
- What the user sent while the agent worked is kept word for word in every summary. It was lost before.

## Also decided on 26 December

- **The step limit goes from 200 to 2,000**, and a turn may sum up 100 times instead of 4. One of our own long test runs ended at
  200 calls with work left. `--max-steps` takes up to 10,000.
- **What was read again stays longer.** Clearing takes the oldest contents, needed or not. In 23 recorded runs of 25 calls or more, 141
  of 267 reads fetched lines that had been cleared; before full clearing (v0.8.0) it was one of seven in the same two tasks. A read
  of lines whose first copy was cleared now has 30,000 tokens of room of its own, besides the 30,000 for everything else.

## What the tests show

- Path-tracing, unsolved before, was solved in two of three runs with summaries.
- The room for what was read again is not proven to help. One pair of runs: 21 of 36 reads were repeats without it and 14 of 32 with it, on a
  task neither solved. In the other task the run with it read no file twice at all. Fourteen bugs: 11 solved as before, 6.7 M tokens (6.1 M).
  It stays because it costs little and the fault it answers is plain in the recordings.
