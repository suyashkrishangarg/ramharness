# ADR 0008 — CLI and daemon: one control plane, two transports

- **Status:** accepted
- **Date:** 25 October 2026
- **Checkpoint:** C1.5
- **Crates:** `engine/crates/ram-cli`, `engine/crates/ram-server`
- **Protocol:** line-delimited JSON-RPC 2.0, schema 1.1

## Context

C1.5 requires a headless control surface for scripts and clients: text and
NDJSON output, a stdio and Unix domain socket server, resume and session list,
`version` and `doctor`, and stable documented exit codes. Three constraints
shape the design.

1. **The engine must be scriptable without the fork.** C1.2 put the durable log
   and protocol in fork-free crates and exposed them through `ramharness sessions`
   and `ramharness log`. A control plane that depended on `codex-core` would tie the
   engine's public contract to the vendored workspace and make the dependency
   fence meaningless.
2. **Streaming is part of the contract.** A script that waits for the final
   response still needs the durable events of a turn, and a client that wants
   live output needs them as they happen. The wire format has to carry both
   without a second protocol.
3. **Windows has no stable async Unix socket.** `std::os::windows::net` is
   behind `windows_unix_domain_sockets`; the engine needs a working UDS
   transport on the host it develops on, today.

## Decision

### `ram-server` is a fork-free crate

`ram-server` depends only on `ram-core`, `ram-events`, `ram-protocol`,
`ram-sandbox` and `ram-tools`. It owns the method table, the session registry,
the providers and the doctor report. The dependency-fence test keeps every
`ram-*` crate except `ramharness-cli` free of fork dependencies, so the control
plane cannot drift into the fork.

`ramharness-cli` is the only crate that touches both worlds. `ramharness exec` still
calls `codex_exec::run_main`; `ramharness run`, `serve`, `sessions`, `log`, `doctor`
and `version` call `ram-server`. This is the documented split: the fork remains
the exec engine, and the new control plane is the engine's own surface.

### Line-delimited JSON-RPC 2.0

One UTF-8 JSON object per line. The framing is deliberately boring: `\n` is
the only delimiter, every line is a complete object, and a client can read with
`readline`. JSON-RPC carries correlation ids, errors and notifications without
a second envelope format, and the protocol crate already defines the request,
response, notification, handshake and error-registry types.

`session/prompt` streams `event` notifications (one per durable event) and then
returns the terminal summary as its response. A script can ignore
notifications and read one result; a client can forward every notification and
still correlate the result by id. No method returns a stream of responses,
which keeps every transport a simple line writer.

### Requests are concurrent per connection

Each line is dispatched as its own task, so `session/cancel` can arrive while a
prompt is still running. Writes are serialized by one writer task per
connection, which owns the write half and acknowledges each flush; two requests
can never interleave halves of a JSON object, and a response is on the wire
before the request returns.

The trade-off is that a client cannot pipeline `session/start` and
`session/prompt` in one write and assume order: it must wait for the start
response. That is the normal JSON-RPC request/response discipline, and it is
what makes cancellation possible.

### One transport shape, two adapters

- **stdio** is the default. It is the editor and shell-script transport.
- **UDS** is the daemon transport. On Unix it uses `tokio::net::UnixListener`.
  On Windows it uses `uds_windows` on a blocking thread, because the standard
  library API is unstable. The server writes one line per message on both.

A stale socket path is removed only after a connect attempt proves nobody is
listening; a live socket is an error, not something to steal.

### The server owns sessions, the actor owns durability

`Server` keeps a registry of `Arc<SessionHandle>`. The handle became shareable
in C1.5: shutdown takes `&self`, is idempotent, and a closed session rejects
later prompts with a stable error. `session/end` removes the handle and shuts
it down; server shutdown ends every live session and records a clean
`session.ended`.

Resume is rebuilt from the log, not from memory: `history_from_log` pairs
`turn.started` with `turn.completed`, and the actor seeds its conversation from
that. Opening a session that already has events records `session.resumed` with
`last_seq` and `events`, so replay explains why the conversation continued.
Turn numbering continues from the number of user messages in the seed.

