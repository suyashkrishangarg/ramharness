"""A tiny language server for tests, over stdio with Content-Length frames.

It understands Python-like files: `def name(` defines a function, every
other occurrence of a defined name is a reference, and a line containing
BAD gets an error diagnostic. Before the first diagnostics it asks the client
for its `fake` settings (workspace/configuration) and puts the answer in the
message, so the test sees that settings reached it.
"""

import json
import re
import sys
from urllib.parse import unquote, urlparse

stdin = sys.stdin.buffer
stdout = sys.stdout.buffer
documents = {}
config = {"asked": False, "value": None}
next_id = [1000]
queued = []


def send(message):
    body = json.dumps(message).encode("utf-8")
    stdout.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    stdout.flush()


def read():
    length = None
    while True:
        line = stdin.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        key, _, value = line.decode().partition(":")
        if key.lower() == "content-length":
            length = int(value)
    return json.loads(stdin.read(length))


def lines(uri):
    return documents.get(uri, "").split("\n")


def word_at(uri, position):
    text = lines(uri)[position["line"]]
    for match in re.finditer(r"\w+", text):
        if match.start() <= position["character"] <= match.end():
            return match.group(0)
    return None


def definitions():
    for uri in documents:
        for number, text in enumerate(lines(uri)):
            match = re.match(r"\s*def (\w+)\(", text)
            if match:
                yield match.group(1), uri, number, match.start(1)


def span(number, start, name):
    return {
        "start": {"line": number, "character": start},
        "end": {"line": number, "character": start + len(name)},
    }


def publish(uri):
    if not config["asked"]:
        config["asked"] = True
        send(
            {
                "jsonrpc": "2.0",
                "id": next_id[0],
                "method": "workspace/configuration",
                "params": {"items": [{"section": "fake.mode"}]},
            }
        )
        while True:
            answer = read()
            if answer is None:
                sys.exit(0)
            if answer.get("id") == next_id[0] and "method" not in answer:
                break
            queued.append(answer)
        config["value"] = answer.get("result", [None])[0]
    diagnostics = []
    for number, text in enumerate(lines(uri)):
        column = text.find("BAD")
        if column >= 0:
            diagnostics.append(
                {
                    "range": span(number, column, "BAD"),
                    "severity": 1,
                    "source": "fake",
                    "code": "F001",
                    "message": "BAD is not allowed (mode=%s)" % config["value"],
                }
            )
    send(
        {
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": diagnostics},
        }
    )


def handle(message):
    method = message.get("method")
    params = message.get("params") or {}
    if method == "initialize":
        return {"capabilities": {"textDocumentSync": 1, "definitionProvider": True}}
    if method == "textDocument/didOpen":
        document = params["textDocument"]
        documents[document["uri"]] = document["text"]
        publish(document["uri"])
    elif method == "textDocument/didChange":
        uri = params["textDocument"]["uri"]
        documents[uri] = params["contentChanges"][-1]["text"]
        publish(uri)
    elif method == "textDocument/definition":
        name = word_at(params["textDocument"]["uri"], params["position"])
        return [
            {"uri": uri, "range": span(number, start, name)}
            for found, uri, number, start in definitions()
            if found == name
        ]
    elif method == "textDocument/references":
        name = word_at(params["textDocument"]["uri"], params["position"])
        found = []
        for uri in documents:
            for number, text in enumerate(lines(uri)):
                for match in re.finditer(r"\b%s\b" % re.escape(name), text):
                    found.append({"uri": uri, "range": span(number, match.start(), name)})
        return found
    elif method == "textDocument/hover":
        name = word_at(params["textDocument"]["uri"], params["position"])
        if name is None:
            return None
        return {"contents": {"kind": "markdown", "value": "```python\ndef %s()\n```" % name}}
    elif method == "textDocument/documentSymbol":
        uri = params["textDocument"]["uri"]
        return [
            {
                "name": name,
                "kind": 12,
                "range": span(number, start, name),
                "selectionRange": span(number, start, name),
            }
            for name, found_uri, number, start in definitions()
            if found_uri == uri
        ]
    elif method == "workspace/symbol":
        return [
            {
                "name": name,
                "kind": 12,
                "location": {"uri": uri, "range": span(number, start, name)},
            }
            for name, uri, number, start in definitions()
            if params.get("query", "") in name
        ]
    elif method == "textDocument/prepareCallHierarchy":
        name = word_at(params["textDocument"]["uri"], params["position"])
        for found, uri, number, start in definitions():
            if found == name:
                return [
                    {
                        "name": name,
                        "kind": 12,
                        "uri": uri,
                        "range": span(number, start, name),
                        "selectionRange": span(number, start, name),
                    }
                ]
        return []
    elif method == "callHierarchy/incomingCalls":
        target = params["item"]["name"]
        calls = []
        for name, uri, number, start in definitions():
            body = lines(uri)[number + 1 : number + 4]
            if any(re.search(r"\b%s\(" % target, text) for text in body):
                calls.append(
                    {
                        "from": {
                            "name": name,
                            "kind": 12,
                            "uri": uri,
                            "range": span(number, start, name),
                            "selectionRange": span(number, start, name),
                        },
                        "fromRanges": [],
                    }
                )
        return calls
    elif method == "shutdown":
        return None
    elif method == "exit":
        sys.exit(0)
    return None


while True:
    message = queued.pop(0) if queued else read()
    if message is None:
        break
    if "id" in message and "method" in message:
        send({"jsonrpc": "2.0", "id": message["id"], "result": handle(message)})
    elif "method" in message:
        handle(message)
