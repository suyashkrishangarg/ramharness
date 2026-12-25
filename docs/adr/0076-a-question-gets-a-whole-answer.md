# ADR 0076: A question gets a whole answer

Status: Accepted, 25 December 2026. No gain in points shown yet.

## Context

In questions about large code bases (SWE-Atlas QnA, the open part of the Artificial Analysis index) an answer counts only when every
point of a list is met. Three harnesses with the same model looked at the same code. Where ours missed points it had mostly found
them and left them out: the packets it had built, the sizes it had measured, the values it had printed. The other two showed them.

Two causes were ours:

- The system prompt closed with "Keep the final reply short: what changed, where, and what was verified", which is right after a
  change and wrong for a question.
- Before a turn ends the harness asks for the tests that cover a change (`TestGuard`). It asked about scripts the model had written to
  try something. The model then wrote its answer a second time, and began it by answering the harness, which the user cannot see.

## Decision

- The rule about short replies is about changes. A question gets each thing it asks for, with what shows it: the code that was run, the
  output, or file and line. A simple question gets a simple answer.
- A file that is new in this turn is no reason to ask for tests: none that exist can cover it. (One that is gone again already was
  none, ADR 0074.) A test run that failed is asked about as before.
- The request for the whole reply says who reads it: the user, who does not see the note.

## Cost

Some 25 tokens of system prompt. Longer answers to questions with many parts, which is the point.

## Result

Six questions, one run each before and after: 58 of 80 points before, 56 after. One question went from 5 of 10 to 8 of 10, two lost one
and four points, three stayed the same. Tokens went from 3.58 M to 4.74 M, most of it one question that needs a server this computer lacks;
without that one, 2.99 M to 2.60 M. So the rule does not lift the score as far as this shows. It stays because a question that asks to
see something should be shown it. The questions want programs that a computer without containers may not have (Redis, Go), so they
measure only in part.
