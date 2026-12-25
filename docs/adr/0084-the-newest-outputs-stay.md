# ADR 0084: The newest outputs stay when old ones are cleared

Status: Accepted, 25 December 2026.

## Context

Old tool outputs are replaced by stubs, so that a long task does not pay for them at each step. Two rules did that: one for stale outputs
(20,000 tokens behind the newest 25,000), and one for a window that is 60% full, which left only the last three steps.

Of 30 clearings in 26 recorded runs on large codebases, 29 were of the second kind. Sizes were estimated at four bytes a token, but code
has about three, so the first rule came a third too late. The context fell from 77,000 tokens to about 17,000, and the model read the same
files again: 97 of 651 reads asked for a text that had been cleared.

## Decision

- Bytes per token come from the conversation itself: what was sent, divided by what the provider counted.
- **The newest 20,000 tokens of output stay in both cases** (a fifth of the window, if that is smaller). Only when this frees too little in
  a full window does the old rule apply.
- Stale outputs go once there are 15,000 tokens of them.

## Evidence

The recordings, replayed under several rules, without a model:

| Newest that stay + stale | Input tokens | Of 196 repeated reads, text still there |
|---|---|---|
| Before | 135.6M | 110 |
| **20,000 + 15,000** | 137.3M | 121 |
| 20,000 + 10,000 | 130.7M | 120, but half as many clearings again (100 for 67), each a cache miss |
| 15,000 + 15,000 | 126.9M | 115 |
| 25,000 + 20,000 | 153.0M | 140 |

A replay cannot show what a model does with what it still knows. The effect on scores is not measured yet.
