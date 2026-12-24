# ramharness, OpenCode and Claude Code on the same work

**Date:** 25 December 2026. **Versions:** ramharness v0.5.0, OpenCode 2.6.7, Claude Code 2.1.358.

**What this compares:** the harness, not the model. All three got the same model, the same settings, the same files and the
same words, each with an empty profile and no add-ons. Claude Code is built for Claude models,
so this does not say how Claude Code does with Claude.

Everything ran on one Windows 11 computer. How it was kept fair is in [harness/swe](../harness/swe/README.md) and
[harness/everyday](../harness/everyday/README.md); both can be run by anyone with a key.

## Real bugs in sympy and django

23 tasks of SWE-bench Verified that we never tuned on. The project's own tests, which the agent does not see, decide.
Model: Nemotron 3.5 Super VL 120B, one run per task.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved | **16** | 15 | 13 |
| Tokens | **16.0 M** | 22.6 M | 29.3 M |
| Time | **1 h 56 min** | 2 h 49 min | 3 h 03 min |

One task more or less is luck. That ramharness needs fewer tokens and less time is not: it does so in both halves of the set.

- A 24th task is left out, because the provider never answered one of Claude Code's calls. The other two solved it.
- On 12 of the 24 our runs were made after those of the other two, not at the same moment, so the provider may have been
  faster or slower. On the other 12 all three ran side by side.
- An earlier build of ramharness had run those first 12 once before. It solved 8 of the 11 that count, this one 7.

## Everyday work

14 tasks: chat, research in papers and on a web page, notes, a report, a Word file, a workbook, a PDF, an email and a
letter. A program checks each result. Four models, one run each.

| Model | | ramharness | OpenCode | Claude Code |
|---|---|---|---|---|
| Nemotron 3.5 Super VL 120B | done right | 14 of 14 | 14 of 14 | 14 of 14 |
| | tokens | **240 k** | 556 k | 1,148 k |
| Nemotron 3.5 Lightning 30B | done right | **11 of 14** | 10 of 14 | 7 of 14 |
| | tokens | **579 k** | 2,185 k | 3,516 k |
| Laguna XS 2.1 | done right | 9 of 14 | 9 of 14 | 8 of 14 |
| | tokens | **301 k** | 677 k | 1,109 k |
| Inkling 2 Small | done right | 13 of 14 | **14 of 14** | 13 of 14 |
| | tokens | **439 k** | 651 k | 1,138 k |
| **All four** | done right | 47 of 56 | 47 of 56 | 42 of 56 |
| | tokens | **1.56 M** | 4.07 M | 6.91 M |

## Where ramharness does not lead

- **Right answers in everyday work** are level with OpenCode, not better. With Inkling, OpenCode got one more.
- **Coding with a small model.** On four bugs with Nemotron 3.5 Lightning all three solved three. ramharness was the fastest,
  but used 3.60 M tokens and OpenCode 3.35 M.
- **Slides and video** were not ready to report at this release. The first runs showed faults in our slide skill.

Few tasks and one run each show the size of large differences and nothing about small ones.