The actor also owns the session index again: it upserts on open and after each
terminal turn and finishes the row on end. `ramharness sessions` no longer depends
on an external tap to see sessions the actor created.

### Providers are behind the C1.3 seam

`echo` is deterministic and offline; tests, examples and resume proofs use it
without a key. `nim` speaks the OpenAI-compatible Chat Completions wire path
directly: one HTTPS request, one SSE stream, no gateway and no provider SDK in
the engine path. The key is read from `NVIDIA_API_KEY` by the provider factory
and lives only in the provider struct; it is never written to the event log,
the index or a diagnostic. Retries happen only when nothing was emitted, so a
retry cannot duplicate visible output; a silent stream is abandoned after 60
seconds.

NIM remains a development and testing provider.

### Exit codes are part of the interface

`ramharness` maps failures to stable process codes: 0 success, 1 runtime, 2 usage,
3 policy denied, 4 cancelled, 5 session not found, 6 provider unavailable.
clap exits 2 for usage errors and 0 for `--help`/`--version`; the CLI parses
before starting the engine and prints those through the same path. The mapping
is tested at the unit and integration level.

## Consequences

- A script can run a prompt and consume NDJSON with no fork knowledge, and the
  same server answers over stdio or a socket.
- `ramharness exec` and `ramharness run` are different engines today. The split is
  explicit in the CLI help and in `docs/cli.md`; C2 unifies the tool loop behind
  the actor.
- The control plane is text-only in C1.5. The tool dispatcher from C1.4 is not
  driven by the actor yet; that multi-step loop and the durable `tool.started`
  barrier move to C2.2/C2.3.
- The protocol gained `SESSION_NOT_FOUND` (`-32004`) and
  `PROVIDER_UNAVAILABLE` (`-32005`); the committed schema was regenerated and
  the drift test passes.
- `uds_windows` is a Windows-only dependency of `ram-server` and of the CLI
  integration test. Unix builds use the standard library.
- The server reads request lines into an unbounded channel. A single client can
  grow that buffer; per-connection backpressure and a request size limit are a
  hardening item, not a C1.5 acceptance item.

## Alternatives considered

- **Reuse the fork's `codex-app-server` and its transports.** Rejected: it
  pulls the fork into the control plane and its protocol is not the ramharness
  protocol. `ram-protocol` stays canonical; `codex-app-server` remains an
  internal bridge.
- **Newline-delimited JSON without JSON-RPC.** Rejected: correlation,
  notifications and a stable error registry already exist in JSON-RPC, and a
  hand-rolled envelope would duplicate them.
- **One response that contains the whole event array.** Rejected: it removes
  streaming and makes a long turn look like a hang.
- **A separate streaming channel (WebSocket or SSE) for events.** Rejected:
  two transports and two auth stories for one process; notifications over the
  same connection are enough.
- **Sequential request handling per connection.** Rejected: it makes
  `session/cancel` impossible to deliver during a prompt, which is the one
  operation that must work concurrently.
- **A tokio `Mutex` around the writer.** Rejected: it holds a guard across an
  await, which the workspace lint forbids for good reason, and a writer task
  gives the same serialization with an explicit flush acknowledgement.
- **Block the whole server on `session/end` while a prompt runs.** Rejected:
  `end` cancels and waits through the actor, so a hung provider cannot keep the
  session alive. A client that ends mid-turn sees the turn recorded as
  cancelled, which is the truthful outcome.

## References

- `engine/crates/ram-server/src/server.rs`
- `engine/crates/ram-server/src/transport.rs`
- `engine/crates/ram-server/src/provider/openai.rs`
- `engine/crates/ram-server/src/doctor.rs`
- `engine/crates/ram-server/tests/chat_completions.rs`
- `engine/crates/ram-cli/src/main.rs`
- `engine/crates/ram-cli/tests/cli.rs`
- `engine/crates/ram-core/src/actor.rs`
- `engine/crates/ram-core/src/history.rs`
- `docs/cli.md`
- `Phases.md` §5 (C1.5)
- `PROGRESS.md` §17
