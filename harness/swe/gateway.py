"""A local gateway every harness in the benchmark talks to, so they share one model, one set of
settings and one token count.

`http://127.0.0.1:PORT/<run>/v1/...` takes the OpenAI Chat Completions format (ramharness,
OpenCode), the Anthropic Messages format (Claude Code) and the OpenAI Responses format (Codex).
The model's thinking goes to each harness and comes back as each harness sends it. For each call it

- replaces the model and the sampling settings with the benchmark's own, whatever was asked;
- queues the calls of all harnesses together, a few at a time, and tries again on a rate limit or
  a server error; that time is `waited`, and no harness is charged for it;
- adds the provider's own token usage to `Gateway.usage[<run>]`.
"""

from __future__ import annotations

import http.client
import json
import os
import sqlite3
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

#: What a harness may not decide for itself here.
SETTINGS = (
    "temperature", "top_p", "top_k", "min_p", "seed", "max_tokens", "max_completion_tokens",
    "frequency_penalty", "presence_penalty", "repetition_penalty", "reasoning_effort",
    "reasoning_budget", "thinking_token_budget", "chat_template_kwargs", "reasoning", "store",
    "service_tier", "verbosity", "prompt_cache_key", "metadata", "user",
)
RETRY = (408, 409, 429, 500, 502, 503, 504)
#: Waiting for the provider costs a harness nothing, so a call is given up only after hours.
TRIES = 400
#: Seconds nobody calls after a refusal, doubled with each one in a row up to the second number.
#: Calling on makes the provider refuse for longer.
BACK_OFF = (5, 60)
READ_TIMEOUT = 300
#: Seconds between two lines that keep a waiting client from giving up.
PING = 10


# ---- Anthropic Messages -> Chat Completions ----------------------------------

def text_of(content) -> str:
    if isinstance(content, str):
        return content
    return "\n".join(b.get("text", "") for b in content or [] if b.get("type") == "text")


def user_parts(blocks: list[dict]):
    """Text and pictures of a user message; plain text when there are no pictures."""
    parts = []
    for block in blocks:
        if block["type"] == "text":
            parts.append({"type": "text", "text": block["text"]})
        elif block["type"] == "image":
            src = block["source"]
            url = src.get("url") or f"data:{src['media_type']};base64,{src['data']}"
            parts.append({"type": "image_url", "image_url": {"url": url}})
    if all(p["type"] == "text" for p in parts):
        return "\n".join(p["text"] for p in parts)
    return parts


def to_chat(body: dict) -> dict:
    messages = []
    if body.get("system"):
        messages.append({"role": "system", "content": text_of(body["system"])})
    for message in body["messages"]:
        blocks = message["content"]
        if isinstance(blocks, str):
            blocks = [{"type": "text", "text": blocks}]
        if message["role"] == "assistant":
            calls = [
                {"id": b["id"], "type": "function",
                 "function": {"name": b["name"], "arguments": json.dumps(b["input"])}}
                for b in blocks if b["type"] == "tool_use"
            ]
            out = {"role": "assistant", "content": text_of(blocks) or None}
            if calls:
                out["tool_calls"] = calls
            thought = "\n".join(b["thinking"] for b in blocks if b["type"] == "thinking")
            if thought:
                out["reasoning_content"] = thought
            messages.append(out)
            continue
        # A tool's answer comes before anything else the user message says.
        for block in blocks:
            if block["type"] == "tool_result":
                said = text_of(block.get("content"))
                if block.get("is_error"):
                    said = f"Error: {said}"
                messages.append({"role": "tool", "tool_call_id": block["tool_use_id"], "content": said})
        rest = [b for b in blocks if b["type"] in ("text", "image")]
        if rest:
            role = "system" if message["role"] == "system" else "user"
            messages.append({"role": role, "content": user_parts(rest)})
    chat = {"messages": messages, "stream": bool(body.get("stream"))}
    # Tools the provider runs itself (web search) have no schema and do not exist here.
    tools = [t for t in body.get("tools") or [] if "input_schema" in t]
    if tools:
        chat["tools"] = [
            {"type": "function", "function": {
                "name": t["name"], "description": t.get("description", ""),
                "parameters": t["input_schema"]}}
            for t in tools
        ]
        choice = (body.get("tool_choice") or {}).get("type")
        if choice in ("any", "tool"):
            chat["tool_choice"] = "required"
    return chat


