"""SWE-bench Verified without Docker: real bugs in sympy and django, fixed by an agent and graded
by the project's own tests.

    python run.py prepare --cache DIR --repos sympy django --sample 30
    python run.py run     --cache DIR --exe ramharness=ramharness.exe --out results
    python run.py report  results/ramharness results/opencode results/claude results/codex

`prepare` picks the tasks (a seeded sample, chosen before any harness runs) and keeps those whose
tests fail before the reference fix and pass after it on this computer. See README.md.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock

from gateway import Gateway

ROWS = ("https://datasets-server.huggingface.co/rows?dataset=princeton-nlp%2FSWE-bench_Verified"
        "&config=default&split=test&offset={offset}&length=100")
REPOS = {
    "sympy": {"repo": "sympy/sympy", "needs": ["mpmath<1.4"]},
    "django": {"repo": "django/django", "needs": ["asgiref", "pytz", "sqlparse", "tzdata"]},
}
PYTHON = "3.9"
HARNESSES = ["ramharness", "opencode", "claude", "codex"]
SEED = 20261222
AGENT_TIMEOUT = 1800
TEST_TIMEOUT = 900

PROMPT = """The repository in the current folder has the problem described below. Change the code so the problem is solved.

<issue>
{issue}
</issue>

- Fix it in the project's own source files. The tests that decide are hidden; you do not have to add or change tests.
- `python` runs this project's environment; everything it needs is installed. There is no network.
- Nobody is here to answer questions. Work until the problem is solved and you have checked it.
"""


class Slept(Exception):
    """The computer slept during an attempt, so neither its time nor its result counts."""


def say(text: str) -> None:
    print(text, flush=True)


def new_folder(cache: Path, prefix: str) -> Path:
    """A folder to work in. Not in the temp folder: Windows cleans that by itself, and once took
    every empty `__init__.py` from under all running agents."""
    root = cache / "work"
    root.mkdir(exist_ok=True)
    return Path(tempfile.mkdtemp(prefix=prefix, dir=root))


def remove(folder: Path) -> None:
    """Deletes a work folder, with git's read-only files."""

    def writable(function, path, _):
        try:
            os.chmod(path, 0o700)
            function(path)
        except OSError:
            pass

    shutil.rmtree(folder, onexc=writable)
    if Path(f"{folder}.room").exists():
        shutil.rmtree(f"{folder}.room", onexc=writable)


def free_memory() -> float:
    """Free memory in GB; plenty where it cannot be told."""
    if sys.platform == "win32":
        import ctypes

        # MEMORYSTATUSEX: two 32-bit numbers, then seven 64-bit ones; the second of those is what is free.
        status = (ctypes.c_uint64 * 8)()
        status[0] = ctypes.sizeof(status)
        ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status))
        return status[2] / 2**30
    try:
        found = re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text())
        return int(found[1]) / 2**20 if found else 99.0
    except OSError:
        return 99.0


STARTING = Lock()


def wait_for_room(harness: str) -> None:
    """One more agent on a full computer slows them all down, or ends them."""
    # ramharness itself takes some 11 MB, the others up to 800.
    need = 1.0 if harness == "ramharness" else 3.0
    with STARTING:
        for _ in range(120):
            if free_memory() >= need:
                break
            time.sleep(5)
        time.sleep(1)


def stay_awake() -> None:
    """Keeps Windows from sleeping while this process lives. Changes no setting."""
    if os.name == "nt":
        import ctypes

        continuous, system_required = 0x80000000, 0x00000001
        ctypes.windll.kernel32.SetThreadExecutionState(continuous | system_required)


AGENT_USER = "bench"


def without_keys(env: dict) -> dict:
    """Keys on this computer are not the model's business."""
    return {name: value for name, value in env.items() if not re.search("API_KEY|TOKEN|SECRET|PASSWORD", name.upper())}


def lowered(env: dict | None = None) -> dict:
    """What runs an agent, or code it wrote, as a user without rights when this
    is the root of a throwaway machine: the runner holds the keys."""
    if os.name == "nt" or os.geteuid() != 0:
        return {} if env is None else {"env": env}
    env = without_keys(os.environ if env is None else env) if env is None else dict(env)
    if env.get("HOME", "/root") == "/root":
        env["HOME"] = f"/home/{AGENT_USER}"
    return {"env": env, "user": AGENT_USER, "group": AGENT_USER, "extra_groups": []}


