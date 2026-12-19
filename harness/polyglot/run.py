"""Runs the Python exercises of Aider's polyglot benchmark through an agent harness.

The benchmark: https://github.com/Aider-AI/polyglot-benchmark (Exercism exercises). Each task
gives the agent the exercise's instructions and its stub file. The agent edits the stub. The
exercise's unit tests then decide pass or fail.

Rules, the same for every harness:
- The prompt is Aider's own benchmark wording.
- The test file is hidden from the agent, as in Aider's first attempt. The agent may write and
  run its own checks.
- The reference solution (`.meta/`) is never copied into the workspace.
- After the agent finishes, the original test file is copied in and run with `unittest`, so
  nothing the agent did to tests counts.
- One attempt per task. Aider's leaderboard gives a second attempt with the test output, so
  these numbers are closest to its "pass rate 1", not its headline score.

Usage:
    python run.py --benchmark PATH/polyglot-benchmark --harness ramharness --exe PATH/ramharness.exe \
        --provider gemini --model gemini-3.5-flash-lite --jobs 4 --out results/rh
    python run.py --benchmark ... --harness opencode --model google/gemini-3.5-flash-lite --out results/oc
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


def run_agent(args, workspace: Path, root: Path, prompt: str, log: Path) -> tuple[int, float]:
    env = dict(os.environ)
    if args.harness == "ramharness":
        command = [
            args.exe, "run", "--provider", args.provider, "--workspace", str(workspace),
            "--root", str(root), "--session-id", "task",
        ]
        if args.model:
            command += ["--model", args.model]
        command.append(prompt)
    elif args.harness == "opencode":
        command = [args.exe or "opencode", "run", "--model", args.model, prompt]
        # OpenCode's Google provider reads this name.
        if "GEMINI_API_KEY" in env:
            env.setdefault("GOOGLE_GENERATIVE_AI_API_KEY", env["GEMINI_API_KEY"])
    else:
        raise SystemExit(f"unknown harness {args.harness}")
    started = time.monotonic()
    with log.open("w", encoding="utf-8") as out:
        try:
            result = subprocess.run(
                command, cwd=workspace, env=env, stdin=subprocess.DEVNULL, stdout=out,
                stderr=subprocess.STDOUT, timeout=AGENT_TIMEOUT,
                shell=sys.platform == "win32" and args.harness == "opencode",
            )
            code = result.returncode
        except subprocess.TimeoutExpired:
            out.write(f"\n[runner] the agent timed out after {AGENT_TIMEOUT}s\n")
            code = -1
    return code, time.monotonic() - started


def ramharness_tokens(args, root: Path) -> int | None:
    if args.harness != "ramharness":
        return None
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


def run_task(args, exercise: Path, out_dir: Path) -> dict:
    config = json.loads((exercise / ".meta/config.json").read_text(encoding="utf-8"))
    solution = config["files"]["solution"]
    tests = config["files"]["test"]
    work = Path(tempfile.mkdtemp(prefix=f"pg-{exercise.name}-"))
    workspace = work / exercise.name
    root = work / "sessions"
    workspace.mkdir()
    for name in solution:
        shutil.copy(exercise / name, workspace / name)
    if args.show_tests:
        for name in tests:
            shutil.copy(exercise / name, workspace / name)
    log = out_dir / f"{exercise.name}.log"
    code, seconds = run_agent(args, workspace, root, prompt_for(exercise, solution), log)
    # The original tests decide; whatever the agent did to test files does not count.
    for name in tests:
        shutil.copy(exercise / name, workspace / name)
    modules = [Path(name).stem for name in tests]
    try:
        test = subprocess.run(
            [sys.executable, "-m", "unittest", *modules], cwd=workspace,
            capture_output=True, text=True, encoding="utf-8", errors="replace",
            timeout=TEST_TIMEOUT,
        )
        passed = test.returncode == 0
        test_tail = (test.stdout + test.stderr)[-1500:]
    except subprocess.TimeoutExpired:
        passed, test_tail = False, f"tests timed out after {TEST_TIMEOUT}s"
    with log.open("a", encoding="utf-8") as out:
        out.write("\n\n[runner] tests:\n" + test_tail)
    result = {
        "task": exercise.name, "passed": passed, "agent_exit": code,
        "seconds": round(seconds, 1), "tokens": ramharness_tokens(args, root),
    }
    shutil.rmtree(work, ignore_errors=True)
    print(f"{'PASS' if passed else 'FAIL'} {exercise.name} ({seconds:.0f}s)", flush=True)
    return result


def report(dirs: list[str]) -> None:
    rows = []
    for d in dirs:
        data = json.loads((Path(d) / "results.json").read_text(encoding="utf-8"))
        results = data["results"]
        passed = sum(r["passed"] for r in results)
        tokens = [r["tokens"] for r in results if r["tokens"]]
        rows.append((
            data["harness"], data["model"], passed, len(results),
            sum(r["seconds"] for r in results) / max(len(results), 1),
            (sum(tokens) / len(tokens)) if tokens else None,
        ))
    print("| Harness | Model | Passed | Pass rate | Mean time | Mean tokens |")
    print("|---|---|---|---|---|---|")
    for harness, model, passed, total, secs, toks in rows:
        tok = f"{toks:,.0f}" if toks else "n/a"
        print(f"| {harness} | {model} | {passed}/{total} | {100 * passed / total:.1f}% | {secs:.0f} s | {tok} |")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--benchmark", type=Path)
    parser.add_argument("--harness", choices=["ramharness", "opencode"])
    parser.add_argument("--exe", default="")
    parser.add_argument("--provider", default="gemini")
    parser.add_argument("--model", default="")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--only", nargs="*", default=[])
    parser.add_argument("--show-tests", action="store_true",
                        help="give the agent the test file too (not Aider's rules)")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--report", nargs="*")
    args = parser.parse_args()
    if args.report:
        report(args.report)
        return
    if not (args.benchmark and args.harness and args.out):
        parser.error("--benchmark, --harness and --out are needed to run")
    args.out.mkdir(parents=True, exist_ok=True)
    tasks = [e for e in exercises(args.benchmark) if not args.only or e.name in args.only]
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = list(pool.map(lambda e: run_task(args, e, args.out), tasks))
    summary = {
        "harness": args.harness, "model": args.model or args.provider,
        "show_tests": args.show_tests, "results": results,
    }
    (args.out / "results.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    passed = sum(r["passed"] for r in results)
    print(f"\n{args.harness}: {passed}/{len(results)} passed")


if __name__ == "__main__":
    main()
