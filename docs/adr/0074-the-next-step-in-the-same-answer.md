# ADR 0074: What the next step would ask for

Status: Accepted, 25 December 2026.

## Context

A step costs a round trip and the whole conversation so far as input, some 20,000 tokens in a coding task. So the cheapest saving is a
step that is not needed. The logs of 42 coding runs (1,146 steps) show what follows what:

- A search that found one definition, such as `def total`, was followed by a read of that place 46 of 61 times; one that found two, 16
  of 18 times. For other searches it was less than half.
- 27 of 121 test runs never reached a test, though the system prompt names the project's own command. In 17 of them the model had
  tried `pytest`, which was not installed. For a project with settings for pytest and a runner of its own the prompt named both.

## Decision

- **`grep` shows the code of what it found** when all it found is one or two definitions: the whole of each, up to 80 lines or 5 KB,
  with line numbers as `read` has them. Where a definition ends is told by its indentation, so it holds for every language that people
  indent. A search for uses stays a list of lines.
- **The snapshot says when pytest is missing** for the `python` that commands start, in a project that looks like a Python one. It looks
  for the package's folder and runs nothing. The prompt names pytest only when the project has no runner of its own.

- **A written text says how long it is.** "Created reply.txt (845 bytes, 145 words)": a person asks for at most 150 words, and the model
  took a step to count them, then one to read the text it had just sent.
- **A script that is gone is no change.** Before a turn ends the harness asks for the tests that cover a change. It also asked about a
  probe that the model had written, run and deleted again: a question about code was answered, and five more steps followed.
- **A long code file comes as its outline** when the whole of it is asked for: the lines where something is defined, with their numbers,
  and how to read a part. It holds for files of 16 KB or more with at least 8 definitions; a read with a line range gives those lines
  as before. Such whole reads were 16 of 449, and 9.5% of all input, because each later step sends them again.

## Cost

A definition that was not wanted costs 600 tokens or so in each later step. With three of four wanted, a search of this kind saves far
more than that. The line about pytest is ten tokens.

## Looked at and left

- Reads that repeat what an earlier read showed are 2% of what is read. There is nothing to save there.
- Longer reads than asked for: only 5 of 199 reads went on where the last one had stopped.
