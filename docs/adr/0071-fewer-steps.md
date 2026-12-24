# ADR 0071: Steps that say little are saved

Status: Accepted, 25 December 2026.

## Context

Every step sends the whole conversation again. In our logs of everyday and coding tasks three kinds of steps carried almost
nothing:

- **The first one**, which only reads a file the message names. In tasks about documents, notes and drafts that was about a
  quarter of all tokens.
- **The one after an edit**, which only runs the test of what was changed.
- **The last one**, which only says "I wrote the file". In everyday tasks about 30% of all tokens went there.

Work on "action fusion" (SoL-Pi, arXiv 2609.20519) finds the same for coding agents. Shortening old results saves less: a
provider with a cache charges little for input it has seen, and changing old input throws the cache away.

## Decision

- **A small file the message names comes along with it**, as `read` shows it, without an `@`. At most five files, each up to
  12 KB and never more than about an eighth of what the model can hold. It goes through the same permission check as `read`. A file that is not plainly allowed, an image,
  or a workspace with a hook that watches `read` is left to the model.
- **A written file is confirmed "exactly as you sent it"**, because smaller models read back what they had just written.

All of it is in the log, so a resumed session sees the same conversation.

## Tried and dropped

- **A command that comes with the edit (`then_run`).** `edit` and `write` could name the test to run once the change was in. In
  14 coding tasks and 56 everyday ones the Nemotron models never used it.
- **Closing words that come with the last write (`then_say`).** Nemotron 3.5 Super never used it, also after its description
  was reworded, and Lightning twice called it as if it were a tool.
- **Guessing the next command.** After an edit the harness could run the last command again by itself. Of 65 steps after an edit,
  11 repeated an earlier command, so it would save fewer than 2 of 100 steps.
- **A second look by the same model.** Given the request and the change, and asked for an input that gives a wrong result, it found
  3 of 21 wrong fixes and called 3 of 49 right ones wrong, for 15,000 tokens each.

An argument a model may leave out is left out. What helps has to happen without the model choosing it.

## What else the logs showed

- **The list of installed programs named some the sandbox cannot reach**, such as an ffmpeg that winget put in the user's folder.
  The model called it, failed, and searched the disk. The list now holds what commands can start, and says which programs are
  installed but out of reach.
- **`-shortest` counted as a test**, so a finished video task was asked about a failed test. `test` now has to start a word or be
  a known runner's name.
- **Windows PowerShell draws a frame of four or five lines around each error**, also around a program's first line on stderr. The
  frame is dropped and the words stay.

## Cost

A file that comes along was not needed when the message names it only in
passing; the 12 KB limit keeps that small.
