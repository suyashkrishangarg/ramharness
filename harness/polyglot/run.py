"""Runs the Python exercises of Aider's polyglot benchmark through an agent harness.

The benchmark: https://github.com/Aider-AI/polyglot-benchmark (Exercism exercises). Each task
gives the agent the exercise's instructions and its stub file. The agent edits the stub. The
exercise's unit tests then decide pass or fail.

Rules, the same for every harness:
- The prompt is Aider's own benchmark wording.
- The test file is hidden from the agent, as in Aider's first attempt. The agent may write and
  run its own checks.
- The reference solution (`.meta/`) is never copied into the workspace.
- Neither agent has the web (ramharness's network is off by default; OpenCode's web tools are
  turned off), and each starts from a clean user folder, so the user's own skills, plugins and
  settings do not load.
- After the agent finishes, the original test file is copied in and run with `unittest`, so
  nothing the agent did to tests counts.
- One attempt per task. Aider's leaderboard gives a second attempt with the test output, so
  these numbers are closest to its "pass rate 1", not its headline score.

Usage:
    python run.py --benchmark PATH/polyglot-benchmark --harness ramharness --exe PATH/ramharness.exe \
        --provider gemini --model gemini-3.5-flash-lite --jobs 4 --out results/rh
    python run.py --benchmark ... --harness opencode --model rhbench/gemini-3.5-flash-lite --out results/oc
    python run.py --report results/rh results/oc
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock

PROMPT_TAIL = (
    "Use the above instructions to modify the supplied files: {files}\n"
    "Don't change the names of existing functions or classes, as they may be referenced from "
    "other code like unit tests, etc.\n"
    "Only use standard libraries, don't suggest installing any packages.\n"
)

AGENT_TIMEOUT = 900
TEST_TIMEOUT = 180


def exercises(benchmark: Path) -> list[Path]:
    return sorted(p for p in (benchmark / "python/exercises/practice").iterdir() if p.is_dir())


def prompt_for(exercise: Path, solution_files: list[str]) -> str:
    docs = exercise / ".docs"
    text = ""
    for name in ("introduction.md", "instructions.md", "instructions.append.md"):
        part = docs / name
        if part.exists():
            text += part.read_text(encoding="utf-8") + "\n\n"
    return text + PROMPT_TAIL.format(files=" ".join(solution_files))


def opencode_exe(given: str) -> str:
    """The OpenCode binary itself. npm installs a `.cmd` shim on Windows, and going through
    cmd.exe cuts the command line at 8191 characters, which a long exercise prompt passes."""
    if given:
        return given
    found = shutil.which("opencode")
    if not found:
        raise SystemExit("opencode is not on PATH; pass --exe")
    shim = Path(found)
    if shim.suffix.lower() in (".cmd", ".bat"):
        exe = shim.parent / "node_modules" / "@opencode" / "cli" / "bin" / "opencode.exe"
        if exe.exists():
            return str(exe)
    return found


def run_agent(args, workspace: Path, root: Path, prompt: str, log: Path) -> tuple[int, float]:
    env = dict(os.environ)
    if args.harness == "ramharness":
        # A clean user folder: none of the user's own skills, hooks or settings.
        env["RAMHARNESS_USER_HOME"] = str(workspace.parent / "home")
        (workspace.parent / "home").mkdir(exist_ok=True)
        command = [
            args.exe, "run", "--provider", args.provider, "--workspace", str(workspace),
            "--root", str(root), "--session-id", "task",
        ]
        if args.model:
            command += ["--model", args.model]
        command.append(prompt)
    elif args.harness == "opencode":
        # --standalone: its own process, so it reads this run's config and not a running
        # OpenCode service's.
        command = [opencode_exe(args.exe), "run", "--standalone", "--format", "json",
                   "--model", args.model, prompt]
        # The same endpoint and model ramharness uses, without touching the user's own
        # OpenCode config; the key comes from GEMINI_API_KEY.
        env["OPENCODE_CONFIG"] = str(Path(__file__).with_name("opencode-gemini.json"))
        # A clean home, so the user's own OpenCode config, skills and plugins do not load;
        # ramharness gets the same through RAMHARNESS_USER_HOME. The package cache is kept,
        # so providers are not downloaded again for every task.
        home = workspace.parent / "home"
        home.mkdir(exist_ok=True)
        real_cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
        env.update({
            "HOME": str(home), "USERPROFILE": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"), "XDG_DATA_HOME": str(home / ".local/share"),
            "XDG_STATE_HOME": str(home / ".local/state"), "XDG_CACHE_HOME": str(real_cache),
            # It finds ~/.claude through the real home folder whatever HOME says.
            "OPENCODE_DISABLE_CLAUDE_CODE": "1",
        })
    else:
        raise SystemExit(f"unknown harness {args.harness}")
    started = time.monotonic()
    with log.open("w", encoding="utf-8") as out:
        try:
            result = subprocess.run(
                command, cwd=workspace, env=env, stdin=subprocess.DEVNULL, stdout=out,
                stderr=subprocess.STDOUT, timeout=AGENT_TIMEOUT,
            )
            code = result.returncode
        except subprocess.TimeoutExpired:
            out.write(f"\n[runner] the agent timed out after {AGENT_TIMEOUT}s\n")
            code = -1
    return code, time.monotonic() - started


RATE_LIMIT_RETRIES = 2


def rate_limited(log: Path) -> bool:
    text = log.read_text(encoding="utf-8", errors="replace")
    return "429" in text or "rate-limited" in text or "RESOURCE_EXHAUSTED" in text


def grade(exercise: Path, workspace: Path, tests: list[str]) -> tuple[bool, str]:
    """Runs the exercise's own tests; whatever the agent did to test files does not count."""
    for name in tests:
        shutil.copy(exercise / name, workspace / name)
    modules = [Path(name).stem for name in tests]
    try:
        test = subprocess.run(
            [sys.executable, "-m", "unittest", *modules], cwd=workspace,
            capture_output=True, text=True, encoding="utf-8", errors="replace",
            timeout=TEST_TIMEOUT,
        )
        return test.returncode == 0, (test.stdout + test.stderr)[-1500:]
    except subprocess.TimeoutExpired:
        return False, f"tests timed out after {TEST_TIMEOUT}s"


