# Everyday work

**Other agents run only in the [isolated machine](../isolated/README.md), never on a person's computer.**

Not everything asked of an assistant is code. These 14 tasks are the rest: a short chat, a question
answered from a folder of papers or a web page, meeting and lecture notes, a report, a Word file, a
workbook, a PDF, an email and a letter. ramharness, OpenCode, Claude Code and Codex get the same words,
the same files and the same model.

```powershell
uv venv office; uv pip install --python office python-docx openpyxl reportlab pypdf
$env:NVIDIA_API_KEY = "..."
office\Scripts\python run.py run --cache D:\day --exe ramharness=..\..\engine\target\release\ramharness.exe --out results
office\Scripts\python run.py judge results --cache D:\day --model thinkingmachines/inkling-2-small
office\Scripts\python run.py report results
```

## How a result is judged

- **Right or wrong.** `tasks.py` checks each result: the sum is right, the file opens, every fact asked
  for is there, no fact is made up, the word limit is kept, the customer is not told what was internal.
  The people, firms and figures are invented, so no model knows the answers.
- **How good.** For chat, notes, reports and drafts, a model from another maker also scores the four
  results from 1 to 10. It does not know which is whose, and reads them four times,
  so that each result stands once in every place. `judged.txt` keeps its reasons.
- **What it cost.** Tokens and calls as the provider counts them, and the time without the queue.

## What keeps it fair

The rules of [the coding benchmark](../swe/README.md) hold here too: one model and one set of settings
for all, each harness as it ships with an empty profile, no add-ons, and no text in any harness about
these tasks. The Python on `PATH` has the office libraries, for all four.

Web search is off for all. Claude Code's and Codex's own search runs at their makers and does not work
with this model, so it would only have made them look bad. Reading a web page is allowed in the one task
that names a page.

Fourteen tasks show where a harness is weak, not which is best by a few percent. Use `--trials` before
you believe a small difference.

## Slides, video, animation and 3D

`run.py run --suite media` runs the nine tasks of `media.py` instead: a talk made from facts and a deck
changed in place, silence cut out of a video, clips joined with crossfades, captions burned into an
upright video, a bouncing ball, an orbit page, a planter for a 3D printer and a turning 3D town. What
comes out is opened and measured: the length and size of the video, the place of the ball in every
frame, whether the skin of the model is closed. It does not judge beauty.

It needs ffmpeg, Edge or Chrome, and in the environment also `python-pptx`, `pillow` and `numpy`.
`python media_selftest.py` shows that every check passes a right result and refuses an untouched folder.

## Questions about codebases

`run.py run --suite atlas` asks twelve questions of SWE-Atlas QnA, the open part of the Artificial
Analysis Coding Agent Index. See the top of `atlas.py` for what differs from the published index: our
numbers compare the harnesses with each other, not with that index.

## Aider's Python exercises

`run.py run --suite polyglot` runs the 34 Python exercises of [Aider's polyglot benchmark](https://github.com/Aider-AI/polyglot-benchmark).
The agent sees the instructions and an empty stub, never the tests or the example solution. When the hidden tests fail it is shown what they
said and tries once more, as in Aider's own benchmark. `first_try` in the results says whether the first try was right. Set `POLYGLOT_STORE`
to a copy of that repository which the agents cannot read.