STOP = {"tool_calls": "tool_use", "length": "max_tokens"}


def anthropic_usage(usage: dict) -> dict:
    cached = (usage.get("prompt_tokens_details") or {}).get("cached_tokens") or 0
    return {
        "input_tokens": (usage.get("prompt_tokens") or 0) - cached,
        "cache_read_input_tokens": cached,
        "cache_creation_input_tokens": 0,
        "output_tokens": usage.get("completion_tokens") or 0,
    }


class ToAnthropic:
    """Turns a Chat Completions stream into the events of a Messages stream."""

    def __init__(self, model: str):
        self.model = model
        self.index = -1
        self.open: object = None  # "thinking", "text", or the index of a tool call
        self.stop = "end_turn"
        self.usage: dict = {}

    def start(self):
        yield "message_start", {"message": {
            "id": f"msg_{uuid.uuid4().hex}", "type": "message", "role": "assistant",
            "model": self.model, "content": [], "stop_reason": None, "stop_sequence": None,
            "usage": {"input_tokens": 0, "output_tokens": 0}}}

    def _close(self):
        if self.open == "thinking":
            yield "content_block_delta", {"index": self.index, "delta": {"type": "signature_delta", "signature": "bench"}}
        if self.open is not None:
            yield "content_block_stop", {"index": self.index}
            self.open = None

    def _begin(self, what, block: dict):
        yield from self._close()
        self.index += 1
        self.open = what
        yield "content_block_start", {"index": self.index, "content_block": block}

    def feed(self, chunk: dict):
        if chunk.get("usage"):
            self.usage = chunk["usage"]
        for choice in chunk.get("choices") or []:
            delta = choice.get("delta") or {}
            thought = delta.get("reasoning_content") or delta.get("reasoning")
            if thought:
                if self.open != "thinking":
                    yield from self._begin("thinking", {"type": "thinking", "thinking": "", "signature": ""})
                yield "content_block_delta", {"index": self.index, "delta": {
                    "type": "thinking_delta", "thinking": thought}}
            if delta.get("content"):
                if self.open != "text":
                    yield from self._begin("text", {"type": "text", "text": ""})
                yield "content_block_delta", {"index": self.index, "delta": {
                    "type": "text_delta", "text": delta["content"]}}
            for call in delta.get("tool_calls") or []:
                key = ("tool", call.get("index", 0))
                fn = call.get("function") or {}
                if self.open != key:
                    yield from self._begin(key, {
                        "type": "tool_use", "id": call.get("id") or f"toolu_{uuid.uuid4().hex}",
                        "name": fn.get("name") or "", "input": {}})
                if fn.get("arguments"):
                    yield "content_block_delta", {"index": self.index, "delta": {
                        "type": "input_json_delta", "partial_json": fn["arguments"]}}
            if choice.get("finish_reason"):
                self.stop = STOP.get(choice["finish_reason"], "end_turn")

    def end(self):
        yield from self._close()
        yield "message_delta", {"delta": {"stop_reason": self.stop, "stop_sequence": None},
                                "usage": anthropic_usage(self.usage)}
        yield "message_stop", {}


def to_message(answer: dict, model: str) -> dict:
    choice = answer["choices"][0]
    said = choice["message"]
    content = [{"type": "text", "text": said["content"]}] if said.get("content") else []
    for call in said.get("tool_calls") or []:
        try:
            given = json.loads(call["function"]["arguments"] or "{}")
        except ValueError:
            given = {}
        content.append({"type": "tool_use", "id": call["id"], "name": call["function"]["name"], "input": given})
    return {
        "id": f"msg_{uuid.uuid4().hex}", "type": "message", "role": "assistant", "model": model,
        "content": content, "stop_reason": STOP.get(choice.get("finish_reason"), "end_turn"),
        "stop_sequence": None, "usage": anthropic_usage(answer.get("usage") or {}),
    }


# ---- OpenAI Responses -> Chat Completions --------------------------------------

def said_in(content) -> str:
    if isinstance(content, str):
        return content
    return "\n".join(p.get("text", "") for p in content or [] if "text" in p)


