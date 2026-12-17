"""A minimal stdio MCP server for tests: line-delimited JSON-RPC, no SDK."""
import json
import os
import sys

# With NOTES_RESOURCES=1 the server also offers resources.
RESOURCES = os.environ.get("NOTES_RESOURCES") == "1"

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


def reply(message_id, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": message_id, "result": result}) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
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
        reply(message_id, {
            "protocolVersion": params.get("protocolVersion", "2025-06-18"),
            "capabilities": {"tools": {}, **({"resources": {}, "prompts": {}} if RESOURCES else {})},
            "serverInfo": {"name": "notes", "version": "1.0"},
        })
    elif method == "tools/list":
        reply(message_id, {"tools": TOOLS})
    elif method == "tools/call":
        name = params.get("name")
        arguments = params.get("arguments") or {}
        if name == "lookup_code":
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
