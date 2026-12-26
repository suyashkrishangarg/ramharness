# ramharness, OpenCode and Claude Code on the same work

**Date:** 26 December 2026. **Versions:** ramharness v0.9.0, v0.8.0, v0.6.1, v0.6.0 and v0.5.0, OpenCode 2.6.7, Claude Code 2.1.358.

**What this compares:** the harness, not the model. All three got the same model, the same settings, the same files and the
same words, each with an empty profile and no add-ons. Claude Code is built for Claude models,
so this does not say how Claude Code does with Claude.

Everything ran on one Windows 11 computer; the runs for v0.6.1 in a Linux machine (WSL, Ubuntu 24.04) on it. How it was kept fair is in [harness/swe](../harness/swe/README.md) and
[harness/everyday](../harness/everyday/README.md); both can be run by anyone with a key.

## v0.9.0: Aider's Python exercises

The 34 Python exercises of Aider's polyglot benchmark, one run each. The agent sees the text and an empty stub, never the tests. When the tests fail
it is shown what they said and has a second try, as in Aider's own benchmark. The build was v0.9.0 without its last two fixes. Model: Nemotron 3.5 Super VL 120B.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved, of 34 | **27** | 23 | 25 |
| Solved at the first try | 9 | **12** | 9 |
| Tokens | **6.4 M** | 8.7 M | 28.7 M |
| Time | 2 h 11 min | **2 h 10 min** | 2 h 14 min |

- **ramharness leads after the second try**, and one run each is no proof. Against OpenCode five were solved only by ramharness and one only by OpenCode; against
  Claude Code four and two.
- **OpenCode leads at the first try.** In an earlier round without a second try it solved 11 and ramharness 8 of the 33 that can be compared. Most failures we read
  were guesses of a form the text does not give, such as the words of an error.
- One run of the earlier round never began, because ramharness could not open its list of sessions on a busy disk. v0.9.0 mends that.

## v0.9.0: twelve more terminal tasks

Tasks of Terminal-Bench 2, drawn at random and not looked at before, one run each, with twice each task's own time limit. The builds were between v0.8.0 and
v0.9.0. Model: Nemotron 3.5 Super VL 120B.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved, of 12 | **7** | 6 | **7** |
| Tokens, all 12 | **11.5 M** | 21.2 M | 20.1 M |
| Tokens, the 5 all three solved | **6.3 M** | 11.4 M | 9.2 M |
| Time, all 12 | 2 h 46 min | **2 h 30 min** | 2 h 46 min |

- **Solving them is level.** The tokens are fewer here, unlike in the fifteen tasks below.
- One loss was a fault of ours: ramharness stopped the server that the task asked for, because it tidied up before its reply. v0.9.0 no longer does that; the result
  above is the one from before.
- Three tasks nobody solved: a game to port, a program valid in two languages at once, and a text to read out of a printer's file.

## v0.8.0: long tasks, before and after

ramharness alone, the build of the table below against v0.8.0, on five terminal tasks **we had studied while making the change**, so this is no
comparison with the others and no fresh test. Same model. All the newer runs clear old steps fully. Except in the last two rows and
the run marked *, the build also had a rule that edits and their test fit in one step; the model did not follow it, and it is not in v0.8.0.

| Tokens a run | Before | v0.8.0 |
|---|---|---|
| large-scale-text-editing (solved each time) | 1.63 M, 5.92 M, 0.98 M | 0.71 M*, 0.18 M, 1.27 M, 2.66 M |
| headless-terminal (solved each time) | 0.42 M, 0.25 M, 0.14 M | 0.12 M, 0.06 M, 0.13 M |
| cobol-modernization (solved each time) | 0.15 M, 0.24 M, 0.13 M | 0.22 M, 0.23 M, 0.15 M |
| make-mips-interpreter (out of time) | 13.71 M | 10.48 M |
| path-tracing (out of time) | 5.74 M | 3.79 M |

- **Long jobs use fewer tokens; how many fewer is not settled** with so few runs that differ this much. On average a try of the
  first three took 1.10 M tokens before and 0.57 M now; almost all of that is the first one, and the third gains nothing.
