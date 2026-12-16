"""A minimal Streamable HTTP MCP server for tests: JSON responses, no SDK.

Prints `PORT <n>` once listening on 127.0.0.1. The `whoami` tool returns the
Authorization header the request carried.
"""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOOLS = [{
    "name": "whoami",
    "description": "Return the Authorization header of the request.",
    "inputSchema": {"type": "object", "properties": {}},
}]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, status, body=None, session=True):
        data = b"" if body is None else json.dumps(body).encode()
        self.send_response(status)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        if session:
            self.send_header("Mcp-Session-Id", "test-session")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.send(405, session=False)

    def do_DELETE(self):
        self.send(200, session=False)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        message = json.loads(self.rfile.read(length) or b"{}")
        message_id = message.get("id")
        if message_id is None:
            self.send(202)
            return
        method = message.get("method")
        params = message.get("params") or {}
        if method == "initialize":
            result = {
                "protocolVersion": params.get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "remote", "version": "1.0"},
            }
        elif method == "tools/list":
            result = {"tools": TOOLS}
        elif method == "tools/call":
            seen = self.headers.get("Authorization") or "none"
            result = {"content": [{"type": "text", "text": seen}], "isError": False}
        elif method == "ping":
            result = {}
        else:
            self.send(200, {"jsonrpc": "2.0", "id": message_id,
                            "error": {"code": -32601, "message": "method not found"}})
            return
        self.send(200, {"jsonrpc": "2.0", "id": message_id, "result": result})


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
print(f"PORT {server.server_address[1]}", flush=True)
server.serve_forever()
