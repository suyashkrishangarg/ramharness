# ADR 0075: Claims about every case

Status: Accepted, 25 December 2026.

## Context

In a blind comparison our reports scored lowest of all everyday tasks. The totals were right, but the remarks beside them were not:
"North led in every month", when it led in three of six. In 4 of 5 reports by Nemotron 3.5 Super one such sentence was false,
though the system prompt asks for a check of every claim. The model writes the remark from the totals, which do not show it.

## Decision

After a `write` of a text for people (md, txt, rst, tex) that holds figures, the result names up to four of its sentences that are true
only if every case fits ("every", "always", "never", "each month"), then those about an extreme ("lowest", "largest"). It asks to
hold each against its source. Once per file and turn. The harness judges nothing: it finds the words, the model looks.
"Only 11.2%" is a small number and is not named.

## Result

Five reports each, same model and task, read against the data by hand: false sentences in 4 of 5 before, in 1 or 2 of 5 after (one is
a matter of wording). In 3 of the 5 the model had again written a false "leads every product line", recalculated it because of
the note, and corrected it. Tokens over three writing tasks, 15 runs each: 1.00 times what they were (95% range 0.74 to 1.48).

The two that were left were about an extreme, so those were added afterwards. Five more reports then had two false sentences, both a
comparison in passing ("despite fewer units sold than lamps"), so "despite" and "lower ... than" were added too.

## Cost

One more step in a text with such a claim, none in others. The sample is small and from one model.