def flat_tools(tools: list[dict]):
    """(name for the model, name and namespace for the client, tool) of each tool that runs at the client."""
    for tool in tools or []:
        if tool.get("type") == "namespace":
            for name, own, inner in flat_tools(tool.get("tools")):
                yield f"{tool['name']}__{name}", (own[0], tool["name"]), inner
        elif tool.get("type") in ("function", "custom"):
            yield tool["name"], (tool["name"], None), tool


def responses_to_chat(body: dict) -> dict:
    messages = [{"role": "system", "content": body["instructions"]}] if body.get("instructions") else []

    def assistant() -> dict:
        """The assistant message under way: thinking, words and calls of one answer go together."""
        if not messages or messages[-1]["role"] != "assistant":
            messages.append({"role": "assistant", "content": None})
        return messages[-1]

    given = body.get("input") or []
    for item in [{"type": "message", "role": "user", "content": given}] if isinstance(given, str) else given:
        kind = item.get("type", "message")
        if kind == "message" and item["role"] == "assistant":
            answer = assistant()
            answer["content"] = "\n".join(filter(None, (answer["content"], said_in(item["content"]))))
        elif kind == "message":
            parts = item["content"] if isinstance(item["content"], list) else []
            pictures = [{"type": "image_url", "image_url": {"url": p["image_url"]}} for p in parts if p.get("type") == "input_image"]
            text = said_in(item["content"])
            messages.append({"role": "user" if item["role"] == "user" else "system",
                             "content": [{"type": "text", "text": text}, *pictures] if pictures else text})
        elif kind == "reasoning":
            # A new answer starts with its thinking.
            messages.append({"role": "assistant", "content": None, "reasoning_content": item.get("encrypted_content") or ""})
        elif kind in ("function_call", "custom_tool_call"):
            space = item.get("namespace")
            arguments = item["arguments"] if kind == "function_call" else json.dumps({"input": item["input"]})
            assistant().setdefault("tool_calls", []).append({"id": item["call_id"], "type": "function", "function": {
                "name": f"{space}__{item['name']}" if space else item["name"], "arguments": arguments}})
        elif kind in ("function_call_output", "custom_tool_call_output"):
            messages.append({"role": "tool", "tool_call_id": item["call_id"], "content": said_in(item["output"])})
    chat = {"messages": messages, "stream": bool(body.get("stream"))}
    tools = [
        {"type": "function", "function": {
            "name": name, "description": tool.get("description", ""),
            "parameters": tool.get("parameters") or {
                "type": "object", "properties": {"input": {"type": "string"}}, "required": ["input"]}}}
        for name, _, tool in flat_tools(body.get("tools"))
    ]
    if tools:
        chat["tools"] = tools
    return chat


class ToResponses:
    """Turns a Chat Completions stream into the events of a Responses stream."""

    def __init__(self, body: dict):
        self.names = {name: (*own, tool["type"]) for name, own, tool in flat_tools(body.get("tools"))}
        self.id, self.thought, self.text, self.calls, self.usage = f"resp_{uuid.uuid4().hex}", "", "", {}, {}
        self.message = f"msg_{uuid.uuid4().hex}"
        self.length = False

    def start(self):
        yield "response.created", {"response": {"id": self.id, "status": "in_progress", "output": []}}

    def feed(self, chunk: dict):
        self.usage = chunk.get("usage") or self.usage
        for choice in chunk.get("choices") or []:
            delta = choice.get("delta") or {}
            self.thought += delta.get("reasoning_content") or delta.get("reasoning") or ""
            if delta.get("content"):
                if not self.text:
                    yield "response.output_item.added", {"output_index": 0, "item": {
                        "type": "message", "id": self.message, "role": "assistant", "content": []}}
                self.text += delta["content"]
                yield "response.output_text.delta", {
                    "item_id": self.message, "output_index": 0, "content_index": 0, "delta": delta["content"]}
            for call in delta.get("tool_calls") or []:
                kept = self.calls.setdefault(call.get("index", 0), {"id": "", "name": "", "arguments": ""})
                kept["id"] = kept["id"] or call.get("id") or ""
                fn = call.get("function") or {}
                kept["name"] += fn.get("name") or ""
                kept["arguments"] += fn.get("arguments") or ""
            self.length |= choice.get("finish_reason") == "length"

    def end(self):
        items = []
        if self.thought:
            items.append({"type": "reasoning", "id": f"rs_{uuid.uuid4().hex}", "summary": [], "encrypted_content": self.thought})
        if self.text:
            items.append({"type": "message", "id": self.message, "role": "assistant", "status": "completed",
                          "content": [{"type": "output_text", "text": self.text, "annotations": []}]})
        for call in self.calls.values():
            name, space, kind = self.names.get(call["name"], (call["name"], None, "function"))
            item = {"id": f"fc_{uuid.uuid4().hex}", "call_id": call["id"] or f"call_{uuid.uuid4().hex}", "name": name, "status": "completed"}
            if space:
                item["namespace"] = space
            if kind == "custom":
                try:
                    given = json.loads(call["arguments"])["input"]
                except (ValueError, KeyError, TypeError):
                    given = call["arguments"]
                items.append({"type": "custom_tool_call", "input": given, **item})
            else:
                items.append({"type": "function_call", "arguments": call["arguments"] or "{}", **item})
        for index, item in enumerate(items):
            yield "response.output_item.done", {"output_index": index, "item": item}
        usage = self.usage
        done = {"id": self.id, "status": "incomplete" if self.length else "completed", "output": items, "usage": {
            "input_tokens": usage.get("prompt_tokens") or 0, "output_tokens": usage.get("completion_tokens") or 0,
            "total_tokens": usage.get("total_tokens") or 0,
            "input_tokens_details": {"cached_tokens": (usage.get("prompt_tokens_details") or {}).get("cached_tokens") or 0},
            "output_tokens_details": {"reasoning_tokens": 0}}}
        if self.length:
            done["incomplete_details"] = {"reason": "max_output_tokens"}
        yield "response.incomplete" if self.length else "response.completed", {"response": done}


