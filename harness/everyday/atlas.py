"""Questions about real codebases: a sample of SWE-Atlas QnA, the open part of the Artificial Analysis
Coding Agent Index (https://huggingface.co/datasets/ArtificialAnalysis/SWE-Atlas-QnA-AA, Apache-2.0).

Two questions from each of six repositories. The data's own criteria decide; a model from another maker
reads each answer against them. The published index runs the agents in containers where the projects are
built, asks a stronger judge five times, and counts a question only when every criterion is met. Here the
agents have the source alone, so these numbers compare the harnesses with each other and nothing else.
"""

from __future__ import annotations

import importlib.util
import json
import os
import random
import re
import subprocess
import sys
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock

REPOS = ("secdev/scapy", "paperless-ngx/paperless-ngx", "foxcpp/maddy", "drakkan/sftpgo", "trufflesecurity/trufflehog", "grafana/k6")
ROWS = "https://datasets-server.huggingface.co/rows?dataset=ArtificialAnalysis%2FSWE-Atlas-QnA-AA&config=default&split=test&offset={}&length=100"
STORE = Path(os.environ.get("ATLAS_STORE", Path.home() / ".cache" / "ramharness-atlas"))
FETCHING = Lock()
# ATLAS_JUDGE=later keeps the answers and judges none; `python atlas.py <out>...` judges them afterwards.
JUDGE = os.environ.get("ATLAS_JUDGE", "thinkingmachines/inkling-2-small")
LATER = "not judged yet"

ASK = """You check an answer to a question about a codebase against a list of criteria written by experts.
For each criterion decide only this: is what it states present in the answer? Meaning counts, not wording.
When a criterion makes several statements, all have to be there; of examples after "such as" or "e.g.", one is enough.
Do not judge whether a criterion is sensible, and do not add knowledge of your own.

<question>
{question}
</question>

<answer>
{answer}
</answer>

<criteria>
{criteria}
</criteria>

Go through the criteria one by one with a few words each. End with one line of JSON and nothing after it,
the number of each criterion with true or false: {{"1": true, "2": false}}"""


def git(*arguments: object, cwd: Path) -> None:
    subprocess.run(["git", "-c", "core.longpaths=true", "-c", "core.autocrlf=false", *map(str, arguments)], cwd=cwd, check=True, capture_output=True)


def source(row: dict):
    def lay_out(folder: Path) -> None:
        kept = STORE / row["repository_base_commit"]
        with FETCHING:
            if not (kept / ".done").exists():
                kept.mkdir(parents=True, exist_ok=True)
                git("init", "-q", cwd=kept)
                git("fetch", "-q", "--depth", 1, f"https://github.com/{row['repository_url']}", row["repository_base_commit"], cwd=kept)
                git("update-ref", "refs/heads/main", "FETCH_HEAD", cwd=kept)
                (kept / ".done").touch()
        git("clone", "-q", "--shared", "--branch", "main", kept, folder, cwd=folder)
    return lay_out


def judged(prompt: str) -> str:
    body = {"model": JUDGE, "messages": [{"role": "user", "content": prompt}], "max_tokens": 12000, "temperature": 0.1, "stream": True}
    if "inkling" in JUDGE:
        body["reasoning_effort"] = "low"
    key = os.environ.get("ATLAS_KEY_ENV", "NVIDIA_API_KEY")
    request = urllib.request.Request("https://integrate.api.nvidia.com/v1/chat/completions", json.dumps(body).encode(), {
        "Authorization": f"Bearer {os.environ[key]}", "Content-Type": "application/json"})
    said = ""
    with urllib.request.urlopen(request, timeout=180) as answer:
        for line in answer:
            if line.startswith(b"data: {"):
                for choice in json.loads(line[6:]).get("choices") or []:
                    said += (choice.get("delta") or {}).get("content") or ""
    return said