def opencode_tokens(log: Path) -> int | None:
    """Input (cached included), output and reasoning tokens over every step, the same sum
    ramharness reports as `total_tokens`."""
    total = 0
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.startswith('{"type":"step_finish"'):
            continue
        try:
            tokens = json.loads(line)["part"]["tokens"]
        except (ValueError, KeyError):
            continue
        cache = tokens.get("cache") or {}
        total += sum(tokens.get(k) or 0 for k in ("input", "output", "reasoning"))
        total += (cache.get("read") or 0) + (cache.get("write") or 0)
    return total or None


def agent_tokens(args, root: Path, log: Path) -> int | None:
    if args.harness == "opencode":
        return opencode_tokens(log)
    try:
        out = subprocess.run(
            [args.exe, "log", "task", "--json", "--root", str(root)],
            capture_output=True, text=True, encoding="utf-8", timeout=60,
        )
        events = json.loads(out.stdout)["events"]
    except Exception:
        return None
    total = 0
    for event in events:
        if event["kind"] == "turn.completed":
            total += (event["payload"].get("usage") or {}).get("total_tokens", 0)
    return total


def prepare(exercise: Path, workspace: Path, solution: list[str], tests: list[str], show_tests: bool) -> None:
    """The stub files (and the tests, with --show-tests); never `.meta/`."""
    workspace.mkdir(parents=True)
    for name in solution:
        shutil.copy(exercise / name, workspace / name)
    if show_tests:
        for name in tests:
            shutil.copy(exercise / name, workspace / name)


def run_task(args, exercise: Path, out_dir: Path, trial: int = 1) -> dict:
    config = json.loads((exercise / ".meta/config.json").read_text(encoding="utf-8"))
    solution = config["files"]["solution"]
    tests = config["files"]["test"]
    work = Path(tempfile.mkdtemp(prefix=f"pg-{exercise.name}-t{trial}-"))
    workspace = work / exercise.name
    root = work / "sessions"
    prepare(exercise, workspace, solution, tests, args.show_tests)
    log_name = f"{exercise.name}.t{trial}.log" if args.trials > 1 else f"{exercise.name}.log"
    log = out_dir / log_name
    retries = 0
    while True:
        code, seconds = run_agent(args, workspace, root, prompt_for(exercise, solution), log)
        passed, test_tail = grade(exercise, workspace, tests)
        with log.open("a", encoding="utf-8") as out:
            out.write("\n\n[runner] tests:\n" + test_tail)
        # Running out of free quota is not a wrong answer: the same retry for every harness.
        if passed or retries >= RATE_LIMIT_RETRIES or not rate_limited(log):
            break
        retries += 1
        time.sleep(60)
        shutil.copy(log, log.with_suffix(f".try{retries}.log"))
        # A fresh start: an empty workspace and no earlier session.
        shutil.rmtree(workspace, ignore_errors=True)
        shutil.rmtree(root, ignore_errors=True)
        prepare(exercise, workspace, solution, tests, args.show_tests)
    result = {
        "task": exercise.name, "trial": trial, "passed": passed, "agent_exit": code,
        "rate_limit_retries": retries, "seconds": round(seconds, 1),
        "tokens": agent_tokens(args, root, log),
    }
    shutil.rmtree(work, ignore_errors=True)
    suffix = f" [trial {trial}/{args.trials}]" if args.trials > 1 else ""
    print(f"{'PASS' if passed else 'FAIL'} {exercise.name}{suffix} ({seconds:.0f}s)", flush=True)
    return result