- **Short work gains nothing.** Everyday jobs: 21 of 22 right (20 before), 21.8 k tokens a job (20.5 k). Fourteen bugs we study: 11 solved (12 before); the
  one lost failed in 10 of 11 earlier runs, and the other 13 took 5.1 M tokens (4.8 M).

## v0.6.2: 26 harder bugs

Tasks of SWE-bench Verified that take a person an hour or more by its own estimate, drawn at random, not looked at, and run once each. Model:
Nemotron 3.5 Super VL 120B.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved, of 26 | **15** | 12 | 11 |
| Tokens | **41.6 M** | 78.8 M | 73.0 M |
| Typical run (median) | **1.46 M** | 2.08 M | 2.43 M |
| Time | **4 h 16 min** | 4 h 35 min | 5 h 20 min |

- **Fewer tokens is shown:** 0.59 times those of OpenCode for the same bug (95% range 0.48 to 0.73), 0.55 times those of Claude Code (0.42 to 0.69).
- **More solved is a good sign and no proof.** Against OpenCode five bugs were solved only by ramharness and two only by OpenCode; against
  Claude Code six and two.

## After v0.6.3: terminal tasks

Fifteen tasks of Terminal-Bench 2, one run each, with twice each task's own time limit because the free model answers slowly. How they ran is in
[harness/terminal](../harness/terminal/README.md). Sixteen were drawn by a seed before anything ran; the one about a picture of a chess board is left out, because the
service that reads pictures was down. The build was between v0.6.3 and v0.7.0. Model: Nemotron 3.5 Super VL 120B.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved, of 15 | **11** | 10 | **11** |
| Tokens, all 15 | 25.4 M | 24.2 M | **19.5 M** |
| Tokens, the 10 all three solved | 4.4 M | **3.6 M** | 8.1 M |
| Time, all 15 | 4 h 1 min | 3 h 54 min | **3 h 37 min** |

- **Solving them is level.** One run each and one task between them shows nobody ahead.
- **ramharness does not lead on tokens here.** Two tasks took the most: a MIPS interpreter (ramharness 13.7 M, OpenCode 15.5 M, Claude Code
  6.2 M) and drawing a picture again in C (5.7 M, 3.7 M, 3.1 M). All three ran out of an hour on both.
- Nobody solved four: those two, a database to recover and a slow query. OpenCode also missed a regular expression.
- We looked into the runs of ramharness afterwards and changed it because of them, so later results on these tasks are no fair comparison with the others.

## After v0.6.3: small everyday jobs

Eleven jobs nobody tuned on (a bill to split, contacts to clean up, files to sort, a rota, a budget, two letters and the like), two runs each. The
build was between v0.6.3 and the next release.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Right, of 22 | 20 | 20 | 20 |
| Tokens a job | **20.5 k** | 33.3 k | 70.1 k |
| Time a job | **36 s** | 45 s | 41 s |

- The two misses of each were one check of ours that was unfair (where a file named README belongs). It is mended.
- The two letters were also read blind by another model and scored out of ten: ramharness 8.4, OpenCode 8.4, Claude Code 8.9. Nine of the twelve readings came back; with so few, that is level and not a ranking.

## v0.6.1: 20 more bugs, three runs each

Tasks of SWE-bench Verified (sympy and django), drawn at random and not looked at. Model: Nemotron 3.5 Super VL 120B.

| | v0.6.1 | v0.6.0 | v0.5.0 | OpenCode | Claude Code |
|---|---|---|---|---|---|
| Solved, of 60 | 54 | **55** | 53 | **55** | 54 |
| Tokens | 23.7 M | 27.6 M | **23.0 M** | 39.0 M | 76.2 M |
| Typical run (median) | **271 k** | 336 k | 301 k | 481 k | 669 k |
| Time | **2 h 37 min** | 3 h 15 min | 2 h 41 min | 2 h 56 min | 3 h 45 min |

- **Fixing bugs is level.** 17 of the 20 were solved by all five in every run, so this set is too easy to tell them apart. The other three
  bugs make up the whole difference.
- **Fewer tokens than OpenCode and Claude Code is shown:** 0.61 times those of OpenCode (95% range 0.48 to 0.75) and 0.31 times those of
  Claude Code (0.15 to 0.58). One run of Claude Code took 28.1 M; without it, its 59 other runs took 48.1 M.