def hand_over(folder: Path) -> None:
    """Gives `folder` to the user the agent runs as."""
    if os.name != "nt" and os.geteuid() == 0:
        subprocess.run(["chown", "-R", f"{AGENT_USER}:{AGENT_USER}", str(folder)], check=True)


def start_agent(command: list, work: Path, cwd: Path, env: dict, log) -> subprocess.Popen:
    hand_over(work)
    env = {**env, "BENCH_RUN": work.name}
    room = Path(__file__).resolve().parents[1] / "isolated" / "room.sh"
    if os.name != "nt" and os.geteuid() == 0:
        env = lowered(env)["env"]
        command = ["bash", str(room), str(work), env["BENCH_GATEWAY_PORT"], *command]
        return subprocess.Popen(command, cwd=cwd, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                start_new_session=True, env=env)
    return subprocess.Popen(command, cwd=cwd, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                            start_new_session=os.name != "nt", **lowered(env))


def sh(command: list, cwd: Path | None = None, **more) -> subprocess.CompletedProcess:
    if cwd is not None:
        more = {**more, **lowered(more.get("env"))}
    return subprocess.run([str(c) for c in command], cwd=cwd, capture_output=True, text=True,
                          encoding="utf-8", errors="replace", stdin=subprocess.DEVNULL, **more)


def must(command: list, cwd: Path | None = None, **more) -> str:
    done = sh(command, cwd, **more)
    for pause in (20, 60, 180):
        if not done.returncode or done.stderr or done.stdout:
            break
        # It died without a word: the computer was short of memory, not the command wrong.
        time.sleep(pause)
        done = sh(command, cwd, **more)
    if done.returncode:
        raise RuntimeError(f"{command[:4]} failed with {done.returncode:#x}: {(done.stderr or done.stdout)[-800:]}")
    return done.stdout


# ---- tasks -------------------------------------------------------------------

def fetch(cache: Path) -> list[dict]:
    kept = cache / "swe-bench-verified.json"
    if not kept.exists():
        rows: list[dict] = []
        for offset in range(0, 500, 100):
            with urllib.request.urlopen(ROWS.format(offset=offset), timeout=120) as answer:
                rows += [r["row"] for r in json.load(answer)["rows"]]
        kept.write_text(json.dumps(rows), encoding="utf-8")
    return json.loads(kept.read_text(encoding="utf-8"))


def name_of(task: dict) -> str:
    return next(name for name, r in REPOS.items() if r["repo"] == task["repo"])


def venv(cache: Path, name: str) -> Path:
    """The Python environment of a project; its scripts folder goes first on PATH."""
    home = cache / f"venv-{name}"
    bin_dir = home / ("Scripts" if os.name == "nt" else "bin")
    if not bin_dir.exists():
        must(["uv", "venv", "--python", PYTHON, home])
        must(["uv", "pip", "install", "--python", home, *REPOS[name]["needs"]])
    return bin_dir


def environment(cache: Path, name: str, workspace: Path) -> dict:
    env = dict(os.environ)
    bin_dir = venv(cache, name)
    env["PATH"] = f"{bin_dir}{os.pathsep}{env['PATH']}"
    env["VIRTUAL_ENV"] = str(bin_dir.parent)
    env["PYTHONPATH"] = str(workspace)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    env["PYTHONUTF8"] = "1"
    return env


def checkout(cache: Path, task: dict, workspace: Path) -> None:
    """The project as it was, with a history of one commit: the fix is not there to be found."""
    source = cache / f"{name_of(task)}.git"
    workspace.mkdir(parents=True)
    packed = workspace.parent / "tree.tar"
    must(["git", "-C", source, "archive", "-o", packed, task["base_commit"]])
    shutil.unpack_archive(packed, workspace)
    packed.unlink()
    hand_over(workspace.parent)
    git = ["git", "-c", "user.name=bench", "-c", "user.email=bench@localhost", "-c", "core.autocrlf=false"]
    must([*git, "init", "-q"], workspace)
    must([*git, "add", "-A"], workspace)
    must([*git, "commit", "-q", "-m", "The project"], workspace)


