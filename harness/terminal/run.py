"""Terminal-Bench 2 (89 tasks in containers, graded by each task's own tests), run with the same
model, gateway and limits for every harness.

    python run.py sample --tasks tasks --size 15 > sample.json
    python run.py run    --tasks tasks --only-file sample.json --exe ramharness=/opt/agents/v/ramharness … --out results

The official runner starts each agent with its own installer and settings. This one mounts the
program read-only into the task's published image and changes nothing else, so all harnesses get
the same container, prompt (the task's own words), step limits (none) and time. See README.md.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import shutil
import subprocess
import sys
import threading
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "swe"))
from gateway import Gateway  # noqa: E402

SEED = 20261226
HARNESSES = ["ramharness", "opencode", "claude"]
BRIDGE = "172.17.0.1"  # Docker's own network; the gateway is the only thing of ours on it.


def say(text: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {text}", flush=True)


def docker(*words: str, seconds: float = 300, **more) -> subprocess.CompletedProcess:
    return subprocess.run(["docker", *words], capture_output=True, text=True, errors="replace", timeout=seconds, **more)


def must(*words: str, seconds: float = 300) -> str:
    done = docker(*words, seconds=seconds)
    if done.returncode:
        raise RuntimeError(f"docker {words[0]}: {(done.stderr or done.stdout).strip()[-300:]}")
    return done.stdout


def settings_of(folder: Path) -> dict:
    return tomllib.loads((folder / "task.toml").read_text(encoding="utf-8"))


def sample(args) -> None:
    """Chosen by a seed before anything runs, from the tasks this machine can hold: at most 2 GB of
    memory and 30 minutes. Nobody looks at how a harness does on them first."""
    names = []
    for file in sorted(args.tasks.glob("*/task.toml")):
        task = settings_of(file.parent)
        if task["environment"].get("memory_mb", 0) <= 2048 and task["agent"]["timeout_sec"] <= 1800:
            names.append(file.parent.name)
    drawn = {name for file in args.without for name in json.loads(file.read_text())}
    names = [name for name in names if name not in drawn]
    print(json.dumps(sorted(random.Random(SEED + len(drawn)).sample(names, args.size))))


def command_for(harness: str, model: str, context: int, url: str, home: Path, prompt: str) -> tuple[dict, list[str]]:
    """The environment and the command inside the container. Each harness as it ships, with every
    permission (the container is the wall) and without web search, which could find the answers."""
    env = {"HOME": "/bench", "IS_SANDBOX": "1"}
    if harness == "ramharness":
        env.update(RAMHARNESS_USER_HOME="/bench", RAMHARNESS_NIM_BASE_URL=f"{url}/v1", NVIDIA_API_KEY="bench")
        return env, ["/agent/ramharness", "run", "--provider", "nim", "--model", model, "--root", "/bench/sessions", "--session-id", "task",
                     "--disallowed-tools", "web_fetch,web_search", "--permission-mode", "danger-full-access", prompt]
    if harness == "opencode":
        config = {
            "provider": {"bench": {
                "npm": "@ai-sdk/openai-compatible", "name": "bench", "options": {"baseURL": f"{url}/v1", "apiKey": "bench"},
                "models": {model: {"name": model, "limit": {"context": context, "output": 32000}}},
            }},
            "tools": {"webfetch": False, "websearch": False}, "permission": {"*": "allow", "webfetch": "deny", "websearch": "deny"},
        }
        (home / "opencode.json").write_text(json.dumps(config), encoding="utf-8")
        env.update(OPENCODE_CONFIG="/bench/opencode.json", OPENCODE_DISABLE_CLAUDE_CODE="1")
        return env, ["/agent/bin/opencode", "run", "--standalone", "--format", "json", "--model", f"bench/{model}", prompt]
    env.update(
        ANTHROPIC_BASE_URL=url, ANTHROPIC_API_KEY="bench", ANTHROPIC_DEFAULT_HAIKU_MODEL=model, DISABLE_AUTOUPDATER="1",
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", CLAUDE_CODE_MAX_CONTEXT_TOKENS=str(context),
    )
    return env, ["/agent/claude", "-p", "--dangerously-skip-permissions", "--output-format", "stream-json", "--verbose",
                 "--model", model, "--disallowedTools", "WebFetch,WebSearch", "--", prompt]


END_AGENT = "for p in /proc/[0-9]*; do case \"$(readlink $p/exe)\" in /agent/*) kill -9 ${p#/proc/};; esac; done"


def attempt(args, gateway: Gateway, harness: str, name: str, trial: int) -> dict:
    folder, run_id = args.tasks / name, f"{harness}-{name}-{trial}"
    # Two runs side by side must not share a machine: named after the run too.
    own = f"{args.out.name}-{run_id}"
    out, box, home = args.out / harness, f"tb-{own}", args.work / own
    task = settings_of(folder)
    room, image = task["environment"], task["environment"]["docker_image"]
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir(parents=True)
    docker("rm", "-f", box)
    must("pull", "-q", image, seconds=1800)
    must("run", "-d", "--name", box, "--init", "--dns", "1.1.1.1", "--memory", f"{room.get('memory_mb', 2048)}m", "--cpus", str(max(2, room.get("cpus", 1))),
         "--pids-limit", "2000", "-v", f"{args.exe[harness].parent if harness != 'opencode' else args.exe[harness].parent.parent}:/agent:ro",
         "-v", f"{home}:/bench", "--entrypoint", "sh", image, "-c", "mkdir -p /logs/verifier /logs/agent; exec sleep infinity")
    try:
        prompt = (folder / "instruction.md").read_text(encoding="utf-8").strip()
        url = f"http://{BRIDGE}:{gateway.port}/{run_id}"
        env, command = command_for(harness, args.model, args.context, url, home, prompt)
        flags = [part for key, value in env.items() for part in ("-e", f"{key}={value}")]
        limit, started, timed_out = task["agent"]["timeout_sec"] * args.patience, time.monotonic(), False
        with (out / f"{run_id}.log").open("w", encoding="utf-8") as log:
            process = subprocess.Popen(["docker", "exec", *flags, box, *command], stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
            while process.poll() is None:
                if time.monotonic() - started - gateway.waited(run_id) > limit:
                    timed_out = True
                    docker("exec", box, "sh", "-c", END_AGENT)
                    process.kill()
                    process.wait()
                time.sleep(0.5)
        # Time in the queue for the provider is not the harness's.
        seconds = time.monotonic() - started - gateway.waited(run_id)
        told = gateway.usage.get(run_id, {})
        if told.get("errors") or not told.get("calls") or (told.get("hung") and not timed_out):
            raise RuntimeError("the provider did not answer; run the same command again for this one")
        # What the agent left running stays: some tasks ask for a server.
        must("cp", f"{folder / 'tests'}/.", f"{box}:/tests")
        extra = [part for key, value in (task.get("verifier", {}).get("env") or {}).items() for part in ("-e", f"{key}={value}")]
        try:
            graded = docker("exec", *extra, box, "bash", "/tests/test.sh", seconds=task["verifier"]["timeout_sec"] + 300)
            (out / f"{run_id}.tests").write_text(graded.stdout[-20000:] + graded.stderr[-5000:], encoding="utf-8")
        except subprocess.TimeoutExpired:
            pass
        reward = docker("exec", box, "cat", "/logs/verifier/reward.txt").stdout.strip()
        if (home / "sessions").exists():
            shutil.copytree(home / "sessions", out / f"{run_id}.sessions", dirs_exist_ok=True)
        usage = gateway.usage.get(run_id, {})
        result = {"task": name, "trial": trial, "passed": bool(re.fullmatch(r"1(\.0*)?", reward)), "reward": reward, "exit": process.returncode,
                  "timed_out": timed_out, "seconds": round(seconds, 1), **usage}
        say(f"{'PASS' if result['passed'] else 'FAIL'} {run_id} {seconds:.0f}s {usage.get('input', 0) + usage.get('output', 0):,} tokens, "
            f"{usage.get('calls', 0)} calls{' (out of time)' if timed_out else ''}")
        return result
    finally:
        docker("rm", "-f", box)
        shutil.rmtree(home, ignore_errors=True)


def run(args) -> None:
    if os.environ.get("RAMHARNESS_BENCH_ISOLATED") != "1":
        raise SystemExit("this starts other agents with every permission: only in the isolated machine (harness/isolated)")
    names = json.loads(args.only_file.read_text(encoding="utf-8")) if args.only_file else args.only
    gateway = Gateway(args.upstream, os.environ[args.key_env], args.model, json.loads(args.settings), args.parallel, args.per_minute, args.key_env)
    door = subprocess.Popen(["socat", "-t", "60", f"TCP-LISTEN:{gateway.port},bind={BRIDGE},fork,reuseaddr", f"TCP:127.0.0.1:{gateway.port}"])
    data, lock, left = {}, threading.Lock(), {}
    for harness in args.harness:
        kept = args.out / harness / "results.json"
        kept.parent.mkdir(parents=True, exist_ok=True)
        data[harness] = json.loads(kept.read_text(encoding="utf-8")) if kept.exists() else {"harness": harness, "model": args.model, "results": []}

    def one(job) -> None:
        trial, name, harness = job
        try:
            result = attempt(args, gateway, harness, name, trial)
            with lock:
                data[harness]["results"].append(result)
                (args.out / harness / "results.json").write_text(json.dumps(data[harness], indent=1), encoding="utf-8")
        except Exception as err:  # noqa: BLE001 - one broken task must not end the run
            say(f"ERROR {harness} {name}: {str(err)[:300]}")
        with lock:
            left[name] -= 1
            if not left[name]:
                docker("rmi", "-f", settings_of(args.tasks / name)["environment"]["docker_image"])

    jobs = [(trial, name, harness) for trial in range(1, args.trials + 1) for name in names for harness in args.harness
            if (name, trial) not in {(r["task"], r["trial"]) for r in data[harness]["results"]}]
    for _, name, _ in jobs:
        left[name] = left.get(name, 0) + 1
    try:
        with ThreadPoolExecutor(args.jobs) as pool:
            list(pool.map(one, jobs))
    finally:
        door.kill()


def exe(text: str) -> tuple[str, Path]:
    name, _, path = text.partition("=")
    return name, Path(path)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("sample")
    one.add_argument("--tasks", type=Path, required=True)
    one.add_argument("--size", type=int, default=15)
    one.add_argument("--without", type=Path, nargs="*", default=[], help="files of tasks drawn before")
    two = commands.add_parser("run")
    two.add_argument("--tasks", type=Path, required=True)
    two.add_argument("--only", nargs="*", default=[])
    two.add_argument("--only-file", type=Path)
    two.add_argument("--harness", nargs="+", default=HARNESSES)
    two.add_argument("--exe", nargs="+", type=exe, required=True)
    two.add_argument("--out", type=Path, required=True)
    two.add_argument("--work", type=Path, default=Path("/srv/tb/work"))
    two.add_argument("--model", required=True)
    two.add_argument("--upstream", default="https://integrate.api.nvidia.com/v1")
    two.add_argument("--key-env", default="NVIDIA_API_KEY")
    two.add_argument("--settings", default='{"temperature": 0.6, "top_p": 0.95}')
    two.add_argument("--context", type=int, default=128000)
    two.add_argument("--trials", type=int, default=1)
    two.add_argument("--jobs", type=int, default=3)
    two.add_argument("--parallel", type=int, default=3)
    two.add_argument("--per-minute", type=int, default=38)
    two.add_argument("--patience", type=float, default=2.0, help="times the task's own time limit; the free model is slow")
    args = parser.parse_args()
    if args.command == "sample":
        return sample(args)
    args.exe = dict(args.exe)
    run(args)


if __name__ == "__main__":
    main()
