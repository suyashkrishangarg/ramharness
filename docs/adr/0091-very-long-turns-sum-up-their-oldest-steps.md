# ADR 0091: Very long turns sum up their oldest steps

Status: under test (26 December 2026)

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

