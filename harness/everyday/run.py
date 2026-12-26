"""Everyday work, four harnesses, one model: chat, research, notes, documents and drafts.

    python run.py run    --cache DIR --exe ramharness=ramharness.exe --out results
    python run.py judge  results --model <another model>
    python run.py report results

The harnesses, the gateway and the settings are those of ../swe. See README.md.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "swe"))

from gateway import Gateway, Pace  # noqa: E402
from run import HARNESSES, command_for, end_leftovers, hand_over, needs_isolation, new_folder, remove, say, start_agent, stay_awake, stop_tree, wait_for_room, without_keys  # noqa: E402
import atlas  # noqa: E402
import daily  # noqa: E402
import fresh  # noqa: E402
import media  # noqa: E402
import polyglot  # noqa: E402
from tasks import TASKS, decoded, words  # noqa: E402



# ---- one turn of each harness ------------------------------------------------

def first(args, harness: str, task: dict, folder: Path, url: str, env: dict) -> list[str]:
    command = command_for(args, harness, folder, url, task["turns"][0], env)
    if harness == "codex":
        command.insert(2, "--skip-git-repo-check")
    if harness == "ramharness" and args.full_access:
        command[2:2] = ["--permission-mode", "danger-full-access"]
    if not task.get("web"):
        return command
    # The page may be read; searching stays off, as only some have a search that works with this model.
    if harness == "ramharness":
        command[command.index("web_fetch,web_search")] = "web_search"
        command[2:2] = ["--allow-network", "--allowed-tools", "web_fetch"]
    elif harness == "opencode":
        file = Path(env["OPENCODE_CONFIG"])
        config = json.loads(file.read_text(encoding="utf-8"))
        config.update(tools={"websearch": False}, permission={"websearch": "deny"})
        file.write_text(json.dumps(config), encoding="utf-8")
    elif harness == "claude":
        command[command.index("WebFetch,WebSearch")] = "WebSearch"
        # It asks its maker about each site first, with an account this run does not have.
        command[1:1] = ["--settings", '{"skipWebFetchPreflight": true}']
    return command


def later(harness: str, command: list[str], prompt: str) -> list[str]:
    """The command that says the next thing in the same conversation."""
    more = [*command[:-1], prompt]
    if harness == "ramharness":
        more.insert(2, "--resume")
    elif harness == "opencode":
        more.insert(2, "--continue")
    elif harness == "claude":
        more.insert(1, "--continue")
    else:
        more[-2:] = ["resume", "--last", prompt]
    return more


def reply_in(harness: str, log: str) -> str:
    """The last thing the harness said to the person."""
    said, step = "", ""
    for line in log.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind = event.get("type")
        if harness == "claude" and kind == "result":
            said = event.get("result") or said
        elif harness == "codex" and kind == "item.completed" and event["item"].get("type") == "agent_message":
            said = event["item"]["text"]
        elif harness == "opencode":
            if kind == "step_start":
                step = ""
            elif kind == "text":
                step += event["part"]["text"]
                said = step
        elif harness == "ramharness" and kind == "result":
            said = event.get("message") or said
    return said


def attempt(args, gateway: Gateway, harness: str, task: dict, trial: int) -> dict:
    out = args.out / harness
    run_id = f"{harness}-{task['id']}-{trial}"
    work = new_folder(args.cache, "day-")
    folder = work / "files"
    folder.mkdir()
    if task.get("files"):
        task["files"](folder)
    env = without_keys(os.environ)
    scripts = Path(sys.executable).parent
    env.update(PATH=f"{scripts}{os.pathsep}{env['PATH']}", VIRTUAL_ENV=str(scripts.parent), PYTHONUTF8="1")
    command = first(args, harness, task, folder, gateway.url(run_id), env)
    if harness == "ramharness":
        command.insert(2, "--json")
    started, timed_out, said = time.monotonic(), False, []

    def turn(number: int, prompt: str) -> None:
        nonlocal timed_out
        log = out / f"{run_id}.{number + 1}.log"
        with log.open("w", encoding="utf-8") as file:
            process = start_agent(later(harness, command, prompt) if number else command, work, folder, env, file)
            while process.poll() is None:
                if time.monotonic() - started - gateway.waited(run_id) > args.limit:
                    timed_out = True
                    stop_tree(process)
                    process.wait()
                time.sleep(0.1)
        said.append(reply_in(harness, log.read_text(encoding="utf-8", errors="replace")))

    for number, prompt in enumerate(task["turns"]):
        turn(number, prompt)
    faults = task["check"](said[-1], folder)
    first_try = not faults
    if faults and task.get("again") and not timed_out:
        hand_over(folder)
        turn(len(task["turns"]), task["again"](faults))
        faults = task["check"](said[-1], folder)
    seconds = time.monotonic() - started - gateway.waited(run_id)
    left = end_leftovers(work)
    usage = gateway.usage.get(run_id, {})
    if usage.get("errors") or (usage.get("hung") and not timed_out):
        remove(work)
        raise RuntimeError("the provider never answered one of its calls; run the same command again for this one")
    made = folder / task["output"] if task.get("output") else None
    # What the judge reads: the file that was asked for, else the talk.
    text = decoded(made) if made and made.is_file() else "\n\n".join(
        f"PERSON: {asked}\n\nANSWER: {answer}" for asked, answer in zip(task["turns"], said))
    (out / f"{run_id}.txt").write_text(text, encoding="utf-8")
    (out / f"{run_id}.reply.txt").write_text(said[-1], encoding="utf-8")
    remove(work)
    say(f"{'FAIL' if faults else 'PASS'} {run_id} {seconds:.0f}s {usage.get('input', 0) + usage.get('output', 0):,} tokens, {usage.get('calls', 0)} calls {' '.join('; '.join(faults).split())[-200:]}")
    return {"task": task["id"], "group": task["group"], "trial": trial, "passed": not faults, "first_try": first_try, "faults": faults, "timed_out": timed_out, "left_running": left,
            "seconds": round(seconds, 1), "words": words(said[-1]), "criteria": task.get("criteria"), **usage}


def run(args) -> None:
    stay_awake()
    suite = {"everyday": lambda: TASKS, "fresh": lambda: fresh.TASKS, "daily": lambda: daily.TASKS, "media": lambda: media.TASKS, "atlas": atlas.tasks, "polyglot": polyglot.tasks}[args.suite]()
    tasks = [t for t in suite if not args.only or t["id"] in args.only or t["group"] in args.only]
    settings = json.loads(args.settings)
    data = {}
    for harness in args.harness:
        kept = args.out / harness / "results.json"
        kept.parent.mkdir(parents=True, exist_ok=True)
        before = json.loads(kept.read_text(encoding="utf-8"))["results"] if kept.exists() else []
        data[harness] = {"harness": harness, "model": args.model, "settings": settings, "results": before}
    gateway = Gateway(args.upstream, os.environ[args.key_env], args.model, settings, args.parallel, args.per_minute, args.key_env)
    lock = Lock()

    def one(job) -> None:
        trial, task, harness = job
        wait_for_room(harness)
        try:
            result = attempt(args, gateway, harness, task, trial)
        except Exception as err:  # noqa: BLE001 - one broken task must not end the run
            return say(f"ERROR {harness} {task['id']}: {str(err)[:300]}")
        with lock:
            data[harness]["results"].append(result)
            (args.out / harness / "results.json").write_text(json.dumps(data[harness], indent=1), encoding="utf-8")

    jobs = [(trial, task, harness) for trial in range(1, args.trials + 1) for task in tasks for harness in args.harness
            if (task["id"], trial) not in {(r["task"], r["trial"]) for r in data[harness]["results"]}]
    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(one, jobs))


# ---- the judge ---------------------------------------------------------------

ASK = """{many} assistants did the same job. Score each result from 1 to 10 as the person who asked for it would.
What counts: it does what was asked and keeps to its limits; every statement is right and nothing is made up;
it is clear, well put and ready to use; nothing needless in it. Judge the content only, not its length as such.

