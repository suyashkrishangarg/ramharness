# ramharness Server & SDK Architecture

The ramharness Server (`ram-server`) provides the headless control plane for ramharness, enabling both local and remote clients to manage sessions, stream events, execute turns, and resolve approval requests.

## Transports

ramharness Server supports four wire transports:

| Transport | Endpoint | Wire Format | Use Case |
|---|---|---|---|
| **Stdio** | stdin / stdout | Line-delimited JSON-RPC 2.0 | CLI subcommands, local subprocesses |
| **UDS / Named Pipe** | Path / `\\.\pipe\...` | Line-delimited JSON-RPC 2.0 | Local daemon services |
| **TCP** | `--tcp <IP:PORT>` | Line-delimited JSON-RPC 2.0 | Direct raw network socket connections |
| **HTTP + SSE** | `--http <IP:PORT>` | `POST /rpc`, `GET /events` | Web clients, curl scripts, dashboards |
| **WebSocket** | `ws://<IP:PORT>/ws` | Frame-delimited JSON-RPC 2.0 | Interactive web apps, IDE plugins |

## Authentication

When configured with `--auth-token <SECRET>` (or `RAMHARNESS_AUTH_TOKEN` environment variable):
- **HTTP / SSE / WS:** Clients must supply `Authorization: Bearer <SECRET>` or query parameter `?token=<SECRET>`.
- **TCP:** Clients must supply `auth_token` in parameter payload or authenticate via the `auth` method.
- **Unauthorized:** Requests are rejected with HTTP `401 Unauthorized` or JSON-RPC code `-32006` (`UNAUTHORIZED`).
- The `ping` health check endpoint remains accessible without credentials.

## Multi-Client Session Attachment & Fan-Out

Multiple clients can attach to a single active session:
```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "session/attach",
  "params": {
    "session_id": "my-session",
    "client_id": "agent-monitor"
  }
}
```

The server's internal `BroadcastHub` maintains subscriptions and fans out:
- `event` notifications during turn execution.
- `approval/request` notifications when a protected tool call requires human review: the `tool`, a `summary`
  with the reason, and the call's own `arguments`.
- `approval/resolved` notifications when an approval is settled.

## Approvals & First-Writer-Wins

Approvals are managed through `ram-policy::ApprovalRegistry`:
- An approval request generates a unique `approval_id`.
- Multiple connected clients receive the notification simultaneously.
- Any client can submit `approval/resolve`:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 2,
    "method": "approval/resolve",
    "params": {
      "approval_id": 42,
      "decision": "approve"
    }
  }
  ```
- The first client to submit wins. Any subsequent submission returns error code `-32007` (`ALREADY_RESOLVED`).

## Questions from the Model (`ask_user`)

In sessions with client approvals, the model can ask the user questions. The server sends the
notification `ask/question` `{"session_id", "question_id", "questions": [{"question", "header",
"options": [{"label", "description"}], "multiSelect"}], "timeout_secs"}`. Any client answers with
`approval/resolve` `{"approval_id": <question_id>, "decision": "approve", "arguments": {"answers":
{"<question>": "<label>"}}}`. For multi-select the value is a list of labels; it may also be the
user's own text. `"decision": "deny"` declines (ADR 0034).

## MCP Servers & Sign-In

A client can list the MCP servers its sessions load and sign in to HTTP servers
that use OAuth. These are the same as `ramharness mcp`, `mcp login` and `mcp logout`:
- `mcp/list` → `{"servers": [{"name", "transport": "http", "url", "signed_in"} | {"name", "transport": "stdio", "command"}], "skipped": [...]}`.
- `mcp/login` `{"name": "notion"}`: the server sends the notification
  `mcp/authorize` `{"name", "url"}` with the address to open in a browser. The
  request answers `{"name", "status": "signed_in" | "not_needed"}` when the browser
  returns to the server's loopback redirect. The browser must therefore run on the
  machine where `serve` runs. The request fails with kind `mcp_login_failed` (or
  `invalid_params` for a stdio or unknown server). It times out after five minutes.
- `mcp/logout` `{"name"}` → `{"name", "signed_out": bool}`.

Tokens are stored in `~/.ramharness/mcp-auth`. On Windows they are sealed with DPAPI
to the signed-in user, and on Unix the file is mode 0600 (ADR 0019).

## SDKs

SDK stubs and generated types are maintained in `sdk/`:
- **TypeScript:** `sdk/typescript/` (`@ramharness/sdk`)
- **Python:** `sdk/python/` (`ramharness-sdk`)
- Types are synchronized with the protocol schema via `python scripts/generate-sdk-types.py`.

