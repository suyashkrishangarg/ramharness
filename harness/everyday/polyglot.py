"""The 34 Python exercises of Aider's polyglot benchmark (https://github.com/Aider-AI/polyglot-benchmark).

An agent gets the exercise's text and its stub, with Aider's own words, and never the tests or the
reference solution. Afterwards the exercise's own tests decide. As in Aider's benchmark, whoever fails is
shown the start of the tests' output and has one more try; `passed` counts that one, `first_try` does not.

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


AGAIN = """{errors}

See the testing errors above.
The tests are correct, don't try and change them.
Fix the code in {files} to resolve the errors.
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
        finally:
            for name in tests:
                (folder / name).unlink(missing_ok=True)
        # Aider shows the first 50 lines.
        return [] if done.returncode == 0 else ["\n".join((done.stdout + done.stderr).splitlines()[:50])]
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
            check=grade(exercise, files["test"]),
            again=lambda faults, stub=files["solution"]: AGAIN.format(errors=faults[0], files=" ".join(stub))))
    return made
