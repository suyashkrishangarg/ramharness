"""A Streamable HTTP MCP server behind OAuth, with its own authorization
server, for tests: no SDK.

Prints `PORT <n>` once listening on 127.0.0.1. MCP calls without a valid
bearer token get 401 and a challenge naming the protected resource
metadata. The authorization server registers clients dynamically, checks
PKCE (S256) and the `resource` parameter, and issues short-lived tokens:
`tok-1` from the code, `tok-2` from the refresh token. `whoami` returns the
Authorization header it saw.
"""
import base64
import hashlib
import json
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

STATE = {"clients": {}, "codes": {}, "valid": set()}
TOOLS = [{
    "name": "whoami",
    "description": "Return the Authorization header of the request.",
    "inputSchema": {"type": "object", "properties": {}},
}]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def base(self):
        return f"http://127.0.0.1:{self.server.server_address[1]}"

    def send(self, status, body=None, headers=None):
        data = b"" if body is None else json.dumps(body).encode()
        self.send_response(status)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        for key, value in (headers or {}).items():
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length) or b""

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        base = self.base()
        if url.path.startswith("/.well-known/oauth-protected-resource"):
            self.send(200, {"resource": base + "/mcp", "authorization_servers": [base]})
        elif url.path in ("/.well-known/oauth-authorization-server",
                          "/.well-known/openid-configuration"):
            self.send(200, {
                "issuer": base,
                "authorization_endpoint": base + "/authorize",
                "token_endpoint": base + "/token",
                "registration_endpoint": base + "/register",
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
            })
        elif url.path == "/authorize":
            q = dict(urllib.parse.parse_qsl(url.query))
            ok = (q.get("response_type") == "code"
                  and q.get("client_id") in STATE["clients"]
                  and q.get("code_challenge_method") == "S256"
                  and q.get("code_challenge")
                  and q.get("redirect_uri") in STATE["clients"][q.get("client_id")])
            if not ok:
                self.send(400, {"error": "invalid_request", "seen": q})
                return
            STATE["codes"]["code-1"] = q
            target = q["redirect_uri"] + "?" + urllib.parse.urlencode(
                {"code": "code-1", "state": q["state"], "iss": base})
            self.send(302, headers={"Location": target})
        else:
            self.send(405)

    def do_DELETE(self):
        self.send(200)

    def do_POST(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/register":
            meta = json.loads(self.body() or b"{}")
            client_id = f"client-{len(STATE['clients']) + 1}"
            STATE["clients"][client_id] = meta.get("redirect_uris", [])
            self.send(201, {"client_id": client_id, **meta})
        elif url.path == "/token":
            self.token(dict(urllib.parse.parse_qsl(self.body().decode())))
        elif url.path == "/mcp":
            self.mcp()
        else:
            self.send(404)

    def token(self, form):
        grant = form.get("grant_type")
        if grant == "authorization_code":
            request = STATE["codes"].pop(form.get("code"), None)
            verifier = form.get("code_verifier", "")
            digest = base64.urlsafe_b64encode(
                hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
            if (request is None or digest != request["code_challenge"]
                    or form.get("resource") not in (None, self.base() + "/mcp")):
                self.send(400, {"error": "invalid_grant"})
                return
            token = "tok-1"
        elif grant == "refresh_token" and form.get("refresh_token") == "refresh-1":
            token = "tok-2"
        else:
            self.send(400, {"error": "invalid_grant"})
            return
        STATE["valid"].add(token)
        # Short-lived: the client refreshes it before it uses it again.
        self.send(200, {"access_token": token, "token_type": "Bearer",
                        "expires_in": 5, "refresh_token": "refresh-1"})

    def mcp(self):
        message = json.loads(self.body() or b"{}")
        auth = self.headers.get("Authorization") or ""
        if not auth.startswith("Bearer ") or auth[7:] not in STATE["valid"]:
            challenge = (f'Bearer resource_metadata="{self.base()}'
                         '/.well-known/oauth-protected-resource/mcp"')
            self.send(401, {"error": "unauthorized"}, {"WWW-Authenticate": challenge})
            return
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
                "serverInfo": {"name": "secured", "version": "1.0"},
            }
        elif method == "tools/list":
            result = {"tools": TOOLS}
        elif method == "tools/call":
            result = {"content": [{"type": "text", "text": auth}], "isError": False}
        else:
            result = {}
        self.send(200, {"jsonrpc": "2.0", "id": message_id, "result": result},
                  {"Mcp-Session-Id": "s1"})


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
print(f"PORT {server.server_address[1]}", flush=True)
server.serve_forever()