- **Better than our own older versions is not shown.** 0.86 times the tokens of v0.6.0 (0.69 to 1.04), and as many as v0.5.0 (0.86 to 1.20).
- After the first round of 20 runs each the result was too close, so two more rounds were added for all five. That was decided before they ran,
  and all three rounds count.
- v0.6.0 and v0.5.0 ran on a key of their own with fewer runs side by side, so their times compare only roughly with the others.

## v0.6.0: a fresh set of bugs

16 more tasks of SWE-bench Verified (sympy and django), drawn at random, not looked at, and run once. The project's own tests,
which the agent does not see, decide. Model: Nemotron 3.5 Super VL 120B.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Solved | **15** | 12 | 12 |
| Tokens | **14.6 M** | 18.6 M | 25.5 M |
| Time | **2 h 12 min** | 3 h 15 min | 2 h 30 min |

- No bug was solved by one of the others and not by ramharness. Three more or less is a good sign and no proof.
- For the typical bug ramharness needed 0.76 times the tokens of OpenCode (95% range 0.54 to 1.09) and 0.55 times those of Claude Code
  (0.40 to 0.79).
- **Against our own v0.5.0**, on all 16: 15 solved instead of 11, but not with fewer tokens: 14.6 M instead of 11.9 M, or 0.97 M for each solved
  bug instead of 1.08 M. On 14 bugs we did tune on, two runs each: 22 of 28 instead of 21, with 10.7 M instead of 14.0 M.
- The build was that of the release without two late changes, which concern written texts and the name of the shell tool.

## v0.6.0: writing

Four tasks written after the work on texts was done, three runs each: a summary of visits, a survey, an incident report and a memo that compares
quotes. A model from another maker (Inkling 2 Small) scored the texts of each run side by side, without names, three times in changing order.

| | ramharness | OpenCode | Claude Code |
|---|---|---|---|
| Score of 10 | **8.4** | 7.0 | 6.6 |
| Without the runs where someone wrote no file | **8.6** | 7.9 | 7.3 |
| Passed the check of facts | **12 of 12** | 10 of 12 | 11 of 12 |
| Tokens | **0.29 M** | 0.48 M | 0.77 M |

On three writing tasks we did tune on, five runs each: 8.5, 7.4 and 7.8. The report among them had been our worst text, at 4.5 in an earlier
round of three readings.

## v0.6.0: where it does not lead

- **Everyday tasks with a right or wrong answer** have not improved: 46 of 56 over four models with 1.77 M tokens, v0.5.0 48 and OpenCode 47. The same model gave
  14 of 14 on one build and 10 on the next, which was nearly the same, so this set cannot tell them apart.
- **The check of figures without a source** (ADR 0077) shows no gain in total: 38 of 48 texts passed with it, 39 without (four tasks, three models).
  A summary of visitor numbers went from 6 of 9 to 9 of 9, reading two papers from 9 of 15 to 7 of 15, and the other two lost one each.
- **Questions about large code bases** (six of SWE-Atlas QnA, one run each) are not better than in an earlier build of ours: 56 of 80 points, 58 before.
  OpenCode met 38 and Claude Code 26, but mostly because five of their twelve runs hit the limit of 15 minutes, on a computer that was busy with
  other runs. Some questions need programs this computer does not have. So take this as unfinished.
- **Slides, video, animation and 3D** are not measured yet: NVIDIA's service for pictures was down.

## v0.5.0: real bugs in sympy and django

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

## v0.5.0: everyday work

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

The program that checks the answers did not know a printer's spaces and hyphens. With that put right, and all runs of all three graded
again, one more answer of ramharness counts (48) and none of the others.

## v0.5.0: where it did not lead

- **Right answers in everyday work** are level with OpenCode, not better. With Inkling, OpenCode got one more.
- **Coding with a small model.** On four bugs with Nemotron 3.5 Lightning all three solved three. ramharness was the fastest,
  but used 3.60 M tokens and OpenCode 3.35 M.
- **Slides and video** were not ready to report at this release. The first runs showed faults in our slide skill.

Few tasks and one run each show the size of large differences and nothing about small ones.
