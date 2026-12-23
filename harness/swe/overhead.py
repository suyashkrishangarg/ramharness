"""What a harness costs before the model does anything: time, memory and the size of its first request.

    python harness/swe/overhead.py [--exe ramharness=PATH] [--trials 5]

Each harness starts the way `run.py` starts it, in an empty project with an empty home, and talks to
a stand-in model on this computer that answers at once. So everything measured is the harness.

- `answer`: one question, one line back.
- `commands`: the model asks for ten small shell commands, one after the other, then answers.
- `commands, with thinking`: the same, but the model takes a second for each answer, as real ones do
  at least. That second is taken off the time.

Memory is the highest total of the harness and every program it started (Windows only: a job object
counts it). Run it while the computer has nothing else to do.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

import run
from gateway import Gateway

STEPS = 10
SHELLS = ("bash", "shell", "pwsh", "powershell")


class StandIn(BaseHTTPRequestHandler):
    """Asks for `STEPS` commands when the prompt says so, one a call, then answers."""

    first: dict = {}
    thinks = 0.0

    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        tools = body.get("tools") or []
        time.sleep(StandIn.thinks if tools else 0)
        if tools and not StandIn.first:
            StandIn.first = body
        done = sum(m["role"] == "tool" for m in body["messages"])
        shell = next((t["function"]["name"] for t in tools if t["function"]["name"].lower() in SHELLS), None)
        if shell and done < STEPS and "ten commands" in json.dumps(body["messages"]):
            given = {"command": f"echo step{done}", "description": "Say the step"}
            call = {"index": 0, "id": f"call_{done}", "type": "function",
                    "function": {"name": shell, "arguments": json.dumps(given)}}
            delta, reason = {"role": "assistant", "tool_calls": [call]}, "tool_calls"
        else:
            delta, reason = {"role": "assistant", "content": "All done."}, "stop"
        usage = {"prompt_tokens": 1000, "completion_tokens": 10, "total_tokens": 1010}
        chunk = {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "stand-in"}
        if body.get("stream"):
            lines = [{**chunk, "choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
                     {**chunk, "choices": [{"index": 0, "delta": {}, "finish_reason": reason}]},
                     {**chunk, "choices": [], "usage": usage}]
            data = "".join(f"data: {json.dumps(l)}\n\n" for l in lines) + "data: [DONE]\n\n"
            kind = "text/event-stream"
        else:
            said = {k: v for k, v in delta.items()}
            data = json.dumps({**chunk, "object": "chat.completion", "usage": usage, "choices": [
                {"index": 0, "message": said, "finish_reason": reason}]})
            kind = "application/json"
        data = data.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Job:
    """Counts the memory of a program and everything it starts."""

    def __init__(self, process: subprocess.Popen):
        self.handle = None
        if os.name != "nt":
            return
        import ctypes
        from ctypes import wintypes

        self.api = ctypes.WinDLL("kernel32", use_last_error=True)
        self.api.CreateJobObjectW.restype = wintypes.HANDLE
        self.api.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
        self.api.QueryInformationJobObject.argtypes = [
            wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
        self.api.CloseHandle.argtypes = [wintypes.HANDLE]
        handle = self.api.CreateJobObjectW(None, None)
        if handle and self.api.AssignProcessToJobObject(handle, int(process._handle)):
            self.handle = handle

    def peak_mb(self) -> float | None:
        if self.handle is None:
            return None
        import ctypes

        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION; its last field is PeakJobMemoryUsed.
        info = (ctypes.c_size_t * 18)()
        assert ctypes.sizeof(info) == 144, "a 64-bit Python is needed"
        ok = self.api.QueryInformationJobObject(self.handle, 9, info, 144, None)
        self.api.CloseHandle(self.handle)
        return info[17] / 2**20 if ok else None


def once(args, harness: str, prompt: str, thinks: float, upstream: str) -> dict:
    work = Path(tempfile.mkdtemp(prefix="overhead-", dir=args.cache))
    workspace = work / "repo"
    workspace.mkdir()
    (workspace / "README.md").write_text("A small project.\n", encoding="utf-8")
    run.must(["git", "init", "-q"], workspace)
    gateway = Gateway(upstream, "none", args.model, {}, parallel=8, per_minute=60_000)
    StandIn.first, StandIn.thinks = {}, thinks
    env = {k: v for k, v in os.environ.items() if k != "NVIDIA_API_KEY"}
    command = run.command_for(args, harness, workspace, gateway.url("x"), prompt, env)
    with (work / "log").open("w", encoding="utf-8") as log:
        started = time.monotonic()
        process = subprocess.Popen(command, cwd=workspace, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        job = Job(process)
        try:
            process.wait(120)
        except subprocess.TimeoutExpired:
            run.stop_tree(process)
        seconds = time.monotonic() - started
    said = (work / "log").read_text(encoding="utf-8", errors="replace")
    if process.returncode or "All done." not in said:
        raise SystemExit(f"{harness} did not finish: {said[-1500:]}")
    first = StandIn.first
    system = sum(len(json.dumps(m["content"])) for m in first["messages"] if m["role"] == "system")
    if thinks:
        seconds -= gateway.usage["x"]["model"]
    result = {"seconds": seconds, "mb": job.peak_mb(), "calls": gateway.usage["x"]["calls"],
              "system": system, "tools": len(json.dumps(first["tools"])), "n": len(first["tools"])}
    gateway.server.shutdown()
    shutil.rmtree(work, ignore_errors=True)
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", action="append", default=[], metavar="NAME=PATH")
    parser.add_argument("--harness", nargs="+", default=["ramharness", "opencode", "claude"])
    parser.add_argument("--trials", type=int, default=5)
    parser.add_argument("--cache", type=Path, default=Path.home() / ".cache" / "ramharness-swe")
    args = parser.parse_args()
    args.exe = dict(e.split("=", 1) for e in args.exe)
    args.model, args.context, args.variant = "stand-in", 200_000, None
    args.cache.mkdir(parents=True, exist_ok=True)
    server = ThreadingHTTPServer(("127.0.0.1", 0), StandIn)
    server.daemon_threads = True
    Thread(target=server.serve_forever, daemon=True).start()
    upstream = f"http://127.0.0.1:{server.server_address[1]}/v1"
    ten = "Run ten commands, then say that you are done."
    tasks = {"answer": ("Say that you are done.", 0), "commands": (ten, 0), "commands, with thinking": (ten, 1)}
    rows: dict[tuple, list] = {}
    for _ in range(args.trials):
        # In turns, so a busy moment does not fall on one harness.
        for task, (prompt, thinks) in tasks.items():
            for harness in args.harness:
                rows.setdefault((task, harness), []).append(once(args, harness, prompt, thinks, upstream))
    print("| Task | Harness | Time | Memory at most | Model calls | System prompt | Tools |")
    print("|---|---|---|---|---|---|---|")
    for (task, harness), all_ in rows.items():
        mid = lambda key: statistics.median(r[key] for r in all_)  # noqa: E731
        memory = f"{mid('mb'):.0f} MB" if all_[0]["mb"] is not None else "n/a"
        print(f"| {task} | {harness} | {mid('seconds'):.1f} s | {memory} | {mid('calls'):.0f} "
              f"| {mid('system'):,.0f} characters | {mid('n'):.0f}, {mid('tools'):,.0f} characters |")


if __name__ == "__main__":
    main()
