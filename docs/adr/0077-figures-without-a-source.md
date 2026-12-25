# ADR 0077: Figures without a source

Status: Accepted, 25 December 2026.

## Context

Asked for a report about a table of 54 rows, a 33B model wrote every total wrong. It had read the table and added it up in its head.
Larger models do so too and are often, not always, right: a report that passed the check of its totals held other sums that fit no row.
The system prompt asks for every figure to come from its source. The model believes it does.

## Decision

The harness knows what the model was shown: the user's words, the files it read and the output of its commands. When a `write` of a text
for people holds two or more figures of 100 or more that are in none of these, its result names them and asks for one command that
calculates them. Shares, years, dates, times and version numbers do not count. A rounded figure counts as shown. A text that still has
such figures after that is asked about once more, then no further.

It judges nothing about the text, holds for every language and subject, and needs no call to a model.

## Tried on recorded runs first

154 texts of earlier runs by four models. It names figures in all three reports with wrong totals, and in none of 110 letters, emails,
notes, surveys and incident reports. It also speaks up in 18 of 30 reports whose totals were right and in the three memos that compare
quotes: those sums had been worked out in the head as well.

## Cost

One command and one more step in a text with such sums; nothing in others. About 60 tokens for the note.

## Limits

A figure that is wrong but stands somewhere in the sources is not noticed, nor is one in a reply without a file.
