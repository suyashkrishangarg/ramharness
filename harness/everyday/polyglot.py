"""The 34 Python exercises of Aider's polyglot benchmark (https://github.com/Aider-AI/polyglot-benchmark).

An agent gets the exercise's text and its stub, with Aider's own words, and never the tests or the
reference solution. Afterwards the exercise's own tests decide. One attempt each, where Aider's table
gives a second one with the tests' output, so these numbers are lower than those there.

POLYGLOT_STORE is the benchmark's folder. Keep it unreadable for the user the agents run as.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

STORE = Path(os.environ.get("POLYGLOT_STORE", Path.home() / ".cache" / "ramharness-polyglot"))

TAIL = """Use the above instructions to modify the supplied files: {files}
Don't change the names of existing functions or classes, as they may be referenced from other code like unit tests, etc.
Only use standard libraries, don't suggest installing any packages.
"""


def copy(exercise: Path, names: list[str], folder: Path) -> None:
    for name in names:
        shutil.copyfile(exercise / name, folder / name)


def grade(exercise: Path, tests: list[str]):
    def check(_reply: str, folder: Path) -> list[str]:
        from run import sh  # the runner of ../swe: runs it as the agents' own user

        copy(exercise, tests, folder)
        try:
            done = sh([sys.executable, "-m", "unittest", *[Path(name).stem for name in tests]], cwd=folder, timeout=180)
        except subprocess.TimeoutExpired:
            return ["the tests took more than three minutes"]
        return [] if done.returncode == 0 else [" ".join((done.stdout + done.stderr).split())[-300:]]
    return check


def tasks() -> list[dict]:
    made = []
    for exercise in sorted((STORE / "python/exercises/practice").iterdir()):
        files = json.loads((exercise / ".meta/config.json").read_text(encoding="utf-8"))["files"]
        parts = [exercise / ".docs" / name for name in ("introduction.md", "instructions.md", "instructions.append.md")]
        text = "".join(part.read_text(encoding="utf-8") + "\n\n" for part in parts if part.exists())
        made.append(dict(
            id=exercise.name, group="polyglot", judge=False, turns=[text + TAIL.format(files=" ".join(files["solution"]))],
            files=lambda folder, exercise=exercise, stub=files["solution"]: copy(exercise, stub, folder),
            check=grade(exercise, files["test"])))
    return made
