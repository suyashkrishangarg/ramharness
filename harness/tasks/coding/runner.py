"""Runs tests against a workspace in a fresh process and prints one result line.

    runner.py WORKSPACE visible            the project's own tests (tests/)
    runner.py WORKSPACE case CASES ID      the hidden test class Case<ID> in CASES
"""

import importlib.util
import io
import json
import os
import sys
import unittest


def main() -> None:
    workspace, mode = sys.argv[1], sys.argv[2]
    os.chdir(workspace)
    sys.path.insert(0, workspace)
    loader = unittest.TestLoader()
    if mode == "visible":
        tests = os.path.join(workspace, "tests")
        suite = loader.discover(tests, top_level_dir=tests)
    else:
        spec = importlib.util.spec_from_file_location("lab_cases", sys.argv[3])
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        suite = loader.loadTestsFromTestCase(getattr(module, "Case" + sys.argv[4]))
    stream = io.StringIO()
    result = unittest.TextTestRunner(stream=stream, verbosity=0).run(suite)
    failed = [test.id() for test, _ in result.failures + result.errors]
    print(
        "@@RESULT@@"
        + json.dumps({"run": result.testsRun, "failed": failed, "detail": stream.getvalue()[-1500:]})
    )


if __name__ == "__main__":
    main()
