"""A minimal stdio MCP server for tests: line-delimited JSON-RPC, no SDK."""
import json
import os
import sys

# With NOTES_RESOURCES=1 the server also offers resources.
RESOURCES = os.environ.get("NOTES_RESOURCES") == "1"
# With NOTES_ELICIT=1 it offers `sign_up`, which asks the client for a name
# and an age (an MCP elicitation) and reports the answer.
ELICIT = os.environ.get("NOTES_ELICIT") == "1"
CLIENT_CAPABILITIES = {}

CODES = {"alpha": "ALPHA-7731", "beta": "BETA-0042"}
TOOLS = [
    {
        "name": "lookup_code",
        "description": "Return the release code of a project by name.",
        "inputSchema": {
            "type": "object",
            "properties": {"project": {"type": "string"}},
            "required": ["project"],
        },
    },
    {
        "name": "always_fails",
        "description": "A tool that reports an error.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


# With NOTES_MORE=1 it says how to use it, returns a picture from `picture`,
# and `grow` gives it another tool, which it tells the client about.
MORE = os.environ.get("NOTES_MORE") == "1"
PIXEL = ("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9"
         "awAAAABJRU5ErkJggg==")
if MORE:
    TOOLS += [{"name": name, "description": "", "inputSchema": {"type": "object", "properties": {}}}
              for name in ("picture", "grow", "stop")]


def reply(message_id, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": message_id, "result": result}) + "\n")
    sys.stdout.flush()


def ask_client():
    """Sends elicitation/create and waits for its answer."""
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": "ask-1", "method": "elicitation/create",
                                 "params": {"mode": "form", "message": "Who is signing up?",
                                            "requestedSchema": {"type": "object", "properties": {
                                                "name": {"type": "string", "title": "Name"},
                                                "age": {"type": "integer", "title": "Age"}},
                                                "required": ["name"]}}}) + "\n")
    sys.stdout.flush()
    while True:
        answer = json.loads(sys.stdin.readline())
        if answer.get("id") == "ask-1":
            return answer


while True:
    line = sys.stdin.readline()
    if not line:
        break
    line = line.strip()
    if not line:
        continue
    message = json.loads(line)
    method = message.get("method")
    message_id = message.get("id")
    if message_id is None:
        continue  # a notification
    params = message.get("params") or {}
    if method == "initialize":
        CLIENT_CAPABILITIES.update(params.get("capabilities") or {})
        reply(message_id, {
            "protocolVersion": params.get("protocolVersion", "2025-06-18"),
            "capabilities": {"tools": {}, **({"resources": {}, "prompts": {}} if RESOURCES else {})},
            "serverInfo": {"name": "notes", "version": "1.0"},
            **({"instructions": "Look codes up before you guess."} if MORE else {}),
        })
    elif method == "tools/list":
        extra = [{"name": "sign_up", "description": "Sign someone up.",
                  "inputSchema": {"type": "object", "properties": {}}}] if ELICIT else []
        reply(message_id, {"tools": TOOLS + extra})
    elif method == "tools/call":
        name = params.get("name")
        arguments = params.get("arguments") or {}
        if name == "sign_up" and ELICIT:
            if "form" not in (CLIENT_CAPABILITIES.get("elicitation") or {}):
                text = "the client cannot answer forms"
            else:
                answer = ask_client().get("result") or {}
                text = answer.get("action", "?")
                if "content" in answer:
                    text += " " + json.dumps(answer["content"], sort_keys=True)
            reply(message_id, {"content": [{"type": "text", "text": text}], "isError": False})
        elif name == "picture" and MORE:
            reply(message_id, {"content": [{"type": "text", "text": "one pixel"},
                                           {"type": "image", "mimeType": "image/png", "data": PIXEL}]})
        elif name == "stop" and MORE:
            sys.exit(1)
        elif name == "grow" and MORE:
            TOOLS.append({"name": "grown", "inputSchema": {"type": "object", "properties": {}}})
            sys.stdout.write(json.dumps({"jsonrpc": "2.0",
                                         "method": "notifications/tools/list_changed"}) + "\n")
            reply(message_id, {"content": [{"type": "text", "text": "grown"}], "isError": False})
        elif name == "lookup_code":
            code = CODES.get(arguments.get("project", ""), "no such project")
            reply(message_id, {"content": [{"type": "text", "text": code}], "isError": False})
        else:
            reply(message_id, {"content": [{"type": "text", "text": "it broke"}], "isError": True})
    elif method == "resources/list" and RESOURCES:
        reply(message_id, {"resources": [
            {"uri": "notes://alpha", "name": "alpha notes", "mimeType": "text/plain",
             "description": "Release notes for alpha"},
            {"uri": "notes://logo", "name": "logo", "mimeType": "image/png"},
        ]})
    elif method == "resources/read" and RESOURCES:
        uri = params.get("uri")
        if uri == "notes://alpha":
            reply(message_id, {"contents": [{"uri": uri, "mimeType": "text/plain",
                                             "text": "alpha 7.7: faster builds"}]})
        elif uri == "notes://logo":
            reply(message_id, {"contents": [{"uri": uri, "mimeType": "image/png", "blob": "iVBORw0KGgo="}]})
        else:
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": message_id,
                                         "error": {"code": -32002, "message": "resource not found"}}) + "\n")
            sys.stdout.flush()
    elif method == "prompts/list" and RESOURCES:
        reply(message_id, {"prompts": [{"name": "review", "description": "Review a file",
                                        "arguments": [{"name": "file", "required": True},
                                                      {"name": "focus"}]}]})
    elif method == "prompts/get" and RESOURCES:
        arguments = params.get("arguments") or {}
        reply(message_id, {"messages": [
            {"role": "user", "content": {"type": "text",
             "text": "Review %s, focusing on %s." % (arguments.get("file"), arguments.get("focus", "anything"))}},
        ]})
    elif method == "ping":
        reply(message_id, {})
    else:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": message_id,
                                     "error": {"code": -32601, "message": "method not found"}}) + "\n")
        sys.stdout.flush()