def report(dirs: list[str]) -> None:
    rows = []
    any_multi = False
    for d in dirs:
        data = json.loads((Path(d) / "results.json").read_text(encoding="utf-8"))
        results = data["results"]
        trials = int(data.get("trials", 1))
        if trials > 1:
            any_multi = True
        passed = sum(r["passed"] for r in results)
        tokens = [r["tokens"] for r in results if r["tokens"]]
        by_task: dict[str, list[bool]] = {}
        for r in results:
            by_task.setdefault(r["task"], []).append(bool(r["passed"]))
        pass_any = sum(1 for outcomes in by_task.values() if any(outcomes))
        pass_all = sum(1 for outcomes in by_task.values() if all(outcomes))
        rows.append((
            data["harness"], data["model"], passed, len(results),
            sum(r["seconds"] for r in results) / max(len(results), 1),
            (sum(tokens) / len(tokens)) if tokens else None,
            trials, pass_any, pass_all, len(by_task),
        ))
    if any_multi:
        print("| Harness | Model | Passed (all trials) | Pass rate | pass@k | pass^k | Mean time | Mean tokens |")
        print("|---|---|---|---|---|---|---|---|")
        for harness, model, passed, total, secs, toks, trials, pass_any, pass_all, n_tasks in rows:
            tok = f"{toks:,.0f}" if toks else "n/a"
            print(
                f"| {harness} | {model} | {passed}/{total} ({trials}x) | {100 * passed / max(total, 1):.1f}% "
                f"| {pass_any}/{n_tasks} | {pass_all}/{n_tasks} | {secs:.0f} s | {tok} |"
            )
    else:
        print("| Harness | Model | Passed | Pass rate | Mean time | Mean tokens |")
        print("|---|---|---|---|---|---|")
        for harness, model, passed, total, secs, toks, *_ in rows:
            tok = f"{toks:,.0f}" if toks else "n/a"
            print(f"| {harness} | {model} | {passed}/{total} | {100 * passed / max(total, 1):.1f}% | {secs:.0f} s | {tok} |")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--benchmark", type=Path)
    parser.add_argument("--harness", choices=["ramharness", "opencode"])
    parser.add_argument("--exe", default="")
    parser.add_argument("--provider", default="gemini")
    parser.add_argument("--model", default="")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--trials", type=int, default=1,
                        help="repeated independent runs per task for pass@k / pass^k")
    parser.add_argument("--only", nargs="*", default=[])
    parser.add_argument("--show-tests", action="store_true",
                        help="give the agent the test file too (not Aider's rules)")
    parser.add_argument("--resume", action="store_true",
                        help="go on with a run that was cut off: skip the tasks --out already has")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--report", nargs="*")
    args = parser.parse_args()
    if args.report:
        report(args.report)
        return
    if args.trials < 1:
        parser.error("--trials must be >= 1")
    if not (args.benchmark and args.harness and args.out):
        parser.error("--benchmark, --harness and --out are needed to run")
    args.out.mkdir(parents=True, exist_ok=True)
    tasks = [e for e in exercises(args.benchmark) if not args.only or e.name in args.only]
    work_items = [(e, t) for t in range(1, args.trials + 1) for e in tasks]
    summary = {
        "harness": args.harness, "model": args.model or args.provider,
        "show_tests": args.show_tests, "trials": args.trials,
    }
    saved = args.out / "results.json"
    results: list[dict] = []
    if args.resume and saved.exists():
        before = json.loads(saved.read_text(encoding="utf-8"))
        results = before.pop("results")
        # Results of another model or other rules must not be mixed in.
        if {**before, "trials": args.trials} != summary:
            parser.error(f"{saved} holds a different run: {before}")
        done = {(r["task"], r["trial"]) for r in results}
        work_items = [(e, t) for e, t in work_items if (e.name, t) not in done]
    lock = Lock()

    def run_and_save(item: tuple[Path, int]) -> None:
        result = run_task(args, item[0], args.out, item[1])
        # Saved after every task, so a run that is cut off can go on with --resume.
        with lock:
            results.append(result)
            results.sort(key=lambda r: (r["trial"], r["task"]))
            saved.write_text(json.dumps({**summary, "results": results}, indent=2), encoding="utf-8")

    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        list(pool.map(run_and_save, work_items))
    passed = sum(r["passed"] for r in results)
    print(f"\n{args.harness}: {passed}/{len(results)} passed ({args.trials} trial(s))")


if __name__ == "__main__":
    main()
