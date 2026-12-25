# SWE-bench Verified, without Docker

**Other agents run only in the [isolated machine](../isolated/README.md), never on a person's computer.**

Real bugs from [SWE-bench Verified](https://huggingface.co/datasets/princeton-nlp/SWE-bench_Verified)
in sympy and django. An agent gets the project as it was and the issue text, and changes the code.
The project's own tests, which the agent never sees, decide.

```powershell
python run.py prepare --cache D:\swe --sample 30
$env:NVIDIA_API_KEY = "..."
python run.py run --cache D:\swe --exe ramharness=..\..\engine\target\release\ramharness.exe --out results
python run.py report results/ramharness results/opencode results/claude results/codex
```

It needs Python 3.12, `uv`, `git`, and the harnesses to compare on `PATH`. A run that was stopped
goes on where it left off. While it runs, Windows is kept from sleeping. If the computer sleeps anyway,
the attempts of that moment are dropped and made again by the next run.

Tuning a harness on the tasks it is judged by proves nothing, so keep a second set for the final
comparison:

```powershell
python run.py prepare --cache D:\swe --sample 24 --seed 7 --tasks heldout.json --without D:\swe\tasks.json
python run.py prepare --cache D:\swe --sample 40 --difficulty "1-4 hours" ">4 hours" --tasks hard.json --without D:\swe\tasks.json   # long ones; run them with --limit 3600
python run.py run --cache D:\swe --tasks heldout.json --out final
```

## What keeps it fair

- **One model, one set of settings.** Every harness talks to `gateway.py` on this computer. It
  replaces the model and the sampling settings of every call with the benchmark's own. It speaks the format
  each one ships with (Chat Completions, Anthropic Messages, OpenAI Responses), and gives the model's thinking
  back to each harness and takes it back in later calls. Until 24 December 2026 it dropped Claude Code's
  thinking, so older comparisons with Claude Code were unfair to it.
- **One count.** Tokens are the provider's own usage numbers, added up by the gateway for every call
  the harness makes, side calls such as titles included.
- **One queue.** All agents share one key. The gateway lets a few calls out at a time and tries again
  on a rate limit. Time with nothing but a queue is taken off the harness's clock. A run in which the
  provider never answered one of the calls is not kept, passed or failed; the next run makes it again.
- **Side by side.** The harnesses take each task at the same time, so a slow hour at the provider is
  everyone's.
- **Tasks picked beforehand.** `prepare` shuffles with a fixed seed. It keeps a task only if its
  tests fail before the reference fix and pass after it on this computer.
- **No looking up.** The repository has one commit, so the later fix is not in its history. Web tools
  are off. The tests are added after the agent stops, over whatever it did to those files.
- **No add-ons.** Every run starts with an empty home folder and a clean environment: no skills (the
  bundled trail skill included), plugins, hooks, memory or settings of this computer's user, for any
  harness. The runner stops when it finds some.
- **Each harness as it ships.** ramharness keeps its sandbox on. The others run without one, with
  every tool allowed. Codex offers no `apply_patch` tool to a model it does not know, and edits with the shell.

## What the harness itself costs

`overhead.py` starts the three harnesses the same way, against a stand-in model that answers at once.
What is left is the harness: its start, its memory and the size of its first request.

```powershell
python overhead.py --exe ramharness=..\..\engine\target\release\ramharness.exe
```

## What it does not show

- Two Python projects are not all of programming, and 30 tasks are few: a gap of two or three
  tasks can be luck. Use `--trials` for more runs of each.
- Models have seen sympy and django in training. That helps every harness the same.
- It is not a SWE-bench score. The official one uses its own containers and all 500 tasks.
