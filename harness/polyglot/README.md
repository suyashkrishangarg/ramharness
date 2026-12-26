# Aider polyglot benchmark (Python)

`run.py` runs the 34 Python exercises of [Aider's polyglot benchmark](https://github.com/Aider-AI/polyglot-benchmark)
(Exercism exercises) through an agent harness, and grades each one with the exercise's own unit
tests. It compares ramharness with OpenCode on the same model.

**Newer:** `--suite polyglot` in [harness/everyday](../everyday/README.md) runs the same exercises through ramharness, OpenCode and Claude
Code in the isolated machine, with the second try of Aider's own benchmark. This page keeps the older run.

## The rules, the same for every harness

- **Prompt.** The exercise's instructions, followed by Aider's benchmark wording.
- **Hidden tests.** The agent gets the stub file only, as in Aider's first attempt. It may write
  and run its own checks. The reference solution (`.meta/`) is never copied.
- **Grading.** After the agent finishes, the original test file is copied over whatever is there
  and run with `unittest`. Nothing the agent did to tests counts.
- **One attempt per task.** Aider's leaderboard gives a second try with the test output. So these
  numbers are closest to its "pass rate 1", not its headline score.
- **No web.** ramharness's network is off by default, and OpenCode's `webfetch` and `websearch`
  are turned off (`opencode-gemini.json`). Otherwise an agent can look the exercise up online.
- **A clean user setup.** ramharness runs with a fresh `RAMHARNESS_USER_HOME`. OpenCode runs with
  a fresh home and config folder, `OPENCODE_DISABLE_CLAUDE_CODE=1` and `--standalone`. The
  user's own skills, plugins and settings therefore load for neither.
- **Same model, same endpoint.** Both call Google's OpenAI-compatible endpoint with
  `gemini-3.5-flash-lite`.
- **Rate limits.** When a task fails and its log shows a rate-limit error, the runner waits a
  minute and runs it again from scratch, at most twice. A quota error is therefore not counted
  as a wrong answer.

## Run

```powershell
git clone --depth 1 https://github.com/Aider-AI/polyglot-benchmark
$env:GEMINI_API_KEY = "..."
python run.py --benchmark polyglot-benchmark --harness ramharness --exe ramharness.exe `
  --provider gemini --model gemini-3.5-flash-lite --jobs 2 --trials 3 --out results/rh
python run.py --benchmark polyglot-benchmark --harness opencode `
  --model rhbench/gemini-3.5-flash-lite --jobs 2 --trials 3 --out results/oc
python run.py --report results/rh results/oc
```

Pass `--trials N` (`N > 1`) for repeated independent attempts per exercise; `--report` then
adds `pass@k` (passed on at least one trial) and `pass^k` (passed on every trial).

Each task's log (`<out>/<task>.log`) has the agent's output and the test result.

## Results

### 19 December 2026: Nemotron 3.5 Super VL 120B on NVIDIA NIM

| Harness | Model | Passed | Pass rate | Mean time per task |
|---|---|---|---|---|
| ramharness (main, 19 Dec) | nvidia/nemotron-3.5-super-vl-120b-a12b | 10/34 | 29.4% | 77 s |
| OpenCode 2.4.3 | nvidia/nemotron-3.5-super-vl-120b-a12b | 13/34 | 38.2% | 215 s |

- **Setup.** One attempt per exercise, two exercises at a time per harness, and both harnesses
  running at the same time. Every log was checked: none has a rate limit or a runner error.
- **Where they differ.** The harnesses differ on 5 exercises. OpenCode passed beer-song,
  bottle-song, proverb and zipper; ramharness passed poker. The failures read so far are the
  model guessing an interface the hidden tests expect differently, for example returning text
  where a list is expected (beer-song) or taking a string where the tests pass a list (forth).
- **Reading it.** With one run of 34 exercises, a 3-exercise gap is within run-to-run noise.
  Treat it as "no better yet", not as a measured loss. ramharness was about 2.8 times faster
  per task. Repeated runs are needed before claiming either way.
- **Runs that do not count.**
  - An earlier OpenCode run went through the npm `.cmd` shim. cmd.exe cut each prompt at its
    first newline, so OpenCode only saw "# Instructions". The runner now starts `opencode.exe`
    directly.
  - A Gemini 3.5 Flash Lite run ran out of the free daily quota partway, and every later task
    failed with HTTP 429. Count 429s in the logs before you trust a table.