<job>
{job}
</job>
{material}
{results}

Weigh each result in a sentence or two. End with one line of JSON and nothing after it: {{{shape}}}"""


def ask(args, prompt: str) -> str:
    # Streamed: a long thought without a word gets a call cut off on the way.
    body = {"model": args.model, "messages": [{"role": "user", "content": prompt}], "max_tokens": 8000, "temperature": 0.2, "stream": True}
    body["reasoning_effort"] = args.effort
    request = urllib.request.Request(f"{args.upstream}/chat/completions", json.dumps(body).encode(), {
        "Authorization": f"Bearer {os.environ[args.key_env]}", "Content-Type": "application/json"})
    for tried in range(8):
        Pace(args.key_env, 39).turn()
        try:
            said = ""
            with urllib.request.urlopen(request, timeout=120) as answer:
                for line in answer:
                    if line.startswith(b"data: {"):
                        for choice in json.loads(line[6:]).get("choices") or []:
                            said += (choice.get("delta") or {}).get("content") or ""
            return said
        except OSError as err:
            say(f"  the judge did not answer ({err}); again")
            time.sleep(min(10 * 2 ** tried, 120))
    return ""


def judge(args) -> None:
    kept = args.out / "judged.json"
    scores = json.loads(kept.read_text(encoding="utf-8")) if kept.exists() else {}
    jobs = []
    here = [h for h in HARNESSES if (args.out / h / "results.json").exists()]
    for task in (t for t in [*TASKS, *fresh.TASKS, *daily.TASKS] if t["judge"]):
        for trial in range(1, args.trials + 1):
            files = {h: args.out / h / f"{h}-{task['id']}-{trial}.txt" for h in here}
            if all(f.exists() for f in files.values()):
                order = here[:]
                random.Random(f"{task['id']}{trial}").shuffle(order)
                # Each result stands once in each place.
                jobs += [(task, trial, files, order[n:] + order[:n], n + 1) for n in range(len(order))]
    lock = Lock()

    def one(job) -> None:
        task, trial, files, order, reading = job
        name = f"{task['id']}-{trial}-{reading}"
        if name in scores:
            return
        material = ""
        if task.get("files"):
            work = new_folder(args.cache, "judge-")
            task["files"](work)
            material = "\n".join(f"<file name=\"{f.name}\">\n{f.read_text(encoding='utf-8')[:12000]}\n</file>" for f in sorted(work.rglob("*")) if f.is_file())
            remove(work)
        results = "\n".join(f"<result name=\"{letter}\">\n{files[h].read_text(encoding='utf-8')}\n</result>" for letter, h in zip("ABCD", order))
        said = ask(args, ASK.format(many={2: "Two", 3: "Three"}.get(len(order), "Four"), shape=", ".join(f'"{x}": n' for x in "ABCD"[: len(order)]), job="\n".join(task["turns"]), material=material, results=results))
        found = re.findall(r"\{[^{}]*\"A\"[^{}]*\}", said)
        try:
            given = json.loads(found[-1])
            with lock:
                scores[name] = {h: float(given[letter]) for letter, h in zip("ABCD", order)}
                kept.write_text(json.dumps(scores, indent=1), encoding="utf-8")
            say(f"{name} {scores[name]}")
        except (IndexError, ValueError, KeyError, TypeError):
            say(f"{name}: no score in the answer")
            return
        # Why, for whoever reads the scores; with the names back in place of the letters.
        with lock, (args.out / "judged.txt").open("a", encoding="utf-8") as file:
            file.write(f"== {name}: " + ", ".join(f"{letter} is {h}" for letter, h in zip("ABCD", order)) + f"\n{said}\n\n")

    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(one, jobs))


# ---- report ------------------------------------------------------------------

def report(args) -> None:
    runs = {h: json.loads((args.out / h / "results.json").read_text(encoding="utf-8"))["results"]
            for h in HARNESSES if (args.out / h / "results.json").exists()}
    common = set.intersection(*({(r["task"], r["trial"]) for r in rows} for rows in runs.values()))
    judged = args.out / "judged.json"
    scores = json.loads(judged.read_text(encoding="utf-8")) if judged.exists() else {}
    say(f"{len(common)} runs in common\n\n| Harness | Right | Score by the judge | Mean tokens | Mean time | without the model | Mean calls | Words in a reply |\n|---|---|---|---|---|---|---|---|")
    for harness, rows in runs.items():
        rows = [r for r in rows if (r["task"], r["trial"]) in common]
        n = max(len(rows), 1)
        mean = lambda pick: sum(pick(r) for r in rows) / n  # noqa: E731
        given = [s[harness] for s in scores.values()]
        say(f"| {harness} | {sum(r['passed'] for r in rows)}/{len(rows)} | {f'{sum(given) / len(given):.1f}' if given else ''} "
            f"| {mean(lambda r: r['input'] + r['output']):,.0f} | {mean(lambda r: r['seconds']):.0f} s | {mean(lambda r: r['seconds'] - r['model']):.0f} s "
            f"| {mean(lambda r: r['calls']):.1f} | {mean(lambda r: r['words']):.0f} |")
    say("\n| Task | " + " | ".join(runs) + " |\n|---|" + "---|" * len(runs))
    for task, trial in sorted(common):
        cells = []
        for harness, rows in runs.items():
            row = next(r for r in rows if (r["task"], r["trial"]) == (task, trial))
            given = [s[harness] for name, s in scores.items() if name.startswith(f"{task}-{trial}-")]
            cells.append(f"{'yes' if row['passed'] else 'no'}, {(row['input'] + row['output']) / 1000:.0f}k, {row['seconds']:.0f} s" + (f", {sum(given) / len(given):.1f}" if given else ""))
        say(f"| {task}{f' #{trial}' if trial > 1 else ''} | " + " | ".join(cells) + " |")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="what", required=True)
    r = sub.add_parser("run")
    r.add_argument("--exe", nargs="*", default=[], metavar="HARNESS=PATH")
    r.add_argument("--harness", nargs="+", choices=HARNESSES, default=HARNESSES)
    r.add_argument("--model", default="nvidia/nemotron-3.5-super-vl-120b-a12b")
    r.add_argument("--settings", default='{"temperature": 0.6, "top_p": 0.95, "max_tokens": 32000}')
    r.add_argument("--context", type=int, default=128000)
    r.add_argument("--jobs", type=int, default=2, help="agents at once")
    r.add_argument("--parallel", type=int, default=2, help="model calls at once, of all agents together")
    r.add_argument("--per-minute", type=int, default=24, help="model calls a minute, of all agents together")
    r.add_argument("--suite", choices=["everyday", "fresh", "daily", "media", "atlas", "polyglot"], default="everyday", help="fresh: writing nobody tuned on; daily: small jobs nobody tuned on; media: slides, video, animation, 3D; atlas: questions about codebases; polyglot: Aider's Python exercises")
    r.add_argument("--limit", type=int, default=900, help="seconds one run may take, waiting for its turn not counted")
    r.add_argument("--full-access", action="store_true", help="ramharness without its sandbox, as the others always run")
    r.add_argument("--variant", type=Path, help="a ramharness variant file, to compare settings; not for comparing harnesses")
    r.add_argument("--only", nargs="*", default=[], help="tasks or groups")
    r.add_argument("--out", type=Path, required=True)
    j = sub.add_parser("judge")
    j.add_argument("out", type=Path)
    j.add_argument("--model", required=True, help="not the model that did the work")
    j.add_argument("--jobs", type=int, default=2)
    j.add_argument("--effort", default="low", help="how long the judge thinks")
    for p in (r, j):
        p.add_argument("--cache", type=Path, required=True)
        p.add_argument("--upstream", default="https://integrate.api.nvidia.com/v1")
        p.add_argument("--key-env", default="NVIDIA_API_KEY")
        p.add_argument("--trials", type=int, default=1)
    sub.add_parser("report").add_argument("out", type=Path)
    args = parser.parse_args()
    args.out = args.out.resolve()
    if args.what != "report":
        args.cache = args.cache.resolve()
    if args.what == "run":
        if why := needs_isolation(args.harness, args.suite):
            parser.error(why)
        args.exe = dict(e.split("=", 1) for e in args.exe)
    {"run": run, "judge": judge, "report": report}[args.what](args)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