def grade(row: dict):
    criteria = [(re.sub(r"^\d+(\.\d+)*:\s*", "", item["title"]).strip(), item["annotations"]["type"].startswith("negative")) for item in json.loads(row["rubric"])]

    def check(reply: str, folder: Path | None, now: bool = False) -> list[str]:
        if JUDGE == "later" and not now:
            return [LATER]
        if not reply.strip():
            return [f"{n}: no answer" for n in range(1, len(criteria) + 1)]
        prompt = ASK.format(question=row["prompt"], answer=reply, criteria="\n".join(f"{n}. {text}" for n, (text, _) in enumerate(criteria, 1)))

        def vote(_: int) -> dict | None:
            for tried in range(4):
                try:
                    found = json.loads(re.findall(r"\{[^{}]*\}", judged(prompt))[-1])
                    return {n: bool(found[str(n)]) for n in range(1, len(criteria) + 1)}
                except (OSError, ValueError, KeyError, IndexError):
                    time.sleep(min(5 * 2 ** tried, 60))
            return None

        # The judge is slow, so it is asked three times at once.
        with ThreadPoolExecutor(3) as pool:
            votes = [found for found in pool.map(vote, range(3)) if found]
        if len(votes) < 3:
            raise RuntimeError("the judge did not give three votes")
        return [f"{n}: {text[:90]}" for n, (text, negative) in enumerate(criteria, 1) if (sum(vote[n] for vote in votes) >= 2) == negative]
    return check, len(criteria)


def tasks() -> list[dict]:
    kept = STORE / "tasks.json"
    if not kept.exists():
        STORE.mkdir(parents=True, exist_ok=True)
        rows = [item["row"] for offset in (0, 100) for item in json.load(urllib.request.urlopen(ROWS.format(offset), timeout=60))["rows"]]
        kept.write_text(json.dumps(rows), encoding="utf-8")
    rows = json.loads(kept.read_text(encoding="utf-8"))
    chosen = [row for repo in REPOS for row in random.Random(repo).sample([r for r in rows if r["repository_url"] == repo], 2)]
    made = []
    for row in chosen:
        check, count = grade(row)
        made.append(dict(id=f"{row['repository_url'].split('/')[1]}-{row['task_id'][-4:]}", group="atlas", judge=False, files=source(row), check=check, criteria=count, turns=[row["prompt"]]))
    return made


def judge_later(outs: list[Path]) -> None:
    """Judges the finished runs that have no verdict yet, from the recordings, and keeps the verdicts in
    <out>/<harness>/verdicts.json. A run is finished once <out>/run.txt names it."""
    # Two files here are called run.py; this one is meant, whatever the path says.
    spec = importlib.util.spec_from_file_location("everyday_run", Path(__file__).with_name("run.py"))
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)
    checks = {task["id"]: task["check"] for task in tasks()}
    keeping = threading.Lock()

    def one(log: Path) -> None:
        folder, name = log.parent, log.name.removesuffix(".1.log")
        kept = folder / "verdicts.json"
        try:
            found = checks[name.removeprefix(f"{folder.name}-").rsplit("-", 1)[0]](runner.reply_in(folder.name, log.read_text(encoding="utf-8", errors="replace")), None, now=True)
        except RuntimeError as err:
            print(f"ERROR {name}: {err}", flush=True)
            return
        with keeping:
            verdicts = json.loads(kept.read_text(encoding="utf-8")) if kept.exists() else {}
            kept.write_text(json.dumps(verdicts | {name: found}, indent=1), encoding="utf-8")
        print(f"{'FAIL' if found else 'PASS'} {name}: {len(found)} not met", flush=True)

    waiting = []
    for log in (log for out in outs for log in sorted(out.glob("*/*.1.log"))):
        name, kept = log.name.removesuffix(".1.log"), log.parent / "verdicts.json"
        task = name.removeprefix(f"{log.parent.name}-").rsplit("-", 1)[0]
        said = (log.parent.parent / "run.txt").read_text(encoding="utf-8", errors="replace")
        finished = f" {name} " in said or f"ERROR {log.parent.name} {task}:" in said
        if finished and task in checks and not (kept.exists() and name in json.loads(kept.read_text(encoding="utf-8"))):
            waiting.append(log)
    with ThreadPoolExecutor(3) as pool:
        list(pool.map(one, waiting))


if __name__ == "__main__":
    judge_later([Path(out) for out in sys.argv[1:]])