def apply(workspace: Path, patch: str) -> None:
    file = workspace.parent / "change.patch"
    file.write_text(patch, encoding="utf-8", newline="\n")
    must(["git", "apply", "--whitespace=nowarn", file], workspace)
    file.unlink()


def drop_device_files(workspace: Path) -> None:
    """Git Bash turns `> nul` into a file of that name, which git on Windows cannot add."""
    if os.name != "nt":
        return
    for folder, dirs, files in os.walk(workspace):
        dirs[:] = [d for d in dirs if d != ".git"]
        for name in files:
            if name.split(".")[0].lower() in ("nul", "con", "prn", "aux"):
                os.remove("\\\\?\\" + os.path.join(os.path.abspath(folder), name))


def touched(patch: str) -> list[str]:
    return re.findall(r"^diff --git a/(\S+) b/", patch, re.M)


def passing(cache: Path, task: dict, workspace: Path) -> set[str]:
    """Runs the test files of the task and returns the names that passed."""
    files = [f for f in touched(task["test_patch"]) if f.endswith(".py")]
    env = environment(cache, name_of(task), workspace)
    if name_of(task) == "sympy":
        command = ["python", "bin/test", "-C", "--verbose", *[f for f in files if "/test_" in f]]
        found = r"^(test_\w+)(?:\[[^\]]*\])? +ok\b"
    else:
        labels = sorted({f[len("tests/"):-3].replace("/", ".") for f in files if f.startswith("tests/")})
        command = ["python", "tests/runtests.py", "--verbosity", "2", "--settings=test_sqlite", "--parallel", "1", *labels]
        found = r"^(\w+ \([\w.]+\)).*? \.\.\. ok$"
    # CreateProcess looks on this process's PATH, not on `env`'s.
    command[0] = str(venv(cache, name_of(task)) / command[0])
    try:
        done = sh(command, workspace, env=env, timeout=TEST_TIMEOUT)
    except subprocess.TimeoutExpired:
        return set()
    text = done.stdout + "\n" + done.stderr
    if name_of(task) == "django":
        # A test with a docstring puts it on a second line, before the result.
        text = re.sub(r"^(\w+ \([\w.]+\))\n[^\n]*( \.\.\. )", r"\1\2", text, flags=re.M)
    return set(re.findall(found, text, re.M))


def wanted(task: dict) -> set[str]:
    return {name for key in ("FAIL_TO_PASS", "PASS_TO_PASS") for name in json.loads(task[key])}


def check(cache: Path, task: dict) -> dict | None:
    """The tests that decide this task here, or None when it cannot be judged on this computer."""
    work = new_folder(cache, "check-")
    try:
        checkout(cache, task, work / "repo")
        apply(work / "repo", task["test_patch"])
        before = passing(cache, task, work / "repo")
        apply(work / "repo", task["patch"])
        after = passing(cache, task, work / "repo")
    except Exception as err:  # noqa: BLE001 - any failure means the task is not usable
        say(f"skip {task['instance_id']}: {str(err)[:200]}")
        return None
    finally:
        remove(work)
    fixed = [t for t in json.loads(task["FAIL_TO_PASS"]) if t in after and t not in before]
    if len(fixed) != len(json.loads(task["FAIL_TO_PASS"])):
        say(f"skip {task['instance_id']}: its failing tests cannot be told apart here")
        return None
    say(f"ok   {task['instance_id']}")
    return {**task, "decides": sorted(wanted(task) & after)}


def prepare(args) -> None:
    args.cache.mkdir(parents=True, exist_ok=True)
    for name in args.repos:
        source = args.cache / f"{name}.git"
        if not source.exists():
            say(f"cloning {name}")
            must(["git", "clone", "--bare", "-q", f"https://github.com/{REPOS[name]['repo']}", source])
        venv(args.cache, name)
    tasks = [t for t in fetch(args.cache) if t["repo"] in {REPOS[n]["repo"] for n in args.repos}]
    seen = {t["instance_id"] for other in args.without for t in json.loads(other.read_text(encoding="utf-8"))}
    tasks = [t for t in tasks if t["instance_id"] not in seen and (not args.difficulty or t["difficulty"] in args.difficulty)]
    picked = []
    each = args.sample // len(args.repos)
    for name in args.repos:
        mine = sorted((t for t in tasks if name_of(t) == name), key=lambda t: t["instance_id"])
        random.Random(args.seed).shuffle(mine)
        with ThreadPoolExecutor(args.jobs) as pool:
            # Some cannot be judged here, so look at a few more than are needed, in order.
            usable = [t for t in pool.map(lambda t: check(args.cache, t), mine[: each * 2]) if t]
        picked += usable[:each]
    (args.cache / args.tasks).write_text(json.dumps(picked, indent=1), encoding="utf-8")
    say(f"{len(picked)} tasks in {args.cache / args.tasks}")


