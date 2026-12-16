"""Proves the coding suite is sound: every case must FAIL on the untouched
fixture and PASS with its reference solution. Runs the 48 checks in parallel.

    python harness/tasks/coding/selftest.py
"""

import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from solutions import SOLUTIONS
from verify import FIXTURES, HERE, PROJECT


def check(case: str, solved: bool) -> tuple[str, bool, bool, str]:
    with tempfile.TemporaryDirectory() as temp:
        ws = Path(temp) / "ws"
        shutil.copytree(FIXTURES / PROJECT[case], ws)
        if solved:
            SOLUTIONS[case](ws)
        proc = subprocess.run(
            [sys.executable, str(HERE / "verify.py"), case], cwd=ws, capture_output=True, text=True, timeout=600
        )
        passed = proc.returncode == 0
        return case, solved, passed, (proc.stdout + proc.stderr).strip()[:400]


def main() -> int:
    jobs = [(case, solved) for case in sorted(PROJECT) for solved in (False, True)]
    with ThreadPoolExecutor(12) as pool:
        results = list(pool.map(lambda job: check(*job), jobs))
    bad = [r for r in results if r[1] != r[2]]
    for case, solved, passed, output in bad:
        expected = "PASS with its solution" if solved else "FAIL on the fixture"
        print(f"{case}: expected to {expected}; got: {output}")
    print(f"{len(results) - len(bad)}/{len(results)} checks as expected")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
