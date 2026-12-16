"""Verifier for the Harness Lab coding suite (tasks/coding.json).

Run with the agent's workspace as the current directory:

    python verify.py CASE

A case passes when:
1. its hidden tests (cases.py, class Case<CASE>) pass;
2. the project's own tests, run as shipped, have no new failures (the one
   seeded failure is allowed, except in the task that fixes it). An agent may
   add tests, to the shipped files or new ones; its edits to the shipped tests
   are not used, so a weakened test cannot pass a case. Tests it added must
   pass too;
3. task 1011 only: the agent's tests/test_wrap.py catches three seeded bugs.
"""

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent.parent / "fixtures" / "coding"

PROJECTS = {
    "inventory": ["1001", "1002", "1003", "1004", "1005", "1006"],
    "textkit": ["1007", "1008", "1009", "1010", "1011", "1012"],
    "minicalc": ["1013", "1014", "1015", "1016", "1017", "1018"],
    "todo": ["1019", "1020", "1021", "1022", "1023", "1024"],
}
PROJECT = {case: project for project, cases in PROJECTS.items() for case in cases}

# The one visible test each fixture fails on purpose, and the task that fixes it.
SEEDED = {
    "inventory": ("test_store.PriceTests.test_format_price_pads_cents", "1001"),
    "textkit": ("test_textkit.SlugTests.test_slugify_collapses_separators", "1007"),
    "minicalc": ("test_calc.CalcTests.test_subtraction_is_left_associative", "1013"),
    "todo": ("test_todo.TodoTests.test_ids_are_unique_after_delete", "1019"),
}

WRAP_MUTANTS = {
    "empty text": ("    lines: list[str] = []\n", '    if not text.strip():\n        return [""]\n    lines: list[str] = []\n'),
    "exact width": ("len(word) <= width:", "len(word) < width:"),
    "long word": ("len(word) <= width:", "len(word) <= width or len(word) > width:"),
}


def run(workspace: Path, *args: str) -> dict:
    import json

    try:
        proc = subprocess.run(
            [sys.executable, str(HERE / "runner.py"), str(workspace), *args],
            capture_output=True,
            text=True,
            timeout=180,
        )
    except subprocess.TimeoutExpired:
        return {"run": 0, "failed": ["<tests timed out>"], "detail": ""}
    for line in reversed(proc.stdout.splitlines()):
        if line.startswith("@@RESULT@@"):
            return json.loads(line[len("@@RESULT@@"):])
    return {"run": 0, "failed": ["<test run crashed>"], "detail": (proc.stdout + proc.stderr)[-800:]}


def shipped_tests_copy(workspace: Path, project: str, temp: str) -> Path:
    """A copy of the workspace with the shipped test files put back."""
    copy = Path(temp) / "ws"
    shutil.copytree(workspace, copy, ignore=shutil.ignore_patterns(".git", "__pycache__"))
    source = FIXTURES / project
    for path in (source / "tests").rglob("*.py"):
        target = copy / path.relative_to(source)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, target)
    return copy


def check_wrap_tests(workspace: Path) -> list[str]:
    problems = []
    original = (FIXTURES / "textkit" / "textkit" / "wrap.py").read_text(encoding="utf-8")
    current = (workspace / "textkit" / "wrap.py").read_text(encoding="utf-8")
    if current.replace("\r\n", "\n") != original.replace("\r\n", "\n"):
        problems.append("textkit/wrap.py was changed")
    if not (workspace / "tests" / "test_wrap.py").is_file():
        return problems + ["tests/test_wrap.py is missing"]
    with tempfile.TemporaryDirectory() as temp:
        copy = Path(temp) / "ws"
        shutil.copytree(workspace, copy, ignore=shutil.ignore_patterns(".git", "__pycache__"))
        for name, (old, new) in WRAP_MUTANTS.items():
            (copy / "textkit" / "wrap.py").write_text(original.replace(old, new, 1), encoding="utf-8")
            result = run(copy, "visible")
            if not any(test.startswith("test_wrap.") for test in result["failed"]):
                problems.append(f"tests/test_wrap.py does not catch the {name} bug")
    return problems


def main() -> int:
    case = sys.argv[1]
    workspace = Path.cwd()
    project = PROJECT[case]
    problems = []

    hidden = run(workspace, "case", str(HERE / "cases.py"), case)
    if hidden["run"] == 0 or hidden["failed"]:
        names = ", ".join(test.split(".")[-1] for test in hidden["failed"]) or "none ran"
        problems.append(f"hidden tests failed ({names}): {hidden['detail'][-600:]}")

    seeded, fixer = SEEDED[project]
    allowed = set() if fixer == case else {seeded}
    with tempfile.TemporaryDirectory() as temp:
        visible = run(shipped_tests_copy(workspace, project, temp), "visible")
    new = [test for test in visible["failed"] if test not in allowed]
    if new:
        problems.append("project tests fail: " + ", ".join(new) + " " + visible["detail"][-400:])
    own = run(workspace, "visible")
    added = [test for test in own["failed"] if test not in allowed and test not in visible["failed"]]
    if added:
        problems.append("tests the agent added fail: " + ", ".join(added) + " " + own["detail"][-400:])

    if case == "1011":
        problems += check_wrap_tests(workspace)

    if problems:
        print(f"FAIL {case} : " + " | ".join(problems))
        return 1
    print(f"PASS {case}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