# ---- harnesses ---------------------------------------------------------------

def npm_exe(name: str, *inside: str) -> str:
    """The program itself, not npm's `.cmd` shim: cmd.exe cuts a prompt at its first newline."""
    found = shutil.which(name)
    if not found:
        raise SystemExit(f"{name} is not on PATH; pass --exe")
    exe = Path(found).parent.joinpath("node_modules", *inside)
    return str(exe) if Path(found).suffix.lower() in (".cmd", ".bat", "") and exe.exists() else found


ADD_ONS = (".trail", ".ramharness", ".opencode", ".claude", ".codex")


def bare(home: Path, workspace: Path, env: dict) -> None:
    """Each harness runs as it ships. Whatever this computer's user added to one of them (skills,
    plugins, hooks, memory, settings) stays out, or the numbers would be about the add-on."""
    for name in list(env):
        if name.startswith(("RAMHARNESS_", "OPENCODE", "CLAUDE", "CODEX", "OPENAI")):
            del env[name]
    if any(home.iterdir()):
        raise RuntimeError(f"{home} is not empty")
    found = [name for name in ADD_ONS if (workspace / name).exists()]
    if found:
        raise RuntimeError(f"the project brings add-ons: {', '.join(found)}")


def command_for(args, harness: str, workspace: Path, url: str, prompt: str, env: dict) -> list[str]:
    named = args.exe.get(harness)
    home = workspace.parent / "home"
    home.mkdir(exist_ok=True)
    bare(home, workspace, env)
    if harness == "ramharness":
        env.update(RAMHARNESS_USER_HOME=str(home), RAMHARNESS_NIM_BASE_URL=f"{url}/v1", NVIDIA_API_KEY="bench")
        return [named or "ramharness", "run", "--provider", "nim", "--model", args.model, "--workspace", str(workspace),
                "--root", str(workspace.parent / "sessions"), "--session-id", "task", "--disallowed-tools", "web_fetch,web_search",
                *(["--variant", str(args.variant.resolve())] if args.variant else []), prompt]
    env.update(HOME=str(home), USERPROFILE=str(home))
    if harness == "opencode":
        config = {
            "$schema": "https://opencode.ai/config.json",
            "provider": {"bench": {
                "npm": "@ai-sdk/openai-compatible", "name": "bench",
                "options": {"baseURL": f"{url}/v1", "apiKey": "bench"},
                "models": {args.model: {"name": args.model, "limit": {"context": args.context, "output": 32000}}},
            }},
            "tools": {"webfetch": False, "websearch": False},
            "permission": {"webfetch": "deny", "websearch": "deny"},
        }
        file = workspace.parent / "opencode.json"
        file.write_text(json.dumps(config), encoding="utf-8")
        cache = os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache"
        env.update(
            OPENCODE_CONFIG=str(file), OPENCODE_DISABLE_CLAUDE_CODE="1",
            XDG_CONFIG_HOME=str(home / ".config"), XDG_DATA_HOME=str(home / ".local/share"),
            XDG_STATE_HOME=str(home / ".local/state"), XDG_CACHE_HOME=str(cache),
        )
        exe = named or npm_exe("opencode", "@opencode", "cli", "bin", "opencode.exe")
        return [exe, "run", "--standalone", "--format", "json", "--model", f"bench/{args.model}", prompt]
    if harness == "codex":
        env.update(CODEX_HOME=str(home / ".codex"), BENCH_KEY="bench")
        (home / ".codex").mkdir()
        exe = named or npm_exe("codex", "@openai", "codex", "bin", "codex.exe")
        # Its Windows sandbox needs an administrator to set it up, so it runs without, as Claude Code does.
        settings = {
            "model_provider": "bench", "model_context_window": args.context, "web_search": "disabled",
            "model_providers.bench": {"name": "bench", "base_url": f"{url}/v1", "env_key": "BENCH_KEY", "wire_api": "responses"},
            "analytics.enabled": False, "check_for_update_on_startup": False,
        }
        return [exe, "exec", "--json", "--dangerously-bypass-approvals-and-sandbox", "--model", args.model,
                *[part for name, value in settings.items() for part in ("-c", f"{name}={toml(value)}")], "--", prompt]
    for name in list(env):
        if name.startswith(("ANTHROPIC_", "CLAUDE")):
            del env[name]
    env.update(
        ANTHROPIC_BASE_URL=url, ANTHROPIC_API_KEY="bench", CLAUDE_CONFIG_DIR=str(home / ".claude"),
        ANTHROPIC_DEFAULT_HAIKU_MODEL=args.model, CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
        CLAUDE_CODE_MAX_CONTEXT_TOKENS=str(args.context), DISABLE_AUTOUPDATER="1",
    )
    exe = named or npm_exe("claude", "@anthropic-ai", "claude-code", "bin", "claude.exe")
    return [exe, "-p", "--dangerously-skip-permissions", "--output-format", "stream-json", "--verbose",
            "--model", args.model, "--disallowedTools", "WebFetch,WebSearch", "--", prompt]