# ---- the server --------------------------------------------------------------

class Pace:
    """One queue for all programs that use the same key: together they may send `per_minute` calls."""

    def __init__(self, name: str, per_minute: int):
        self.name, self.gap = name, 60 / per_minute
        self.file = Path(tempfile.gettempdir()) / "ramharness-pace.sqlite"
        self.run("CREATE TABLE IF NOT EXISTS pace (name TEXT PRIMARY KEY, at REAL)")

    def run(self, *statements: str, **values) -> float | None:
        # Many programs share the file. A call that failed here kept its slot and its place in the
        # queue for good, and its run waited for hours.
        while True:
            try:
                return self.run_once(*statements, **values)
            except sqlite3.OperationalError:
                time.sleep(0.5)

    def run_once(self, *statements: str, **values) -> float | None:
        base = sqlite3.connect(self.file, timeout=60, isolation_level=None)
        try:
            # Only the pace of the next minute: nothing worth a write to the disk.
            base.execute("PRAGMA synchronous = OFF")
            base.execute("BEGIN IMMEDIATE")
            rows = [base.execute(statement, {"name": self.name, **values}).fetchone() for statement in statements]
            base.execute("COMMIT")
            return rows[-1][0] if rows[-1] else None
        finally:
            base.close()

    def turn(self) -> None:
        """Waits until the next call may go out."""
        at = self.run("INSERT OR IGNORE INTO pace VALUES (:name, 0)",
                      "UPDATE pace SET at = max(at, :now) + :gap WHERE name = :name",
                      "SELECT at FROM pace WHERE name = :name", now=time.time(), gap=self.gap) - self.gap
        time.sleep(max(0.0, at - time.time()))

    def hold(self, seconds: float) -> None:
        self.run("UPDATE pace SET at = max(at, :until) WHERE name = :name", until=time.time() + seconds)


