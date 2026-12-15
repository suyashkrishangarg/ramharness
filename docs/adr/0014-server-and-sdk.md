# ADR 0014: Server Transports, Multi-Client Attachment, and SDK Skeleton

**Status:** Accepted  
**Date:** 31 October 2026  
**Checkpoint:** C2.7  

## Context

Phase 1 established the headless control plane with `ram-server` supporting local line-delimited JSON-RPC 2.0 over `stdio` and Unix Domain Sockets (`uds`). However, distributed workflows, remote client attachment, multi-agent collaboration, and external UI/tooling integration require multi-transport accessibility (raw TCP, WebSockets, and HTTP with Server-Sent Events), token-based authentication, multi-client session attachment with event broadcasting, and programmatic SDKs in TypeScript and Python.

Furthermore, human-in-the-loop approvals (`ram-policy`) must resolve consistently when multiple clients attach to the same live session, enforcing single-resolution first-writer-wins semantics.

## Decisions

1. **Multi-Transport Architecture:**
   - **TCP (`serve_tcp`):** Line-delimited JSON-RPC 2.0 stream over TCP sockets for lightweight direct network connections.
   - **HTTP + SSE (`serve_http_ws`):**
     - `POST /rpc` and `POST /`: Standard JSON-RPC 2.0 request/response interface.
     - `GET /events?session_id=<id>`: HTTP Server-Sent Events (`text/event-stream`) streaming durable turn events and notifications in real time.
     - `GET /ping`: Lightweight unauthenticated health probe.
   - **WebSocket (`/ws`):** Bi-directional full-duplex JSON-RPC 2.0 text framing over WebSocket upgrades.

2. **Token Authentication:**
   - Server optionally enforces `auth_token` configured via `ServerConfig::with_auth_token` or `--auth-token` CLI flag.
   - HTTP/SSE/WS endpoints accept `Authorization: Bearer <token>` or `?token=<token>`.
   - TCP connections validate `auth_token` in request parameters or an explicit `auth` RPC method.
   - Unauthorized requests are rejected with HTTP 401 or JSON-RPC error code `-32006` (`UNAUTHORIZED`). Health probe `ping` remains unauthenticated.

3. **Multi-Client Session Attachment & Event Fan-Out (`BroadcastHub`):**
   - Implemented thread-safe `BroadcastHub` tracking attached clients per session.
   - Any client invokes `session/attach { session_id, client_id }` to subscribe.
   - Session events and turn progress are automatically fanned out to all attached clients concurrently. Dropped connections are pruned on next broadcast.

4. **Multi-Client Approval Resolution (`ApprovalRegistry`):**
   - Integrated `ram_policy::ApprovalRegistry` into `Server`.
   - Approval requests (`approval/request`) broadcast `approval/request` notifications to all attached clients.
   - `approval/resolve` allows any attached client to resolve (`approve` with optional arguments or `deny`).
   - The first resolution wins. Any subsequent attempt by another client fails closed with `-32007` (`ALREADY_RESOLVED`).

5. **SDK Skeletons & Schema Code Generation:**
   - Schema drift check: `scripts/generate-sdk-types.py` deterministically parses `schema/ram-protocol.schema.json` and generates TypeScript and Python types.
   - TypeScript SDK (`@ramharness/sdk`): `RamharnessClient` with typed RPC, session attachment, ping, and approval handling.
   - Python SDK (`ramharness-sdk`): `RamharnessClient` with typed RPC, session attachment, ping, and approval handling.

## Consequences

- Full remote client attachability is achieved with zero external daemon dependencies.
- Standard clients (CLI, scripts, browsers, IDE extensions) can interact via their preferred transport without protocol divergence.
- Multi-client collaboration is safe: multiple clients can watch a live session and participate in approval decisions without race conditions.

