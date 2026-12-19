# Aider polyglot benchmark (Python)

`run.py` runs the 34 Python exercises of [Aider's polyglot benchmark](https://github.com/Aider-AI/polyglot-benchmark)
(Exercism exercises) through an agent harness, and grades each one with the exercise's own unit
tests. It compares ramharness with OpenCode on the same model.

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
  --provider gemini --model gemini-3.5-flash-lite --jobs 2 --out results/rh
python run.py --benchmark polyglot-benchmark --harness opencode `
  --model rhbench/gemini-3.5-flash-lite --jobs 2 --out results/oc
python run.py --report results/rh results/oc
```

Each task's log (`<out>/<task>.log`) has the agent's output and the test result.