def toml(value) -> str:
    if isinstance(value, dict):
        return "{" + ", ".join(f"{name} = {toml(inner)}" for name, inner in value.items()) + "}"
    return json.dumps(value)


def stop_tree(process: subprocess.Popen) -> None:
    """Ends the agent and what it started; nothing else on the computer."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(process.pid)], capture_output=True)
    else:
        # The agent leads a session of its own; its room clears itself when asked.
        process.terminate()
        try:
            process.wait(20)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)


def end_leftovers(work: Path) -> int:
    """Ends what outlived the agent of this work folder, such as a server or a search it left in
    the background: it would slow the runs after it. What was started for a run carries its name."""
    if not Path("/proc").is_dir() or os.name == "nt":
        return 0
    mark, ended = f"BENCH_RUN={work.name}".encode(), set()
    for _ in range(20):
        found = 0
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            try:
                if mark in (entry / "environ").read_bytes().split(b"\0"):
                    os.kill(int(entry.name), signal.SIGKILL)
                    ended.add(entry.name)
                    found += 1
            except OSError:
                pass
        if not found:
            break
        time.sleep(0.1)
    return len(ended)


def attempt(args, gateway: Gateway, harness: str, task: dict, trial: int) -> dict:
    out = args.out / harness
    run_id = f"{harness}-{task['instance_id']}-{trial}"
    work = new_folder(args.cache, "run-")
    workspace = work / "repo"
    checkout(args.cache, task, workspace)
    env = environment(args.cache, name_of(task), workspace)
    env = without_keys(env)
    prompt = PROMPT.format(issue=task["problem_statement"].strip())
    command = command_for(args, harness, workspace, gateway.url(run_id), prompt, env)
    started = time.monotonic()
    timed_out = False
    with (out / f"{run_id}.log").open("w", encoding="utf-8") as log:
        process = start_agent(command, work, workspace, env, log)
        looked = time.time()
        while process.poll() is None:
            if time.time() - looked > 120:
                stop_tree(process)
                process.wait()
                raise Slept("the computer slept; run the same command again for this one")
            looked = time.time()
            if time.monotonic() - started - gateway.waited(run_id) > args.limit:
                timed_out = True
                stop_tree(process)
                process.wait()
            time.sleep(0.2)
    # Time in the queue for the provider is not the harness's.
    seconds = time.monotonic() - started - gateway.waited(run_id)
    left = end_leftovers(work)
    told = gateway.usage.get(run_id, {})
    if told.get("errors") or (told.get("hung") and not timed_out):
        remove(work)
        raise RuntimeError("the provider never answered one of its calls; run the same command again for this one")
    tests = touched(task["test_patch"])
    drop_device_files(workspace)
    must(["git", "add", "-A"], workspace)
    diff = must(["git", "diff", "--cached", "HEAD", "--", ".", *[f":(exclude){t}" for t in tests]], workspace)
    (out / f"{run_id}.patch").write_text(diff, encoding="utf-8", newline="\n")
    # Whatever the agent did to the tests that decide does not count.
    for name in tests:
        if sh(["git", "checkout", "-q", "HEAD", "--", name], workspace).returncode:
            (workspace / name).unlink(missing_ok=True)
    try:
        apply(workspace, task["test_patch"])
        missing = sorted(set(task["decides"]) - passing(args.cache, task, workspace))
    except RuntimeError as err:
        missing = [str(err)]
    usage = gateway.usage.get(run_id, {})
    result = {
        "task": task["instance_id"], "trial": trial, "passed": not missing, "missing": missing[:10],
        "changed": bool(diff.strip()), "exit": process.returncode, "timed_out": timed_out, "left_running": left,
        "seconds": round(seconds, 1), **usage,
    }
    if (work / "sessions").exists():
        # `ramharness log task --json --root <this folder>` shows every step.
        shutil.copytree(work / "sessions", out / f"{run_id}.sessions", dirs_exist_ok=True)
    remove(work)
    say(f"{'PASS' if result['passed'] else 'FAIL'} {run_id} {seconds:.0f}s {usage.get('input', 0) + usage.get('output', 0):,} tokens, {usage.get('calls', 0)} calls")
    return result


def run(args) -> None:
    stay_awake()
    tasks = json.loads((args.cache / args.tasks).read_text(encoding="utf-8"))
    if args.only:
        unknown = set(args.only) - {t["instance_id"] for t in tasks}
        if unknown:
            raise SystemExit(f"not in {args.tasks}: {', '.join(sorted(unknown))}")
        tasks = [t for t in tasks if t["instance_id"] in args.only]
    settings = json.loads(args.settings)
    data = {}
    for harness in args.harness:
        kept = args.out / harness / "results.json"
        kept.parent.mkdir(parents=True, exist_ok=True)
        before = json.loads(kept.read_text(encoding="utf-8"))["results"] if kept.exists() else []
        # Passed or failed: a run the provider broke says nothing about the harness.
        before = [r for r in before if not r.get("errors")]
        data[harness] = {"harness": harness, "model": args.model, "settings": settings, "results": before}
    gateway = Gateway(args.upstream, os.environ[args.key_env], args.model, settings, args.parallel, args.per_minute, args.key_env)
    lock = Lock()

    def one(job) -> None:
        trial, task, harness = job
        wait_for_room(harness)
        try:
            result = attempt(args, gateway, harness, task, trial)
        except Exception as err:  # noqa: BLE001 - one broken task must not end the run
            say(f"ERROR {harness} {task['instance_id']}: {str(err)[:300]}")
            return
        with lock:
            data[harness]["results"].append(result)
            (args.out / harness / "results.json").write_text(json.dumps(data[harness], indent=1), encoding="utf-8")

    # The harnesses take each task side by side, so a slow hour at the provider is everyone's.
    jobs = [
        (trial, task, harness)
        for trial in range(1, args.trials + 1) for task in tasks for harness in args.harness
        if (task["instance_id"], trial) not in {(r["task"], r["trial"]) for r in data[harness]["results"]}
    ]
    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(one, jobs))
    say(f"the provider refused {gateway.refusals} calls, which were tried again")


# ---- report ------------------------------------------------------------------

def report(dirs: list[str]) -> None:
    runs = [json.loads((Path(d) / "results.json").read_text(encoding="utf-8")) for d in dirs]
    # Only what every harness finished, so nobody is judged on an easier set.
    common = set.intersection(*({(r["task"], r["trial"]) for r in run["results"]} for run in runs))
    say(f"{len(common)} runs in common\n")
    say("| Harness | Solved | Mean time | without the model | Mean tokens | of them cached | Mean calls |\n|---|---|---|---|---|---|---|")
    for data in runs:
        rows = [r for r in data["results"] if (r["task"], r["trial"]) in common]
        n = max(len(rows), 1)
        mean = lambda pick: sum(pick(r) for r in rows) / n  # noqa: E731
        solved = sum(r["passed"] for r in rows)
        say(f"| {data['harness']} | {solved}/{len(rows)} ({100 * solved / n:.0f}%) | {mean(lambda r: r['seconds']):.0f} s "
            f"| {mean(lambda r: r['seconds'] - r.get('model', 0)):.0f} s "
            f"| {mean(lambda r: r.get('input', 0) + r.get('output', 0)):,.0f} | {mean(lambda r: r.get('cached', 0)):,.0f} | {mean(lambda r: r.get('calls', 0)):.1f} |")
    say("\n| Task | " + " | ".join(d["harness"] for d in runs) + " |\n|---|" + "---|" * len(runs))
    for task, trial in sorted(common):
        marks = ["yes" if next(r for r in d["results"] if (r["task"], r["trial"]) == (task, trial))["passed"] else "no" for d in runs]
        say(f"| {task}{f' #{trial}' if trial > 1 else ''} | " + " | ".join(marks) + " |")


def needs_isolation(harnesses, suite: str = "") -> str | None:
    """Why this run may not start on a computer somebody works on, or None.

    Other harnesses run here without asking and without a sandbox, and some
    tasks need programs that are missing. On 25 December 2026 they installed
    five programs, opened servers to the network and changed the WSL system.
    A profile folder of their own does not hold them; a throwaway machine does.
    """
    if os.environ.get("RAMHARNESS_BENCH_ISOLATED") == "1":
        return None
    others = [name for name in harnesses if name != "ramharness"]
    if others or suite == "atlas":
        what = ", ".join(others) or f"the {suite} suite"
        return f"{what}: only in a virtual machine or container made for it. Set RAMHARNESS_BENCH_ISOLATED=1 there."
    return None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="what", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("--cache", type=Path, required=True)
    p.add_argument("--repos", nargs="+", choices=list(REPOS), default=list(REPOS))
    p.add_argument("--sample", type=int, default=30)
    p.add_argument("--seed", type=int, default=SEED)
    p.add_argument("--tasks", default="tasks.json", help="the file in --cache to write")
    p.add_argument("--without", nargs="*", type=Path, default=[], help="task files whose tasks are left out, for a set nobody has tuned on")
    p.add_argument("--difficulty", nargs="*", default=[], help='only these labels of the data, such as "1-4 hours": how long people would need')
    p.add_argument("--jobs", type=int, default=4)
    r = sub.add_parser("run")
    r.add_argument("--cache", type=Path, required=True)
    r.add_argument("--tasks", default="tasks.json", help="the file in --cache to read")
    r.add_argument("--harness", nargs="+", choices=HARNESSES, default=HARNESSES)
    r.add_argument("--exe", nargs="*", default=[], metavar="HARNESS=PATH")
    r.add_argument("--variant", type=Path, help="a ramharness variant file, to compare settings; not for comparing harnesses")
    r.add_argument("--model", default="nvidia/nemotron-3.5-super-vl-120b-a12b")
    r.add_argument("--upstream", default="https://integrate.api.nvidia.com/v1")
    r.add_argument("--key-env", default="NVIDIA_API_KEY")
    r.add_argument("--settings", default='{"temperature": 0.6, "top_p": 0.95, "max_tokens": 32000}')
    r.add_argument("--context", type=int, default=128000)
    r.add_argument("--trials", type=int, default=1)
    r.add_argument("--limit", type=int, default=AGENT_TIMEOUT, help="seconds one run may take, waiting for its turn not counted")
    r.add_argument("--jobs", type=int, default=6, help="agents at once")
    r.add_argument("--parallel", type=int, default=3, help="model calls at once, of all agents together")
    r.add_argument("--per-minute", type=int, default=38, help="model calls a minute, of all agents together")
    r.add_argument("--only", nargs="*", default=[])
    r.add_argument("--out", type=Path, required=True)
    t = sub.add_parser("report")
    t.add_argument("dirs", nargs="+")
    args = parser.parse_args()
    if args.what == "prepare":
        prepare(args)
    elif args.what == "run":
        if why := needs_isolation(args.harness):
            parser.error(why)
        args.out = args.out.resolve()
        args.cache = args.cache.resolve()
        args.exe = dict(e.split("=", 1) for e in args.exe)
        run(args)
    else:
        report(args.dirs)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