class Gateway:
    def __init__(self, upstream: str, key: str, model: str, settings: dict, parallel: int = 3, per_minute: int = 38,
                 key_name: str | None = None):
        self.upstream, self.key, self.model, self.settings = upstream.rstrip("/"), key, model, settings
        self.usage: dict[str, dict] = {}
        self.states: dict[str, tuple] = {}
        self.lock = threading.Lock()
        self.slots = threading.Semaphore(parallel)
        self.pace = Pace(key_name or uuid.uuid4().hex, per_minute)
        self.refusals = 0
        gateway = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def do_GET(self):
                self.answer(200, {"object": "list", "data": [{"id": gateway.model, "object": "model"}]})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
                path = self.path.split("?")[0]
                run = path.split("/")[1]
                if path.endswith("/count_tokens"):
                    self.answer(200, {"input_tokens": len(json.dumps(body)) // 4})
                elif path.endswith("/messages"):
                    gateway.messages(self, run, body)
                elif path.endswith("/responses"):
                    gateway.responses(self, run, body)
                elif path.endswith("/chat/completions"):
                    gateway.chat(self, run, body)
                else:
                    self.answer(404, {"error": {"message": f"no such path: {path}"}})

            def answer(self, code: int, value: dict):
                data = json.dumps(value).encode()
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                try:
                    self.end_headers()
                    self.wfile.write(data)
                except ConnectionError:
                    self.close_connection = True  # the harness did not wait for it

            def stream(self):
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.port = self.server.server_address[1]
        # A room of the isolated machine lets its agent reach this port and no other of ours.
        os.environ["BENCH_GATEWAY_PORT"] = str(self.port)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def url(self, run: str) -> str:
        return f"http://127.0.0.1:{self.port}/{run}"

    def row(self, run: str) -> dict:
        return self.usage.setdefault(run, {"calls": 0, "input": 0, "cached": 0, "output": 0, "waited": 0.0, "model": 0.0, "errors": 0, "hung": 0})

    def count(self, run: str, **add) -> None:
        with self.lock:
            for name, n in add.items():
                self.row(run)[name] += n

    def state(self, run: str, queued: int = 0, answering: int = 0) -> None:
        """Notes that calls of a run joined or left the queue or the model. Calls at the same time
        count once: `model` is time with an answer under way, `waited` time with only a queue."""
        with self.lock:
            now = time.monotonic()
            q, a, since = self.states.get(run, (0, 0, now))
            if a or q:
                self.row(run)["model" if a else "waited"] += now - since
            self.states[run] = (q + queued, a + answering, now)

    def waited(self, run: str) -> float:
        self.state(run)
        return self.usage.get(run, {}).get("waited", 0.0)

    def counted(self, run: str, usage: dict | None) -> None:
        if usage:
            with self.lock:
                self.row(run)["hung"] = 0
        usage = usage or {}
        self.count(
            run, calls=1, input=usage.get("prompt_tokens") or 0, output=usage.get("completion_tokens") or 0,
            cached=(usage.get("prompt_tokens_details") or {}).get("cached_tokens") or 0,
        )

    def refused(self) -> None:
        with self.lock:
            self.refusals += 1

    def begin(self, handler, run: str, body: dict):
        """`ask`, with a streaming client kept from timing out while it queues."""
        if not body.get("stream"):
            return self.ask(run, body)
        handler.stream()
        done, gone = threading.Event(), threading.Event()

        def ping():
            while not done.wait(PING):
                try:
                    handler.wfile.write(b": waiting\n\n")
                    handler.wfile.flush()
                except OSError:
                    return gone.set()

        pinger = threading.Thread(target=ping, daemon=True)
        pinger.start()
        try:
            return self.ask(run, body, gone)
        finally:
            done.set()
            pinger.join()

    def ask(self, run: str, body: dict, gone: threading.Event | None = None):
        """Sends one call; returns the open answer, or (status, error) once it is out of tries.
        A client that hung up while its call was in the queue does not get one."""
        body = {k: v for k, v in body.items() if k not in SETTINGS}
        body.update(self.settings, model=self.model)
        if body.get("stream"):
            body["stream_options"] = {"include_usage": True}
        data = json.dumps(body).encode()
        failed = (502, {"error": {"message": "no answer"}})
        self.state(run, queued=1)
        self.slots.acquire()
        for tried in range(TRIES):
            asked = ""
            self.pace.turn()
            if gone and gone.is_set():
                break
            request = urllib.request.Request(
                f"{self.upstream}/chat/completions", data,
                {"Authorization": f"Bearer {self.key}", "Content-Type": "application/json"},
            )
            try:
                self.state(run, queued=-1, answering=1)
                return urllib.request.urlopen(request, timeout=READ_TIMEOUT)
            except urllib.error.HTTPError as err:
                asked = err.headers.get("Retry-After") or ""
                text = err.read().decode("utf-8", "replace")
                try:
                    said = json.loads(text)
                except ValueError:
                    said = None
                # NVIDIA says {"status": 429, "title": ...}: no client knows that for an error.
                if not isinstance(said, dict) or not said.get("error"):
                    said = {"error": {"message": text[:2000], "code": err.code}}
                failed = (err.code, said)
                if err.code not in RETRY:
                    self.state(run, queued=1, answering=-1)
                    break
            except (OSError, http.client.HTTPException) as err:
                failed = (502, {"error": {"message": str(err)}})
            self.state(run, queued=1, answering=-1)
            self.refused()
            # Some providers say how long to wait; otherwise longer each time.
            wait = int(asked) + 1 if asked.isdigit() else BACK_OFF[0] * 2 ** min(tried, 8)
            self.pace.hold(min(wait, BACK_OFF[1]))
        self.slots.release()
        self.state(run, queued=-1)
        if gone and gone.is_set():
            # It hung up in the queue. Mostly it asks again, and only a run that ends so was broken.
            with self.lock:
                self.row(run)["hung"] = 1
        else:
            self.count(run, errors=1)
        return failed

    @contextmanager
    def reading(self, run: str, response):
        """The answer, whose slot is free again once it is read."""
        try:
            with response:
                yield response
        finally:
            self.state(run, answering=-1)
            self.slots.release()

    def chunks(self, run: str, response):
        """The JSON of each streamed line, counting the usage at the end."""
        usage = None
        try:
            for line in response:
                line = line.strip()
                if not line.startswith(b"data:") or line.endswith(b"[DONE]"):
                    continue
                try:
                    chunk = json.loads(line[5:])
                except ValueError:
                    continue
                usage = chunk.get("usage") or usage
                yield chunk
        finally:
            self.counted(run, usage)

    @staticmethod
    def sender(handler):
        """Writes to the client while it listens. An answer it hangs up on is still read to its end,
        because the provider says only there what it cost, and that counts for whoever asked."""
        gone = False

        def send(data: bytes) -> None:
            nonlocal gone
            if gone:
                return
            try:
                handler.wfile.write(data)
                handler.wfile.flush()
            except OSError:
                gone = True

        return send

    def chat(self, handler, run: str, body: dict) -> None:
        response = self.begin(handler, run, body)
        if isinstance(response, tuple):
            if body.get("stream"):
                return self.sender(handler)(b"data: " + json.dumps(response[1]).encode() + b"\n\n")
            return handler.answer(*response)
        with self.reading(run, response):
            if not body.get("stream"):
                answer = json.load(response)
                self.counted(run, answer.get("usage"))
                return handler.answer(200, answer)
            send = self.sender(handler)
            for chunk in self.chunks(run, response):
                send(b"data: " + json.dumps(chunk).encode() + b"\n\n")
            send(b"data: [DONE]\n\n")

    def responses(self, handler, run: str, body: dict) -> None:
        response = self.begin(handler, run, responses_to_chat({**body, "stream": True}))
        out = self.sender(handler)

        def send(events):
            for kind, value in events:
                out(f"event: {kind}\ndata: {json.dumps({'type': kind, **value})}\n\n".encode())

        if isinstance(response, tuple):
            detail = response[1].get("error") or {}
            message = detail.get("message") if isinstance(detail, dict) else str(detail)
            return send([("response.failed", {"response": {"id": "", "status": "failed", "error": {
                "code": "invalid_prompt", "message": message or "no answer"}}})])
        with self.reading(run, response):
            turn = ToResponses(body)
            send(turn.start())
            for chunk in self.chunks(run, response):
                send(turn.feed(chunk))
            send(turn.end())

    def messages(self, handler, run: str, body: dict) -> None:
        response = self.begin(handler, run, to_chat(body))
        model = body.get("model", self.model)
        if isinstance(response, tuple):
            code, said = response
            detail = said.get("error") or said
            message = detail.get("message") if isinstance(detail, dict) else str(detail)
            error = {"type": "error", "error": {"type": "api_error", "message": message or json.dumps(said)}}
            if body.get("stream"):
                return self.sender(handler)(f"event: error\ndata: {json.dumps(error)}\n\n".encode())
            return handler.answer(code, error)
        with self.reading(run, response):
            if not body.get("stream"):
                answer = json.load(response)
                self.counted(run, answer.get("usage"))
                return handler.answer(200, to_message(answer, model))

            out = self.sender(handler)

            def send(events):
                for kind, value in events:
                    out(f"event: {kind}\ndata: {json.dumps({'type': kind, **value})}\n\n".encode())

            turn = ToAnthropic(model)
            send(turn.start())
            for chunk in self.chunks(run, response):
                send(turn.feed(chunk))
            send(turn.end())
